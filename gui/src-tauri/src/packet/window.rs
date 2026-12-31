use super::Viewport;
use std::ops::Range;

/// All times are microseconds relative to the selected event or capture midpoint.
pub(super) struct Window {
    pub capture: Range<f64>,
    pub pan: f64,
    pub span: f64,
    pub overview: Axis,
    pub plot: Axis,
    pub visible: Range<usize>,
}

#[derive(Clone, Copy)]
pub(super) struct Axis {
    // Fractional sample coordinates, including time outside the capture.
    left: f64,
    periods: f64,
    pub event: Option<usize>,
}

impl Axis {
    pub fn position(self, index: usize) -> f32 {
        ((index as f64 - self.left) / self.periods).clamp(0., 1.) as f32
    }
}

impl Window {
    pub fn new(n: usize, rate: f64, event: Option<usize>, v: &Viewport) -> Self {
        let count = n as f64;
        let origin = event.map_or(count / 2., |k| k as f64);
        let dt = 1e6 / rate;
        let capture = -origin * dt..(count - origin) * dt;
        // A singleton's only sample precedes its midpoint by half a period.
        // Keep both that sample and the zero-pan reference reachable.
        let last = (count - 1. - origin) * dt;
        let pan = v.pan.clamp(capture.start, last.max(0.));
        let span = 10. * f64::from(v.time_us);
        let periods = span * rate / 1e6;
        let left = origin + pan / dt - periods / 2.;
        let right = left + periods;
        let plot = Axis {
            left,
            periods,
            event,
        };
        let overview = Axis {
            left: left.min(0.),
            periods: right.max(count) - left.min(0.),
            event,
        };
        // Take the first index at or above each bound, allowing for roundoff.
        let bound = |x: f64| {
            let nearest = x.round();
            let sample = if (nearest - x).abs() <= 8. * f64::EPSILON * count.max(periods) {
                nearest
            } else {
                x.ceil()
            };
            sample.clamp(0., count) as usize
        };
        Self {
            capture,
            pan,
            span,
            overview,
            plot,
            visible: bound(left)..bound(right),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::reduce;

    fn view(time_us: u32, pan: f64) -> Viewport {
        Viewport {
            time_us,
            pan,
            width: 390,
            level: 0.5,
            source: 1,
            falling: false,
            mode: 0,
            spectrum: false,
        }
    }
    fn points(data: &[u8]) -> Vec<(f64, usize)> {
        let count = u32::from_le_bytes(data[..4].try_into().unwrap()) as usize;
        assert!(count <= 16384);
        assert_eq!(data.len(), 4 + 8 * count);
        data[4..]
            .as_chunks::<8>()
            .0
            .iter()
            .map(|p| {
                (
                    f64::from(f32::from_le_bytes(p[..4].try_into().unwrap())),
                    f32::from_le_bytes(p[4..].try_into().unwrap()) as usize,
                )
            })
            .collect()
    }

    #[test]
    fn both_axes_keep_sample_times_across_rates_edges_and_pan() {
        let samples: Vec<_> = (0..16384).map(f64::from).collect();
        for mhz in [1., 4., 8., 16., 48.] {
            for time in [
                20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000, 50000, 100000, 200000,
                500000, 1000000,
            ] {
                assert!(view(time, 0.).config().is_ok());
                for event in [None, Some(1), Some(7000), Some(8192), Some(16383)] {
                    for pan in [0., -25.125, 48.375, -1e30, 1e30] {
                        let k = event.unwrap_or(8192) as f64;
                        let span = f64::from(time) * 10.;
                        let center = (k + pan * mhz).clamp(0., 16383.);
                        let left = center - 5. * f64::from(time) * mhz;
                        let right = center + 5. * f64::from(time) * mhz;
                        let w = Window::new(16384, mhz * 1e6, event, &view(time, pan));
                        assert_eq!(w.span, span);
                        assert!((w.pan - (center - k) / mhz).abs() < 1e-8);
                        assert!((w.capture.start + k / mhz).abs() < 1e-8);
                        assert!((w.capture.end - (16384. - k) / mhz).abs() < 1e-8);
                        for (axis, range, a, z) in [
                            (w.plot, w.visible.clone(), left, right),
                            (w.overview, 0..16384, left.min(0.), right.max(16384.)),
                        ] {
                            let mut data = vec![];
                            reduce(
                                &mut data,
                                &samples[range.clone()],
                                390,
                                range.start,
                                &[],
                                Some(axis),
                            );
                            let p = points(&data);
                            assert_eq!(p.first().unwrap().1, a.ceil().max(0.) as usize);
                            assert_eq!(p.last().unwrap().1, z.ceil().min(16384.) as usize - 1);
                            assert!(p.windows(2).all(|pair| pair[0].1 < pair[1].1));
                            for &(x, i) in &p {
                                assert!((x - (i as f64 - a) / (z - a)).abs() < 2e-7);
                            }
                            if let Some(hit) = event {
                                for i in [hit - 1, hit] {
                                    if range.contains(&i) {
                                        assert!(p.iter().any(|v| v.1 == i));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn crossing_survives_extrema_and_skipped_breaks() {
        let w = Window::new(10, 1000., Some(5), &view(2000, 0.));
        let mut data = vec![];
        reduce(
            &mut data,
            &[2., 9., 0., 2., 3., 4., 5., 6., 1., 2.],
            1,
            0,
            &[3, 7],
            Some(w.plot),
        );
        let p = points(&data);
        assert_eq!(
            p.iter().map(|v| v.1).collect::<Vec<_>>(),
            [2, 9, 0, 3, 4, 2]
        );
        assert!(p[3].0 < 0. && p[5].0 < 0.);
        assert_eq!(p[4].0, 0.5);
        let mut long = vec![0.; 4096 * 6];
        for block in long.as_chunks_mut::<6>().0 {
            block[1] = 1.;
            block[4] = -1.;
        }
        let w = Window::new(long.len(), 48e6, Some(3), &view(200, 0.));
        data.clear();
        reduce(&mut data, &long, 4096, 0, &[], Some(w.plot));
        points(&data);
    }

    #[test]
    fn singleton_replay_can_recenter_between_samples() {
        let window = |time, pan| Window::new(1, 1000., None, &view(time, pan));
        let wide = window(200, 0.);
        assert_eq!(wide.capture, -500.0..500.);
        assert_eq!(wide.pan, 0.);
        assert_eq!(wide.plot.position(0), 0.25);
        let first = window(20, -1000.);
        assert_eq!(first.pan, -500.);
        assert_eq!(first.visible, 0..1);
        for pan in [0., 1000.] {
            let centered = window(20, pan);
            assert_eq!(centered.pan, 0.);
            assert!(centered.visible.is_empty());
            assert_eq!(centered.overview.position(0), 0.);
        }
    }

    #[test]
    fn sparse_and_invalid_windows() {
        let w = Window::new(3, 1000., None, &view(20, 0.));
        assert!(w.visible.is_empty());
        let w = Window::new(3, 1000., Some(1), &view(20, 0.));
        assert_eq!(w.visible, 1..2);
        assert_eq!(w.plot.position(1), 0.5);
        for invalid in [
            view(1500, 0.),
            view(1000001, 0.),
            view(201, 0.),
            view(20, f64::INFINITY),
            view(20, f64::NAN),
            Viewport {
                width: 0,
                ..view(20, 0.)
            },
            Viewport {
                width: 4097,
                ..view(20, 0.)
            },
        ] {
            assert!(invalid.config().is_err());
        }
    }
}
