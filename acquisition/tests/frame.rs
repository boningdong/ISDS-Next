use isds_acquisition::*;

fn fixture() -> (Metadata, Vec<Channel>) {
    let settings = Settings {
        rate_hz: 48_000_000,
        samples_per_channel: 4,
    };
    let metadata = Metadata {
        id: CaptureId {
            origin: Origin::Device,
            session: 71,
            number: 3,
        },
        requested: settings,
        applied: Some(settings),
        first_index: Some(17),
        host_elapsed: None,
        preceding: Boundary::Discontinuity,
        within: Continuity::Continuous,
    };
    let channel = |id, gain: &str, samples| Channel {
        id,
        label: format!("CH{id}"),
        requested: Some(InputSettings {
            gain: gain.into(),
            coupling: "DC".into(),
        }),
        applied: None,
        samples,
    };
    (
        metadata,
        vec![
            channel(2, "wide", Samples::AdcCodes(vec![255, 1, 2, 0])),
            channel(1, "low", Samples::Volts(vec![0.25, 0.5, 0.75, 1.])),
        ],
    )
}

#[test]
fn preserves_order_identity_units_and_independent_input_requests() {
    let (m, c) = fixture();
    let frame = Frame::new(m.clone(), c.clone()).unwrap();
    assert_eq!(frame.metadata(), &m);
    assert_eq!(frame.channels(), c);
    assert_eq!(frame.elapsed_seconds(0, 3), Some((3, 48_000_000)));
    assert_eq!(frame.elapsed_seconds(3, 0), None);
    assert_eq!(frame.elapsed_seconds(0, 4), None);
    println!("{frame:?}");
}

#[test]
fn gaps_and_unknown_clocks_limit_time_access() {
    let (mut m, c) = fixture();
    m.preceding = Boundary::Continuous;
    m.within = Continuity::Breaks(vec![2]);
    let frame = Frame::new(m.clone(), c.clone()).unwrap();
    assert_eq!(frame.elapsed_seconds(1, 2), None);
    assert_eq!(frame.elapsed_seconds(2, 3), Some((1, 48_000_000)));
    m.within = Continuity::Unknown;
    assert_eq!(
        Frame::new(m.clone(), c.clone())
            .unwrap()
            .elapsed_seconds(0, 1),
        None
    );
    m.applied = None;
    m.within = Continuity::Continuous;
    assert_eq!(Frame::new(m, c).unwrap().elapsed_seconds(0, 1), None);
}

#[test]
fn rejects_invalid_layouts_and_timing() {
    use FrameError::*;
    let (mut m, mut c) = fixture();
    assert_eq!(Frame::new(m.clone(), vec![]), Err(Empty));
    c[1].id = 2;
    assert_eq!(Frame::new(m.clone(), c.clone()), Err(InvalidChannel));
    c[1].id = 1;
    c[1].samples = Samples::Volts(vec![f64::NAN; 4]);
    assert_eq!(Frame::new(m.clone(), c.clone()), Err(NonfiniteVoltage));
    c[1].samples = Samples::Volts(vec![0.; 3]);
    assert_eq!(Frame::new(m.clone(), c), Err(LengthMismatch));
    let (_, c) = fixture();
    for indices in [vec![], vec![0], vec![4], vec![1, 1], vec![3, 2]] {
        m.within = Continuity::Breaks(indices);
        assert_eq!(Frame::new(m.clone(), c.clone()), Err(InvalidBreaks));
    }
    m.within = Continuity::Continuous;
    m.first_index = Some(u64::MAX);
    assert_eq!(Frame::new(m.clone(), c.clone()), Err(Overflow));
    m.first_index = None;
    m.requested.rate_hz = 0;
    assert_eq!(Frame::new(m, c), Err(InvalidRate));
}
