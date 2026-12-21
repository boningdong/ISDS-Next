use super::*;

#[test]
fn plateaus_confirm_on_departure_and_never_bridge_gaps() {
    for (edge, s) in [(Rising, 1.), (Falling, -1.)] {
        for hysteresis_v in [0., 0.5] {
            let config = Config {
                edge,
                hysteresis_v,
                ..BASE
            };
            let start = data(1, &[-s, 0., 0.]);
            let mut end = data(2, &[0., 0., s]);
            let full = [-s, 0., 0., 0., 0., s];
            let mut t = Trigger::new(config).unwrap();
            hit(&mut t, &data(1, &full), config, 5);
            assert_eq!(t.inspect(&start), Ok(Waiting));
            hit(&mut t, &end, config, 2);
            assert_eq!(t.inspect(&start), Ok(Waiting));
            assert_eq!(t.inspect(&data(2, &[0., 0., -s])), Ok(Waiting));
            hit(&mut t, &data(3, &[s, s, s]), config, 0);
            assert_eq!(t.inspect(&start), Ok(Waiting));
            end.skipped = 1;
            assert_eq!(t.inspect(&end), Ok(Waiting));
            let broken = fixture(1, &full, |m, _| m.within = Continuity::Breaks(vec![3]));
            assert_eq!(t.inspect(&broken), Ok(Waiting));
            let recovered = fixture(2, &[-s, s, -s, s, -s, s], |m, _| {
                m.within = Continuity::Breaks(vec![1, 3])
            });
            hit(&mut t, &recovered, config, 5);
        }
    }
}

#[test]
fn empty_poll_preserves_single_while_restart_and_failure_reset_only_adjacency() {
    let config = Config {
        mode: Single,
        ..BASE
    };
    for reset in [false, true] {
        let mut t = Trigger::new(config).unwrap();
        assert_eq!(t.inspect(&data(1, &[-1.])), Ok(Waiting));
        if reset {
            t.reset_adjacency();
            assert_eq!(t.inspect(&data(2, &[1.])), Ok(Waiting));
            assert_eq!(t.inspect(&data(3, &[-1.])), Ok(Waiting));
        }
        // An empty poll supplies no delivery to inspect.
        let n = if reset { 4 } else { 2 };
        let event = hit(&mut t, &data(n, &[1.]), config, 0);
        t.reset_adjacency();
        assert_eq!(
            t.inspect(&data(n + 1, &[-1., 1.])),
            Ok(Frozen(event.capture))
        );
    }
}

#[test]
fn simulator_edge_at_start_of_second_pull_needs_the_previous_sample() {
    let mut sim = Simulator::new(9);
    sim.start(Settings {
        rate_hz: 1_000_000,
        samples_per_channel: 400,
    })
    .unwrap();
    let config = Config {
        level_v: 1.65,
        ..BASE
    };
    let mut t = Trigger::new(config).unwrap();
    assert_eq!(t.inspect(&pull(&mut sim)), Ok(Waiting));
    hit(&mut t, &pull(&mut sim), config, 0);
    hit(&mut t, &pull(&mut sim), config, 0);
}

#[test]
fn any_unconfirmed_neighbor_blocks_carry() {
    let check = |left: Delivery, right: Delivery| {
        let mut t = Trigger::new(BASE).unwrap();
        println!(
            "{:?} -> {:?}, skipped {}",
            left.frame.metadata(),
            right.frame.metadata(),
            right.skipped
        );
        assert_eq!(t.inspect(&left), Ok(Waiting));
        assert_eq!(t.inspect(&right), Ok(Waiting));
        hit(&mut t, &data(3, &[-1., 1.]), BASE, 1);
    };
    let pair = |edit: fn(&mut Metadata, &mut Vec<Channel>)| {
        check(data(1, &[-1.]), fixture(2, &[1.], edit));
    };
    pair(|m, _| m.id.number += 1);
    pair(|m, _| m.id.session += 1);
    pair(|m, _| m.id.origin = Origin::Device);
    pair(|m, _| m.first_index = None);
    pair(|m, _| m.first_index = Some(2));
    pair(|m, _| m.preceding = Boundary::First);
    pair(|m, _| m.preceding = Boundary::Unknown);
    pair(|m, _| m.preceding = Boundary::Discontinuity);
    pair(|m, _| m.requested.rate_hz += 1);
    pair(|m, _| m.applied.as_mut().unwrap().rate_hz += 1);
    pair(|m, _| m.applied = None);
    pair(|m, _| m.requested.samples_per_channel += 1);
    pair(|_, ch| {
        ch[0].requested = Some(InputSettings {
            gain: "1".into(),
            coupling: "AC".into(),
        })
    });
    pair(|_, ch| {
        ch[0].applied = Some(InputSettings {
            gain: "2".into(),
            coupling: "DC".into(),
        })
    });
    check(
        data(1, &[-1.]),
        fixture(2, &[1., 1.], |m, _| {
            m.first_index = Some(1);
            m.requested.samples_per_channel = 1;
        }),
    );
    check(
        fixture(1, &[-1.], |m, _| m.first_index = None),
        data(2, &[1.]),
    );
    check(
        fixture(1, &[-1.], |m, _| m.first_index = Some(u64::MAX)),
        fixture(2, &[1.], |m, _| m.first_index = Some(0)),
    );
    check(
        fixture(1, &[-1.], |m, _| m.id.number = u64::MAX),
        fixture(2, &[1.], |m, _| m.id.number = 0),
    );
    check(
        fixture(1, &[-1., -1.], |m, _| {
            m.within = Continuity::Breaks(vec![1])
        }),
        data(2, &[1., 1.]),
    );
    check(
        data(1, &[-1., -1.]),
        fixture(2, &[1., 1.], |m, _| m.within = Continuity::Breaks(vec![1])),
    );
}

#[test]
fn invalid_input_clears_priming_without_emitting_or_consuming_single() {
    for mode in [Single, Auto, Normal] {
        let config = Config { mode, ..BASE };
        for (bad, error) in [
            (
                fixture(2, &[1.], |_, ch| ch[0].id = 2),
                Error::MissingChannel,
            ),
            (
                fixture(2, &[1.], |_, ch| {
                    ch[0].samples = Samples::AdcCodes(vec![255])
                }),
                Error::ExpectedVolts,
            ),
            (
                fixture(2, &[1.], |m, _| m.within = Continuity::Unknown),
                Error::UnknownContinuity,
            ),
        ] {
            let mut t = Trigger::new(config).unwrap();
            let miss = if mode == Auto { FreeRun } else { Waiting };
            assert_eq!(t.inspect(&data(1, &[-1.])), Ok(miss));
            assert_eq!(t.inspect(&bad), Err(error));
            assert_eq!(t.inspect(&data(2, &[1.])), Ok(miss));
            let mixed = fixture(3, &[-1., 1.], |_, ch| {
                ch.push(Channel {
                    samples: Samples::AdcCodes(vec![0, 255]),
                    ..channel(2, &[])
                })
            });
            hit(&mut t, &mixed, config, 1);
        }
    }
}
