//! Software triggering on ordered, full-resolution deliveries.
mod placement;
pub use placement::*;

use crate::{
    Boundary, CaptureId, Channel, Continuity, Delivery, InputSettings, Metadata, Samples, Settings,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Auto,
    Normal,
    Single,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Rising,
    Falling,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    pub mode: Mode,
    pub source: u8,
    pub edge: Edge,
    pub level_v: f64,
    pub hysteresis_v: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidSource,
    InvalidLevel,
    InvalidHysteresis,
    InvalidMargin,
    MissingChannel,
    ExpectedVolts,
    UnknownContinuity,
}

impl Config {
    fn threshold(self) -> Result<f64, Error> {
        if self.source == 0 {
            return Err(Error::InvalidSource);
        }
        if !self.level_v.is_finite() {
            return Err(Error::InvalidLevel);
        }
        if !self.hysteresis_v.is_finite() || self.hysteresis_v < 0. {
            return Err(Error::InvalidHysteresis);
        }
        let threshold = match self.edge {
            Edge::Rising => self.level_v - self.hysteresis_v,
            Edge::Falling => self.level_v + self.hysteresis_v,
        };
        if !threshold.is_finite() || (self.hysteresis_v > 0. && threshold == self.level_v) {
            return Err(Error::InvalidMargin);
        }
        Ok(threshold)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Event {
    pub capture: CaptureId,
    pub config: Config,
    /// First sample strictly beyond the level, relative to this frame.
    pub index: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Decision {
    FreeRun,
    Waiting,
    Triggered(Event),
    /// Keep the caller's previous Single capture.
    Frozen(CaptureId),
}

/// Only a primed detector needs information about the next possible neighbor.
struct Neighbor {
    id: CaptureId,
    first_index: u64,
    requested: Settings,
    applied: Settings,
    input_requested: Option<InputSettings>,
    input_applied: Option<InputSettings>,
}

impl Neighbor {
    fn after(meta: &Metadata, channel: &Channel) -> Option<Self> {
        if meta.within != Continuity::Continuous {
            return None;
        }
        let applied = meta.applied?;
        Some(Self {
            id: CaptureId {
                number: meta.id.number.checked_add(1)?,
                ..meta.id
            },
            first_index: meta
                .first_index?
                .checked_add(applied.samples_per_channel as u64)?,
            requested: meta.requested,
            applied,
            input_requested: channel.requested.clone(),
            input_applied: channel.applied.clone(),
        })
    }

    fn matches(&self, delivery: &Delivery, channel: &Channel) -> bool {
        let meta = delivery.frame.metadata();
        delivery.skipped == 0
            && meta.preceding == Boundary::Continuous
            && meta.within == Continuity::Continuous
            && meta.id == self.id
            && meta.first_index == Some(self.first_index)
            && meta.requested == self.requested
            && meta.applied == Some(self.applied)
            && channel.requested == self.input_requested
            && channel.applied == self.input_applied
    }
}

pub struct Trigger {
    config: Config,
    threshold: f64,
    primed_for: Option<Neighbor>,
    frozen: Option<CaptureId>,
}

impl Trigger {
    pub fn new(config: Config) -> Result<Self, Error> {
        Ok(Self {
            config,
            threshold: config.threshold()?,
            primed_for: None,
            frozen: None,
        })
    }

    pub fn configure(&mut self, config: Config) -> Result<(), Error> {
        if self.config != config {
            let threshold = config.threshold()?;
            if self.config.mode != config.mode {
                self.frozen = None;
            }
            self.reset_adjacency();
            self.config = config;
            self.threshold = threshold;
        }
        Ok(())
    }

    /// Call on restart or terminal failure, even when Single is frozen.
    pub fn reset_adjacency(&mut self) {
        self.primed_for = None;
    }

    pub fn arm_single(&mut self) {
        if self.config.mode == Mode::Single {
            self.reset_adjacency();
            self.frozen = None;
        }
    }

    /// Inspect each delivered frame once in order. Empty polls require no call.
    pub fn inspect(&mut self, delivery: &Delivery) -> Result<Decision, Error> {
        if let Some(id) = self.frozen {
            return Ok(Decision::Frozen(id));
        }
        // Taking before validation prevents a bad frame from bridging an edge.
        let previous = self.primed_for.take();
        let channel = delivery
            .frame
            .channels()
            .iter()
            .find(|ch| ch.id == self.config.source)
            .ok_or(Error::MissingChannel)?;
        let Samples::Volts(samples) = &channel.samples else {
            return Err(Error::ExpectedVolts);
        };
        let meta = delivery.frame.metadata();
        let breaks: &[usize] = match &meta.within {
            Continuity::Continuous => &[],
            Continuity::Breaks(indices) => indices,
            Continuity::Unknown => return Err(Error::UnknownContinuity),
        };
        let primed = previous.is_some_and(|next| next.matches(delivery, channel));
        let (first, primed) = self.scan(samples, breaks, primed, 0);
        if first.is_some() && self.config.mode == Mode::Single {
            self.frozen = Some(meta.id);
        } else if primed {
            self.primed_for = Neighbor::after(meta, channel);
        }
        Ok(match first {
            Some(index) => Decision::Triggered(Event {
                capture: meta.id,
                config: self.config,
                index,
            }),
            None if self.config.mode == Mode::Auto => Decision::FreeRun,
            None => Decision::Waiting,
        })
    }

    /// Search a single frame with fresh priming from `start` (inclusive).
    /// Does not read or modify stream adjacency or the Single latch.
    /// An empty suffix has no edge. Returned indices are frame-relative.
    pub fn find_in_frame(
        &self,
        frame: &crate::Frame,
        start: usize,
    ) -> Result<Option<Event>, Error> {
        self.find(frame, start, false)
    }

    /// Estimate an edge in one frame, assuming adjacency only where gaps are unknown.
    /// Never carries priming or Single state to/from another capture.
    pub fn estimate_in_frame(
        &self,
        frame: &crate::Frame,
        start: usize,
    ) -> Result<Option<Event>, Error> {
        self.find(frame, start, true)
    }

    fn find(
        &self,
        frame: &crate::Frame,
        start: usize,
        estimate: bool,
    ) -> Result<Option<Event>, Error> {
        let channel = frame
            .channels()
            .iter()
            .find(|ch| ch.id == self.config.source)
            .ok_or(Error::MissingChannel)?;
        let Samples::Volts(samples) = &channel.samples else {
            return Err(Error::ExpectedVolts);
        };
        let breaks = match &frame.metadata().within {
            Continuity::Continuous => &[][..],
            Continuity::Breaks(indices) => &indices[indices.partition_point(|i| *i < start)..],
            Continuity::Unknown if estimate => &[],
            Continuity::Unknown => return Err(Error::UnknownContinuity),
        };
        let (first, _) = self.scan(samples, breaks, false, start);
        Ok(first.map(|index| Event {
            capture: frame.metadata().id,
            config: self.config,
            index,
        }))
    }

    fn scan(
        &self,
        samples: &[f64],
        mut breaks: &[usize],
        mut primed: bool,
        start: usize,
    ) -> (Option<usize>, bool) {
        let mut first = None;
        let level = self.config.level_v;
        for (i, &v) in samples.iter().enumerate().skip(start) {
            if breaks.first() == Some(&i) {
                primed = false;
                breaks = &breaks[1..];
            }
            let (prime, beyond) = match self.config.edge {
                Edge::Rising => (v <= self.threshold && v < level, v > level),
                Edge::Falling => (v >= self.threshold && v > level, v < level),
            };
            if prime {
                primed = true;
            } else if primed && beyond {
                first.get_or_insert(i);
                primed = false;
            }
        }
        (first, primed)
    }
}
