use super::*;

#[test]
fn repositioning_one_frozen_event_keeps_both_channels_and_exact_times() {
    let make = || {
        fixture(1, &[-1., 1., 2., 3., 4.], |_, ch| {
            ch.push(channel(2, &[5., 6., 7., 8., 9.]))
        })
    };
    let d = make();
    let config = Config {
        mode: Single,
        ..BASE
    };
    let mut t = Trigger::new(config).unwrap();
    let event = hit(&mut t, &d, config, 1);
    assert_eq!(Position::default().percent, 50);
    let middle = usize::MAX / 2;
    for (width, percent, zero, samples, slots) in [
        (5, 0, 0, 1..5, 0..4),
        (51, 2, 1, 0..5, 0..5),
        (5, 50, 2, 0..4, 1..5),
        (4, 50, 2, 0..3, 1..4),
        (51, 98, 49, 0..3, 48..51),
        (5, 100, 4, 0..2, 3..5),
        (1, 50, 0, 1..2, 0..1),
        (usize::MAX, 50, middle, 0..5, middle - 1..middle + 4),
        (
            usize::MAX,
            100,
            usize::MAX - 1,
            0..2,
            usize::MAX - 2..usize::MAX,
        ),
    ] {
        let view = Position { percent }.place(event, &d.frame, width).unwrap();
        println!(
            "{percent}% width {width} zero {} {:?} -> {:?}",
            view.zero_slot(),
            view.samples(),
            view.slots()
        );
        assert_eq!(
            (view.zero_slot(), view.samples(), view.slots()),
            (zero, samples, slots)
        );
        assert_eq!(view.relative_seconds(1), Some((0, 1_000_000)));
    }
    let view = Position::default().place(event, &d.frame, 5).unwrap();
    assert_eq!(view.relative_seconds(0), Some((-1, 1_000_000)));
    assert_eq!(view.relative_seconds(3), Some((2, 1_000_000)));
    assert_eq!(view.relative_seconds(4), None);
    assert_eq!(t.inspect(&data(2, &[-1., 1.])), Ok(Frozen(event.capture)));
    assert_eq!(d.frame, make().frame);
}

#[test]
fn only_adjacent_samples_appear_and_only_confirmed_clocks_supply_time() {
    let position = Position::default();
    let mut t = Trigger::new(BASE).unwrap();
    let d = fixture(1, &[-1., -1., 1., 1., 1.], |m, _| {
        m.within = Continuity::Breaks(vec![1, 4])
    });
    let event = hit(&mut t, &d, BASE, 2);
    let view = position.place(event, &d.frame, 9).unwrap();
    assert_eq!((view.samples(), view.slots()), (1..4, 3..6));
    assert_eq!(view.relative_seconds(0), None);
    assert_eq!(view.relative_seconds(4), None);
    assert_eq!(view.relative_seconds(1), Some((-1, 1_000_000)));
    for known in [true, false] {
        let d = fixture(1, &[-1., 1.], |m, _| {
            m.first_index = None;
            if !known {
                m.applied = None;
            }
        });
        let event = hit(&mut t, &d, BASE, 1);
        let view = position.place(event, &d.frame, 5).unwrap();
        assert_eq!(view.slots(), 1..3);
        assert_eq!(view.relative_seconds(0), known.then_some((-1, 1_000_000)));
    }
    assert_eq!(t.inspect(&data(1, &[-1.])), Ok(Waiting));
    let first = data(2, &[1.]);
    let event = hit(&mut t, &first, BASE, 0);
    assert_eq!(
        position.place(event, &first.frame, 5).unwrap().slots(),
        2..3
    );
}

#[test]
fn invalid_placement_cannot_change_the_event() {
    use PlacementError::*;
    let d = data(1, &[-1., 1.]);
    let event = hit(&mut Trigger::new(BASE).unwrap(), &d, BASE, 1);
    let p = Position::default();
    assert_eq!(p.place(event, &d.frame, 0).unwrap_err(), EmptyWindow);
    assert_eq!(
        Position { percent: 101 }
            .place(event, &d.frame, 3)
            .unwrap_err(),
        InvalidPercent
    );
    assert_eq!(
        p.place(event, &data(2, &[-1., 1.]).frame, 3).unwrap_err(),
        UnmatchedEvent
    );
    assert_eq!(
        p.place(Event { index: 2, ..event }, &d.frame, 3)
            .unwrap_err(),
        UnmatchedEvent
    );
    let unknown = fixture(1, &[-1., 1.], |m, _| m.within = Continuity::Unknown);
    assert_eq!(
        p.place(event, &unknown.frame, 3).unwrap_err(),
        UnknownContinuity
    );
    assert_eq!(p.place(event, &d.frame, 3).unwrap().samples(), 0..2);
}
