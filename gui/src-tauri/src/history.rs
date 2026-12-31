//! Display-only history. All times are microseconds; a block never crosses a gap.
use isds_acquisition::{Boundary, Continuity, Origin, Samples, Settings};
use isds_instrument::snapshot::Snapshot;
use std::{collections::VecDeque, mem::size_of, time::Instant};

#[cfg(test)]
mod tests;

const HORIZON: f64 = 10_000_000.;
const BLOCKS: usize = 2048;
const BUDGET: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy)]
struct Point {
    index: u32,
    value: f32,
}

struct Block {
    start: f64,
    end: f64,
    lanes: [Box<[Point]>; 2],
}

impl Block {
    fn bytes(&self) -> usize {
        self.lanes.iter().map(|p| size_of_val(&**p)).sum()
    }
}

#[derive(PartialEq)]
struct Basis {
    revision: u64,
    session: u64,
    settings: Settings,
    raw: [bool; 2],
    receipt: bool,
}

#[derive(Default)]
pub(crate) struct History {
    blocks: VecDeque<Block>,
    payload: usize,
    basis: Option<Basis>,
    epoch: Option<Instant>,
    last: u64,
}

impl History {
    pub fn accept(&mut self, frame: &Snapshot, revision: u64, now: Instant) {
        let m = frame.frame.metadata();
        let indexed = m
            .first_index
            .filter(|_| m.id.origin == Origin::Simulated && m.applied.is_some());
        let basis = Basis {
            revision,
            session: m.id.session,
            settings: frame.settings,
            raw: [0, 1].map(|i| matches!(frame.samples(i), Samples::AdcCodes(_))),
            receipt: indexed.is_none(),
        };
        if self.basis.as_ref() != Some(&basis) {
            self.clear();
            self.last = 0;
            self.basis = Some(basis);
            self.epoch = Some(now);
        }
        if self.last == m.id.number && !self.blocks.is_empty() {
            return;
        }
        let dt = 1e6 / f64::from(frame.settings.rate_hz);
        let n = frame.settings.samples_per_channel;
        let duration = n as f64 * dt;
        let start = indexed.map_or_else(
            || {
                now.duration_since(*self.epoch.get_or_insert(now))
                    .as_secs_f64()
                    * 1e6
                    - duration
            },
            |index| index as f64 * dt,
        );
        let end = start + duration;
        if self.last > m.id.number
            || matches!(m.preceding, Boundary::First | Boundary::Discontinuity)
            || self.blocks.back().is_some_and(|b| end <= b.end)
        {
            self.clear();
        }
        self.last = m.id.number;
        // Host deliveries may bunch up. The older capture cannot be placed
        // reliably where its nominal interval overlaps the newer one.
        while self.blocks.back().is_some_and(|b| b.end > start + 1e-6) {
            self.payload -= self.blocks.pop_back().unwrap().bytes();
        }
        while self.blocks.front().is_some_and(|b| b.end <= end - HORIZON) {
            self.evict();
        }
        let breaks: &[usize] = match &m.within {
            Continuity::Breaks(indices) => indices,
            _ => &[],
        };
        let mut first = 0;
        for last in breaks.iter().copied().chain([n]) {
            // ~32 µs buckets keep both channel extremes across ten seconds
            // within budget even for a continuously delivered simulator.
            let step = (32. / dt).ceil().max(1.) as usize;
            let lanes = [0, 1].map(|i| match frame.samples(i) {
                Samples::AdcCodes(v) => compress(&v[first..last], step),
                Samples::Volts(v) => compress(&v[first..last], step),
            });
            self.push(Block {
                start: start + first as f64 * dt,
                end: start + last as f64 * dt,
                lanes,
            });
            first = last;
        }
    }

    fn clear(&mut self) {
        self.blocks.clear();
        self.payload = 0;
    }

    fn evict(&mut self) {
        self.payload -= self.blocks.pop_front().unwrap().bytes();
    }

    fn storage(&self) -> usize {
        self.payload + self.blocks.capacity() * size_of::<Block>()
    }

    fn push(&mut self, block: Block) {
        if self.blocks.len() == BLOCKS {
            self.evict();
        }
        self.payload += block.bytes();
        self.blocks.push_back(block);
        while self.storage() > BUDGET {
            self.evict();
        }
    }

    pub fn view(&self, span: f64, pan: f64) -> Option<Rolling<'_>> {
        let basis = self.basis.as_ref()?;
        let end = self.blocks.back()?.end;
        let duration = (end - self.blocks.front()?.start).min(HORIZON);
        let offset = pan.clamp((span - duration).min(0.), 0.);
        Some(Rolling {
            history: self,
            end,
            span,
            duration,
            offset,
            receipt: basis.receipt,
            dt: 1e6 / f64::from(basis.settings.rate_hz),
        })
    }
}

fn compress<T: Copy + PartialOrd + Into<f64>>(samples: &[T], step: usize) -> Box<[Point]> {
    let mut points = Vec::with_capacity(2 * samples.len().div_ceil(step) + 2);
    let mut emit = |i: usize| {
        if points.last().is_none_or(|p: &Point| p.index as usize != i) {
            points.push(Point {
                index: i as u32,
                value: samples[i].into() as f32,
            });
        }
    };
    emit(0);
    for (k, chunk) in samples.chunks(step).enumerate() {
        let (mut lo, mut hi) = (0, 0);
        for (i, v) in chunk.iter().enumerate() {
            if *v < chunk[lo] {
                lo = i;
            }
            if *v > chunk[hi] {
                hi = i;
            }
        }
        emit(k * step + lo.min(hi));
        emit(k * step + lo.max(hi));
    }
    emit(samples.len() - 1);
    points.into_boxed_slice()
}

pub(crate) struct Rolling<'a> {
    history: &'a History,
    end: f64,
    span: f64,
    dt: f64,
    pub duration: f64,
    pub offset: f64,
    pub receipt: bool,
}

impl Rolling<'_> {
    pub fn trace(&self, bytes: &mut Vec<u8>, lane: usize, width: usize, overview: bool) {
        let (right, span) = if overview {
            (self.end, self.duration.max(self.span))
        } else {
            (self.end + self.offset, self.span)
        };
        let left = right - span;
        let start = bytes.len();
        bytes.extend_from_slice(&0u32.to_le_bytes());
        for block in &self.history.blocks {
            if block.end <= left {
                continue;
            }
            if block.start >= right {
                break;
            }
            let time = |p: &Point| block.start + f64::from(p.index) * self.dt;
            let points = &block.lanes[lane];
            let points = &points[points.partition_point(|p| time(p) < left)
                ..points.partition_point(|p| time(p) < right)];
            if points.is_empty() {
                continue;
            }
            let x = |p: &Point| ((time(p) - left) / span).clamp(0., 1.);
            let mut previous = None;
            let mut emit = |p: &Point| {
                if previous == Some(p.index) {
                    return;
                }
                let pos = x(p) as f32;
                bytes.extend_from_slice(&if previous.is_none() { -pos } else { pos }.to_le_bytes());
                bytes.extend_from_slice(&p.value.to_le_bytes());
                previous = Some(p.index);
            };
            emit(&points[0]);
            // At most width + blocks occupied (column, block) pairs and
            // two endpoints per block: 2*4096 + 4*2048 = 16,384 points.
            let column = |p: &Point| ((x(p) * width as f64) as usize).min(width - 1);
            for group in points.chunk_by(|a, b| column(a) == column(b)) {
                let (mut lo, mut hi) = (&group[0], &group[0]);
                for p in group {
                    if p.value < lo.value {
                        lo = p;
                    }
                    if p.value > hi.value {
                        hi = p;
                    }
                }
                if hi.index < lo.index {
                    std::mem::swap(&mut hi, &mut lo);
                }
                emit(lo);
                emit(hi);
            }
            emit(points.last().unwrap());
        }
        let count = ((bytes.len() - start - 4) / 8) as u32;
        bytes[start..start + 4].copy_from_slice(&count.to_le_bytes());
    }
}
