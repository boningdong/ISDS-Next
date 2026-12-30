use Decision::*;
use Edge::*;
use Mode::*;
use isds_acquisition::{trigger::*, *};

#[path = "trigger/continuity.rs"]
mod continuity;
#[path = "trigger/placement.rs"]
mod placement;

const BASE: Config = Config {
    source: 1,
    mode: Normal,
    edge: Rising,
    level_v: 0.,
    hysteresis_v: 0.,
};

fn channel(id: u8, values: &[f64]) -> Channel {
    Channel {
        id,
        label: format!("CH{id}"),
        requested: None,
        applied: None,
        samples: Samples::Volts(values.to_vec()),
    }
}

fn fixture(
    number: u64,
    values: &[f64],
    edit: impl FnOnce(&mut Metadata, &mut Vec<Channel>),
) -> Delivery {
    let settings = Settings {
        rate_hz: 1_000_000,
        samples_per_channel: values.len(),
    };
    let mut meta = Metadata {
        id: CaptureId {
            origin: Origin::Simulated,
            session: 8,
            number,
        },
        requested: settings,
        applied: Some(settings),
        first_index: Some((number - 1) * values.len() as u64),
        host_elapsed: Some(std::time::Duration::from_secs(1)),
        preceding: if number == 1 {
            Boundary::First
        } else {
            Boundary::Continuous
        },
        within: Continuity::Continuous,
    };
    let mut channels = vec![channel(1, values)];
    edit(&mut meta, &mut channels);
    Delivery {
        frame: Frame::new(meta, channels).unwrap(),
        skipped: 0,
    }
}

fn data(number: u64, values: &[f64]) -> Delivery {
    fixture(number, values, |_, _| {})
}

#[test]
fn suffix_search_respects_breaks_and_leaves_stream_priming_alone() {
    let mut detector = Trigger::new(BASE).unwrap();
    assert_eq!(detector.inspect(&data(1, &[-1.])).unwrap(), Waiting);
    let d = fixture(5, &[-1., 1., -1., 1., -1., 1.], |meta, _| {
        meta.within = Continuity::Breaks(vec![1, 3]);
    });
    assert_eq!(
        detector.find_in_frame(&d.frame, 2).unwrap().unwrap().index,
        5
    );
    assert_eq!(detector.find_in_frame(&d.frame, 5).unwrap(), None);
    assert_eq!(detector.find_in_frame(&d.frame, usize::MAX).unwrap(), None);
    hit(&mut detector, &data(2, &[1.]), BASE, 0);
}

fn hit(trigger: &mut Trigger, d: &Delivery, config: Config, index: usize) -> Event {
    let expected = Event {
        capture: d.frame.metadata().id,
        config,
        index,
    };
    let actual = trigger.inspect(d).unwrap();
    println!("{config:?} expected {index}, got {actual:?}");
    assert_eq!(actual, Triggered(expected));
    expected
}

fn simulated() -> Simulator {
    let mut sim = Simulator::new(7);
    sim.start(Settings {
        rate_hz: 1_000_000,
        samples_per_channel: 1024,
    })
    .unwrap();
    sim
}

fn pull(sim: &mut Simulator) -> Delivery {
    Delivery {
        frame: sim.pull().unwrap(),
        skipped: 0,
    }
}

#[test]
fn simulator_extrema_wait_for_true_crossings_in_every_mode() {
    let mut sim = simulated();
    let first = pull(&mut sim);
    let second = pull(&mut sim);
    let peak = 3.3 * (1. - (-160_f64 / 135.).exp()) / (1. - (-400_f64 / 135.).exp());
    let low = peak * (-240_f64 / 135.).exp();
    let Samples::Volts(rc) = &first.frame.channels()[1].samples else {
        panic!()
    };
    assert!((rc[0] - low).abs() < 1e-12 && (rc[160] - peak).abs() < 1e-12);
    // Solve the two exponentials for time in µs, independent of the detector.
    let rise = -135. * (1.65 / (3.3 - low)).ln();
    let fall = 160. - 135. * (1.65 / peak).ln();
    assert!((75.0..76.).contains(&rise) && (211.0..212.).contains(&fall));
    for (source, min, max, up, down) in [(1, 0., 3.3, 400, 160), (2, low, peak, 76, 212)] {
        let selected = |n, v: &[f64]| fixture(n, v, |_, channels| channels[0].id = source);
        for (edge, index, sign) in [(Rising, up, 1.), (Falling, down, -1.)] {
            for mode in [Auto, Normal, Single] {
                let interior = Config {
                    source,
                    mode,
                    edge,
                    level_v: 1.65,
                    ..BASE
                };
                hit(
                    &mut Trigger::new(interior).unwrap(),
                    &first,
                    interior,
                    index,
                );
                for level_v in [min, max] {
                    let config = Config {
                        level_v,
                        ..interior
                    };
                    let mut trigger = Trigger::new(config).unwrap();
                    for d in [&first, &second, &selected(1, &[min, max, min, max])] {
                        let decision = trigger.inspect(d).unwrap();
                        println!("{config:?} {:?} {decision:?}", d.frame.metadata().id);
                        assert_eq!(decision, if mode == Auto { FreeRun } else { Waiting });
                    }
                    let crossing = [level_v - sign, level_v, level_v + sign];
                    let d = selected(2, &crossing);
                    let event = hit(&mut trigger, &d, config, 2);
                    let next = selected(3, &crossing);
                    if mode == Single {
                        assert_eq!(trigger.inspect(&next), Ok(Frozen(event.capture)));
                        assert_eq!(
                            d.frame.channels()[0].samples,
                            Samples::Volts(crossing.to_vec())
                        );
                    } else {
                        hit(&mut trigger, &next, config, 2);
                    }
                }
            }
        }
    }
}

#[test]
fn noise_requires_the_full_margin_and_only_the_first_hit_is_reported() {
    for (edge, s) in [(Rising, 1.), (Falling, -1.)] {
        let config = Config {
            source: 13,
            edge,
            hysteresis_v: 0.5,
            ..BASE
        };
        let mut t = Trigger::new(config).unwrap();
        let values = [-0.1, 0.1, -0.49, 0.2, -0.5, 0., -0.1, 0.1, -1., 1., -0.1].map(|v| v * s);
        let d = fixture(1, &values, |_, chs| {
            chs[0].id = 13;
            chs.push(channel(1, &[1.; 11]));
        });
        hit(&mut t, &d, config, 7);
        let next = fixture(2, &[s; 11], |_, chs| chs[0].id = 13);
        assert_eq!(t.inspect(&next), Ok(Waiting));
    }
}

#[test]
fn edits_clear_priming_but_only_mode_change_or_arm_releases_single() {
    let single = Config {
        mode: Single,
        ..BASE
    };
    let edits = [
        Config {
            source: 2,
            ..single
        },
        Config {
            edge: Falling,
            ..single
        },
        Config {
            level_v: 0.5,
            ..single
        },
        Config {
            hysteresis_v: 0.5,
            ..single
        },
    ];
    for edit in edits {
        let mut t = Trigger::new(single).unwrap();
        assert_eq!(t.inspect(&data(1, &[-1.])), Ok(Waiting));
        t.configure(edit).unwrap();
        let after = fixture(
            2,
            &[if edit.edge == Falling { -1. } else { 1. }],
            |_, chs| chs[0].id = edit.source,
        );
        assert_eq!(t.inspect(&after), Ok(Waiting));
    }
    let mut t = Trigger::new(single).unwrap();
    let crossing = data(3, &[-1., 1.]);
    assert_eq!(t.inspect(&data(1, &[-1.])), Ok(Waiting));
    t.arm_single();
    assert_eq!(t.inspect(&data(2, &[1.])), Ok(Waiting));
    let event = hit(&mut t, &crossing, single, 1);
    for edit in edits.into_iter().chain([single]) {
        t.configure(edit).unwrap();
        assert_eq!(t.inspect(&data(4, &[-1., 1.])), Ok(Frozen(event.capture)));
    }
    t.arm_single();
    hit(&mut t, &data(5, &[-1., 1.]), single, 1);
    t.configure(BASE).unwrap();
    assert_eq!(t.inspect(&data(6, &[-1.])), Ok(Waiting));
    t.configure(single).unwrap();
    assert_eq!(t.inspect(&data(7, &[1.])), Ok(Waiting));
    hit(&mut t, &data(8, &[-1., 1.]), single, 1);
}

#[test]
fn rejected_and_identical_settings_keep_priming_and_latch() {
    let single = Config {
        mode: Single,
        ..BASE
    };
    let mut t = Trigger::new(single).unwrap();
    assert_eq!(t.inspect(&data(1, &[-1.])), Ok(Waiting));
    for (config, err) in [
        (Config { source: 0, ..BASE }, Error::InvalidSource),
        (
            Config {
                level_v: f64::NAN,
                ..BASE
            },
            Error::InvalidLevel,
        ),
        (
            Config {
                level_v: f64::INFINITY,
                ..BASE
            },
            Error::InvalidLevel,
        ),
        (
            Config {
                hysteresis_v: f64::NAN,
                ..BASE
            },
            Error::InvalidHysteresis,
        ),
        (
            Config {
                hysteresis_v: f64::INFINITY,
                ..BASE
            },
            Error::InvalidHysteresis,
        ),
        (
            Config {
                hysteresis_v: -1.,
                ..BASE
            },
            Error::InvalidHysteresis,
        ),
        (
            Config {
                level_v: -f64::MAX,
                hysteresis_v: f64::MAX,
                ..BASE
            },
            Error::InvalidMargin,
        ),
        (
            Config {
                edge: Falling,
                level_v: f64::MAX,
                hysteresis_v: 1.,
                ..BASE
            },
            Error::InvalidMargin,
        ),
    ] {
        assert_eq!(t.configure(config), Err(err));
    }
    t.configure(single).unwrap();
    let event = hit(&mut t, &data(2, &[1.]), single, 0);
    assert_eq!(
        t.configure(Config { source: 0, ..BASE }),
        Err(Error::InvalidSource)
    );
    assert_eq!(t.inspect(&data(3, &[-1.])), Ok(Frozen(event.capture)));
}
