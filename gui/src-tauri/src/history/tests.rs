use super::*;
use isds_acquisition::{CaptureId, Channel, Frame, Metadata};
use std::time::Duration;

fn capture(number: u64, index: Option<u64>, within: Continuity) -> Snapshot {
    let settings = Settings {
        rate_hz: 1000,
        samples_per_channel: 100,
    };
    let meta = Metadata {
        id: CaptureId {
            origin: if index.is_some() {
                Origin::Simulated
            } else {
                Origin::Device
            },
            session: 42,
            number,
        },
        requested: settings,
        applied: index.map(|_| settings),
        first_index: index,
        // A transport duration is not a timestamp.
        host_elapsed: Some(Duration::from_millis(83)),
        preceding: Boundary::Unknown,
        within,
    };
    let channels = [1, 2]
        .into_iter()
        .map(|id| Channel {
            id,
            label: format!("CH{id}"),
            requested: None,
            applied: None,
            samples: Samples::Volts(
                (0..100)
                    .map(|k| {
                        let t = (index.unwrap_or_default() + k) as f64 / 1000.;
                        (t * std::f64::consts::TAU).sin() * f64::from(id)
                    })
                    .collect(),
            ),
        })
        .collect();
    Snapshot::recorded(Frame::new(meta, channels).unwrap())
}

fn decoded(r: &Rolling<'_>, lane: usize, width: usize, overview: bool) -> Vec<(f32, f32)> {
    let mut bytes = vec![];
    r.trace(&mut bytes, lane, width, overview);
    let count = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
    assert_eq!(bytes.len(), 4 + 8 * count);
    assert!(count <= 16384);
    bytes[4..]
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| {
            (
                f32::from_le_bytes(b[..4].try_into().unwrap()),
                f32::from_le_bytes(b[4..].try_into().unwrap()),
            )
        })
        .collect()
}

#[test]
fn slow_signal_keeps_sample_times_extrema_and_holes_on_both_axes() {
    let mut h = History::default();
    let now = Instant::now();
    for k in 0..250 {
        if (190..200).contains(&k) {
            continue;
        }
        let within = if k == 220 {
            Continuity::Breaks(vec![50])
        } else {
            Continuity::Continuous
        };
        h.accept(&capture(k + 1, Some(k * 100), within), 1, now);
    }
    let r = h.view(10e6, 0.).unwrap();
    assert_eq!(r.duration, 10e6);
    assert!(!r.receipt);
    for lane in [0, 1] {
        for overview in [true, false] {
            let points = decoded(&r, lane, 1000, overview);
            assert_eq!(
                points.iter().filter(|(x, _)| x.is_sign_negative()).count(),
                91
            );
            assert!(points[0].0.is_sign_negative() && points[0].0 == 0.);
            assert!(points.iter().all(|(x, _)| !(0.4..0.5).contains(&x.abs())));
            for edge in [-0.5, -0.705] {
                assert!(points.iter().any(|(x, _)| *x == edge));
            }
            for second in (0..10).filter(|&k| k != 4) {
                for (phase, sign) in [(0.25, 1.), (0.75, -1.)] {
                    let expected = (second as f32 + phase) / 10.;
                    assert!(points.iter().any(|(x, y)| (x.abs() - expected).abs() < 1e-6
                        && *y == sign * (lane + 1) as f32));
                }
            }
            println!(
                "lane={lane} overview={overview} {} points, 91 segments, 1 Hz extrema, 4–5 s missing",
                points.len()
            );
        }
    }
    let panned = h.view(1e6, -5e6).unwrap();
    assert!(decoded(&panned, 0, 4096, false).is_empty());
    assert!(!decoded(&panned, 0, 4096, true).is_empty());
    assert_eq!(h.view(1e6, -20e6).unwrap().offset, -9e6);
}

#[test]
fn receipt_jitter_overlap_duplicates_and_incompatible_clocks() {
    let mut h = History::default();
    let now = Instant::now();
    for (number, ms) in [(1, 0), (1, 50), (3, 350), (4, 375)] {
        h.accept(
            &capture(number, None, Continuity::Unknown),
            1,
            now + Duration::from_millis(ms),
        );
    }
    let r = h.view(1e6, 0.).unwrap();
    assert!(r.receipt);
    assert_eq!(r.duration, 475000.);
    let starts: Vec<_> = decoded(&r, 0, 1, false)
        .into_iter()
        .filter(|(x, _)| x.is_sign_negative())
        .map(|p| p.0)
        .collect();
    assert_eq!(starts, [-0.525, -0.9]);
    for (id, index, revision) in [
        (5, Some(500), 1),
        (6, Some(100), 1),
        (7, Some(200), 2),
        (8, None, 2),
    ] {
        h.accept(&capture(id, index, Continuity::Continuous), revision, now);
        assert_eq!(h.blocks.len(), 1);
    }
}

#[test]
fn high_rate_slow_reads_and_capacity_stay_bounded() {
    use isds_acquisition::{Simulator, Source};
    let mut sim = Simulator::new(55);
    sim.start(Settings {
        rate_hz: 48_000_000,
        samples_per_channel: 96,
    })
    .unwrap();
    let mut h = History::default();
    let now = Instant::now();
    for i in 0..5000 {
        let frame = sim.pull().unwrap();
        if i % 5 != 0 {
            h.accept(&Snapshot::recorded(frame), 1, now);
        }
        assert!(h.blocks.len() <= 2048 && h.storage() <= 16 * 1024 * 1024);
    }
    assert_eq!(h.blocks.len(), 2048);
    let r = h.view(10e6, 0.).unwrap();
    let points = decoded(&r, 0, 4096, false);
    assert_eq!(
        points.iter().filter(|(x, _)| x.is_sign_negative()).count(),
        2048
    );
    println!(
        "48 MSa/s 5000 captures, 4000 accepted, {} bytes, {} points",
        h.storage(),
        points.len()
    );
    let input = [-1., 2.].repeat(8000);
    let mut peak = 0;
    for i in 0..1500 {
        h.push(Block {
            start: i as f64 * 16000.,
            end: (i + 1) as f64 * 16000.,
            lanes: [compress(&input, 32), compress(&input, 32)],
        });
        peak = peak.max(h.storage());
        assert!(h.storage() <= 16 * 1024 * 1024);
    }
    println!(
        "capacity stress peak={peak} final={} blocks={} deque capacity={}",
        h.storage(),
        h.blocks.len(),
        h.blocks.capacity()
    );
    assert!(h.blocks.len() < 1500);
}
