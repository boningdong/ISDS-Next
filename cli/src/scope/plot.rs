use super::{
    cells::*,
    input::Action,
    view::{Lane, Snapshot, View},
};
use isds_acquisition::{Samples, trigger::Position};

const LEFT: usize = 10;

pub fn draw(s: &mut Screen, view: &View, snap: &Snapshot, width: usize, bottom: usize) {
    let cols = width - LEFT - 5;
    let percent = usize::from(view.percent);
    let mid = LEFT + ((cols - 1) * percent + 50) / 100;
    let rows = bottom - 3;
    let split = rows / 2;
    let span = view.time_us() * 10;
    let rate = snap.settings.rate_hz as usize;
    let intervals = (span as u64 * rate as u64 / 1_000_000) as usize;
    let (indices, offset) = if let Some(event) = snap.event {
        // The snapshot owns the exact frame used by the detector.
        let window = Position {
            percent: view.percent,
        }
        .place(event, &snap.frame, intervals + 1)
        .expect("validated continuous frame and event");
        (window.samples(), window.slots().start)
    } else {
        let zero = snap.settings.samples_per_channel / 2;
        let slot = (intervals * percent + 50) / 100;
        let end = (zero + intervals - slot + 1).min(snap.settings.samples_per_channel);
        (zero.saturating_sub(slot)..end, slot.saturating_sub(zero))
    };
    let partial = if indices.len() < intervals + 1 {
        " · partial"
    } else {
        ""
    };
    let label = format!("{span} µs span{partial}");
    let x = if mid > label.len() + 3 {
        1
    } else {
        width - label.chars().count() - 1
    };
    s.text(x, 1, DIM, &label);
    s.button(
        mid,
        1,
        VIOLET,
        "▼ 0 s",
        Action::Origin {
            left: LEFT,
            last: LEFT + cols - 1,
        },
    );
    for n in (0..=10).step_by(2) {
        let x = LEFT + ((cols - 1) * n + 5) / 10;
        let t = (n as i32 * 10 - percent as i32) * view.time_us() as i32 / 10;
        let label = format!("{t} µs");
        s.text(x - label.chars().count() / 2, bottom - 1, DIM, &label);
    }
    for (i, color) in TRACE.into_iter().enumerate() {
        let lane = &view.lanes[i];
        let top = if i == 0 { 2 } else { 2 + split };
        let height = if i == 0 { split } else { rows - split };
        for row in 0..height {
            for n in 0..=10 {
                let col = LEFT + ((cols - 1) * n + 5) / 10;
                s.put(col, top + row, GRID, '┊');
            }
        }
        for n in 0..=4 {
            let row = top + ((height - 1) * n + 2) / 4;
            let volts = 1.5 + (2. - n as f64 - lane.position()) * lane.volts();
            for x in LEFT..LEFT + cols {
                s.put(x, row, GRID, if i == 1 && n == 0 { '─' } else { '·' });
            }
            if n != (1 - i) * 4 && (height >= 10 || n % 2 == 0) {
                s.text(0, row, color, &format!("{volts:>7.2} V"));
            }
        }
        s.text(width - 4, top + height / 2, color, &format!("CH{}", i + 1));
        for row in top..top + height {
            s.put(mid, row, VIOLET, '┊');
        }
        if i + 1 == usize::from(view.config.source) {
            let last = (height * 4 - 1) as f64;
            let level = lane.fraction(view.config.level_v) * last;
            let row = top + level.clamp(0., last) as usize / 4;
            let marker = if level < 0. {
                "↑"
            } else if level > last {
                "↓"
            } else {
                for x in (LEFT..LEFT + cols).step_by(3) {
                    s.put(x, row, VIOLET, '╌');
                }
                "T"
            };
            s.text(0, row, VIOLET, "          ");
            s.button(
                0,
                row,
                VIOLET,
                &format!("{marker} {:.2} V", view.config.level_v),
                Action::Voltage {
                    top,
                    last: top + height - 1,
                },
            );
        }
        let Samples::Volts(samples) = &snap.frame.channels()[i].samples else {
            unreachable!("validated snapshot")
        };
        let raster = rasterize(
            &samples[indices.clone()],
            offset,
            intervals,
            cols,
            height,
            lane,
        );
        for (index, dots) in raster.into_iter().enumerate() {
            if dots != 0 {
                s.put(
                    LEFT + index % cols,
                    top + index / cols,
                    color,
                    char::from_u32(0x2800 + u32::from(dots)).unwrap(),
                );
            }
        }
    }
}

// Braille has two columns of four dots. Draw every sample, joining adjacent
// values vertically so even a one-sample excursion survives column reduction.
fn rasterize(
    samples: &[f64],
    offset: usize,
    intervals: usize,
    cols: usize,
    height: usize,
    lane: &Lane,
) -> Vec<u8> {
    let mut cells = vec![0; cols * height];
    let last = (height * 4 - 1) as i32;
    let mut previous = None;
    for (j, v) in samples.iter().enumerate() {
        let x = ((offset + j) * (cols * 2 - 1) + intervals / 2) / intervals;
        let y = (lane.fraction(*v) * f64::from(last)).round() as i32;
        let (px, py) = previous.unwrap_or((x, y));
        for col in px + 1..x {
            dot(&mut cells, cols, col, py, last);
        }
        for row in py.min(y).max(0)..=py.max(y).min(last) {
            dot(&mut cells, cols, x, row, last);
        }
        previous = Some((x, y));
    }
    cells
}

fn dot(cells: &mut [u8], cols: usize, x: usize, y: i32, last: i32) {
    if (0..=last).contains(&y) {
        let row = y as usize;
        cells[row / 4 * cols + x / 2] |= [[1, 2, 4, 64], [8, 16, 32, 128]][x % 2][row % 4];
    }
}

#[test]
fn a_one_sample_spike_survives_reduction_at_both_voltage_limits() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    for (key, volts) in [('_', 0.5), ('+', 5.)] {
        let mut v = View::default();
        for _ in 0..4 {
            v.key(KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE));
        }
        for intervals in [500, 10000] {
            let mut values = vec![1.5 - 2. * volts; intervals + 1];
            values[intervals / 2] = 1.5 + 2. * volts;
            let cells = rasterize(&values, 0, intervals, 61, 10, &v.lanes[0]);
            for row in 0..10 {
                assert_ne!(cells[row * 61 + 30], 0);
            }
            assert_eq!(cells[0], 0);
            assert_ne!(cells[9 * 61], 0);
        }
    }
}
