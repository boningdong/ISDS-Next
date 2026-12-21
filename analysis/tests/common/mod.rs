use isds_acquisition::*;

pub fn metadata(count: usize) -> Metadata {
    let settings = Settings {
        rate_hz: 1_000_000,
        samples_per_channel: count,
    };
    Metadata {
        id: CaptureId {
            origin: Origin::Simulated,
            session: 7,
            number: 3,
        },
        requested: settings,
        applied: Some(settings),
        first_index: Some(200),
        host_elapsed: None,
        preceding: Boundary::Discontinuity,
        within: Continuity::Continuous,
    }
}

pub fn channel(id: u8, samples: Samples) -> Channel {
    Channel {
        id,
        label: format!("CH{id}"),
        requested: None,
        applied: None,
        samples,
    }
}

pub fn volts(values: Vec<f64>) -> Frame {
    Frame::new(
        metadata(values.len()),
        vec![channel(1, Samples::Volts(values))],
    )
    .unwrap()
}
