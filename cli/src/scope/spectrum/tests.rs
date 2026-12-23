use super::*;
use isds_acquisition::{Frame, Samples, Simulator, Source};
use std::f64::consts::TAU;

#[test]
fn nyquist_requires_a_real_bin_for_each_harmonic_on_both_channels() {
    let source = fixture(1_000_000, false);
    let frame = &source.snapshot().unwrap().frame;
    for n in [101, 100] {
        let mut meta = frame.metadata().clone();
        meta.requested.samples_per_channel = n;
        meta.applied = Some(isds_acquisition::Settings {
            rate_hz: 80_000,
            samples_per_channel: n,
        });
        for (period, hz, odd, even) in [
            (2, 40., [None, None, None], [Some(50), None, None]),
            (4, 20., [Some(25), None, None], [Some(25), Some(50), None]),
            (
                6,
                80. / 6.,
                [Some(17), Some(34), None],
                [Some(17), Some(33), Some(50)],
            ),
        ] {
            for target in [1, 2] {
                let mut channels = frame.channels().to_vec();
                channels.reverse();
                for ch in &mut channels {
                    ch.samples = Samples::Volts(
                        (0..n)
                            .map(|j| {
                                if ch.id != target {
                                    1.
                                } else if j % period == 1 {
                                    2.
                                } else {
                                    0.
                                }
                            })
                            .collect(),
                    );
                }
                let snap = Snapshot::recorded(Frame::new(meta.clone(), channels).unwrap());
                let rows = analyze(&snap);
                let channel = rows[usize::from(target - 1)].as_ref().unwrap();
                assert_eq!(channel.indices, if n == 101 { odd } else { even });
                let values = channel.values();
                assert_eq!(values[0], format!("{hz:.2} kHz"));
                assert_eq!(values[period / 2] == "—", n == 101);
                assert_eq!(
                    rows[usize::from(2 - target)].as_ref().unwrap().values(),
                    ["—"; 4]
                );
            }
        }
    }
}

#[test]
fn cached_bins_follow_eviction_history_pending_waiting_and_single() {
    use super::super::view::Tab;
    use crossterm::event::KeyCode;
    let mut sim = Simulator::new(42);
    let mut v = View::default();
    sim.start(v.settings).unwrap();
    let check = |v: &mut View| {
        let selected = v.snapshot().unwrap();
        let id = selected.frame.metadata().id;
        let rate = selected.settings.rate_hz;
        for tab in [Tab::Spectrum, Tab::Recordings, Tab::Scope] {
            v.key(KeyCode::Char('v').into());
            assert_eq!(v.tab, tab);
            for ch in v.spectra().unwrap() {
                let fft = &ch.as_ref().unwrap().fft;
                assert_eq!((fft.capture, fft.rate_hz), (id, rate));
            }
        }
        id
    };
    for i in 0..34 {
        v.accept(sim.pull().unwrap()).unwrap();
        if i >= 31 {
            check(&mut v);
        }
    }
    let latest = check(&mut v);
    v.browse(-1);
    let older = check(&mut v);
    assert_ne!(older, latest);
    assert_eq!(v.history_position(), Some((31, 32)));
    v.browse(1);
    assert_eq!(check(&mut v), latest);
    v.key(KeyCode::Char('f').into());
    v.accept(sim.pull().unwrap()).unwrap();
    assert!(v.held && v.pending());
    assert_eq!(check(&mut v), latest);
    v.key(KeyCode::Char('g').into());
    assert!(!v.held);
    sim.configure(v.settings).unwrap();
    v.config.level_v = 9.;
    v.accept(sim.pull().unwrap()).unwrap();
    assert!(v.waiting);
    assert_eq!(check(&mut v), latest);
    v.config.level_v = 1.65;
    v.key(KeyCode::Char('g').into());
    v.accept(sim.pull().unwrap()).unwrap();
    assert!(v.held && !v.pending());
    assert_ne!(check(&mut v), latest);
    assert_eq!(v.snapshot().unwrap().settings.rate_hz, 4_000_000);
}

fn projection(values: &[f64], k: usize) -> f64 {
    let step = TAU * k as f64 / values.len() as f64;
    let (a, b) = values.iter().enumerate().fold((0., 0.), |(a, b), (i, v)| {
        let (sin, cos) = (step * i as f64).sin_cos();
        (a + v * cos, b + v * sin)
    });
    2. * a.hypot(b) / values.len() as f64
}

fn fixture(rate: u32, custom: bool) -> View {
    let mut v = View::default();
    v.settings.rate_hz = rate;
    let mut sim = Simulator::new(11);
    sim.start(v.settings).unwrap();
    let mut frame = sim.pull().unwrap();
    if custom {
        let mut channels = frame.channels().to_vec();
        for (c, period) in channels.iter_mut().zip([100, 80]) {
            c.samples = Samples::Volts(
                (0..16000)
                    .map(|j| if j % period < 21 { 2.5 } else { 0.5 })
                    .collect(),
            );
        }
        frame = Frame::new(frame.metadata().clone(), channels).unwrap();
    }
    v.accept(frame).unwrap();
    v
}

#[test]
fn independent_projections_match_both_rows_and_bin_positions() {
    for (rate, custom, base) in [
        (1_000_000, false, [40, 40]),
        (1_000_000, true, [160, 200]),
        (16_000_000, false, [3, 3]),
    ] {
        let v = fixture(rate, custom);
        let snap = v.snapshot().unwrap();
        for (i, result) in v.spectra().unwrap().iter().enumerate() {
            let channel = result.as_ref().unwrap();
            let Samples::Volts(samples) = &snap.frame.channels()[i].samples else {
                panic!()
            };
            let hz = if custom { [10000., 12500.][i] } else { 2500. };
            assert!((1. / channel.fundamental.unwrap() - 1. / hz).abs() <= 1. / rate as f64);
            let indices = if rate == 16_000_000 {
                [3, 5, 8]
            } else {
                [base[i], 2 * base[i], 3 * base[i]]
            };
            assert_eq!(channel.indices, indices.map(Some));
            assert_eq!(channel.fft.capture, snap.frame.metadata().id);
            assert_eq!(channel.fft.bins.len(), 8001);
            for k in indices.into_iter().chain([base[i] - 1, base[i] + 1]) {
                let bin = channel.fft.bins[k];
                let volts = projection(samples, k);
                let db = 20. * volts.log10();
                eprintln!(
                    "rate={rate} custom={custom} CH{} k={k} expected={volts} V {db} dBV observed={bin:?}",
                    i + 1
                );
                assert!((bin.frequency_hz - k as f64 * rate as f64 / 16000.).abs() < 1e-6);
                assert!((bin.peak_volts - volts).abs() < 1e-9);
                if db >= -70. {
                    assert!((bin.peak_dbv.unwrap() - db).abs() < 0.01);
                    if let Some(j) = indices.iter().position(|x| *x == k) {
                        assert_eq!(channel.values()[j + 1], format!("{db:.1} dBV"));
                    }
                }
            }
        }
    }
}

#[test]
fn endpoint_and_shared_columns_keep_the_tallest_stem() {
    let v = fixture(1_000_000, true);
    let ch = v.spectra().unwrap()[0].as_ref().unwrap();
    let mut s = Screen::new((80, 24));
    plot(&mut s, ch, TRACE[0], 80, 15, 10);
    assert_eq!(
        s.buffer.content[3 * 80 + 77]
            .symbol()
            .chars()
            .next()
            .unwrap(),
        '▼'
    );
    let mut bins = ch.fft.clone();
    for bin in &mut bins.bins {
        bin.peak_dbv = None
    }
    for (i, db) in [(40, -30.), (41, -50.)] {
        bins.bins[i].peak_dbv = Some(db)
    }
    let shared = Channel {
        fft: bins,
        indices: [None; 3],
        fundamental: None,
    };
    let mut s = Screen::new((80, 24));
    plot(&mut s, &shared, TRACE[0], 80, 20, 50);
    assert_eq!(
        s.buffer.content[12 * 80 + 12]
            .symbol()
            .chars()
            .next()
            .unwrap(),
        '┃'
    );
    assert_ne!(
        s.buffer.content[11 * 80 + 12]
            .symbol()
            .chars()
            .next()
            .unwrap(),
        '┃'
    );
}

#[test]
fn unavailable_cycles_and_missing_harmonics_do_not_fabricate_readings() {
    assert_eq!(harmonics(Some(250.), 1000, 16), [Some(4), Some(8), None]);
    assert_eq!(harmonics(Some(60.), 1000, 10), [Some(1), None, Some(2)]);
    assert_eq!(harmonics(Some(250.1), 1000, 16), [Some(4), None, None]);
    let v = fixture(48_000_000, false);
    let ch = v.spectra().unwrap()[0].as_ref().unwrap();
    assert_eq!(ch.values(), ["—"; 4]);
    assert!(ch.visible(25000.).next().is_some());
    let v = fixture(1_000_000, true);
    let ch = v.spectra().unwrap()[1].as_ref().unwrap();
    assert_eq!(ch.visible(10000.).count(), 0);
    assert_eq!(ch.values()[0], "12.50 kHz");
    let mut snapshot = fixture(1_000_000, false);
    let channels = snapshot.spectra().unwrap();
    assert!(channels[0].is_ok());
    let f = &snapshot.snapshot().unwrap().frame;
    let mut meta = f.metadata().clone();
    meta.id.number += 1;
    let mut channels = f.channels().to_vec();
    for c in &mut channels {
        c.samples = Samples::Volts(vec![1.; 16000])
    }
    snapshot
        .accept(Frame::new(meta, channels).unwrap())
        .unwrap();
    let flat = snapshot.spectra().unwrap()[0].as_ref().unwrap();
    assert_eq!(flat.visible(50000.).count(), 0);
    assert_eq!(flat.values(), ["—"; 4]);
}
