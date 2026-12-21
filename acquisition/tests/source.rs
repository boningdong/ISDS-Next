use isds_acquisition::*;

const BASE: Settings = Settings {
    rate_hz: 1_000_000,
    samples_per_channel: 161,
};

fn script() -> Vec<Frame> {
    use SourceError::*;
    let mut sim = Simulator::new(37);
    assert_eq!(sim.capabilities().channels, &[1, 2]);
    assert_eq!(
        sim.capabilities().rates_hz,
        &[1_000_000, 4_000_000, 8_000_000, 16_000_000, 48_000_000]
    );
    assert_eq!(sim.pull(), Err(Stopped));
    assert_eq!(sim.configure(BASE), Err(Stopped));
    assert_eq!(
        sim.start(Settings { rate_hz: 0, ..BASE }),
        Err(UnsupportedRate)
    );
    sim.start(BASE).unwrap();
    let a = sim.pull().unwrap();
    assert_eq!(sim.start(BASE), Err(AlreadyRunning));
    assert_eq!(
        sim.configure(Settings {
            rate_hz: 2_000_000,
            ..BASE
        }),
        Err(UnsupportedRate)
    );
    for n in [0, 65_537, usize::MAX] {
        assert_eq!(
            sim.configure(Settings {
                samples_per_channel: n,
                ..BASE
            }),
            Err(InvalidCount)
        );
    }
    let b = sim.pull().unwrap();
    let short = Settings {
        samples_per_channel: 1,
        ..BASE
    };
    sim.configure(short).unwrap();
    let c = sim.pull().unwrap();
    let fast = Settings {
        rate_hz: 4_000_000,
        ..BASE
    };
    sim.configure(fast).unwrap();
    let d = sim.pull().unwrap();
    sim.stop().unwrap();
    assert_eq!(sim.stop(), Err(Stopped));
    assert_eq!(sim.pull(), Err(Stopped));
    sim.start(BASE).unwrap();
    let e = sim.pull().unwrap();
    assert_eq!(a.channels(), e.channels());
    assert_eq!(a.channels()[0].label, "PWM input");
    assert_eq!(a.channels()[1].label, "RC output");
    assert_ne!(a.channels(), b.channels());
    assert_eq!(d.channels()[0].samples, Samples::Volts(vec![3.3; 161]));
    let frames = vec![a, b, c, d, e];
    use Boundary::*;
    let expected = [
        (BASE, 0, First),
        (BASE, 161, Continuous),
        (short, 322, Continuous),
        (fast, 0, Discontinuity),
        (BASE, 0, Discontinuity),
    ];
    for (i, (frame, (settings, offset, boundary))) in frames.iter().zip(expected).enumerate() {
        let m = frame.metadata();
        println!("{m:?}");
        assert_eq!(
            m.id,
            CaptureId {
                origin: Origin::Simulated,
                session: 37,
                number: i as u64 + 1
            }
        );
        assert_eq!(m.first_index, Some(offset));
        assert_eq!(m.preceding, boundary);
        assert_eq!(m.within, Continuity::Continuous);
        assert_eq!(m.requested, settings);
        assert_eq!(m.applied, Some(settings));
    }
    frames
}

#[test]
fn deterministic_reconfiguration_rejection_and_restart() {
    assert_eq!(script(), script());
}

// A single-channel source with one injected disconnect and no external resources.
struct Fixture {
    running: bool,
    disconnect: bool,
}

impl Source for Fixture {
    fn capabilities(&self) -> Capabilities<'_> {
        Capabilities {
            channels: &[3],
            rates_hz: &[123],
            max_samples_per_channel: 1,
        }
    }
    fn start(&mut self, settings: Settings) -> Result<(), SourceError> {
        if self.running {
            return Err(SourceError::AlreadyRunning);
        }
        self.capabilities().validate(settings)?;
        self.running = true;
        Ok(())
    }
    fn configure(&mut self, settings: Settings) -> Result<(), SourceError> {
        if !self.running {
            return Err(SourceError::Stopped);
        }
        self.capabilities().validate(settings)
    }
    fn stop(&mut self) -> Result<(), SourceError> {
        if !self.running {
            return Err(SourceError::Stopped);
        }
        self.running = false;
        Ok(())
    }
    fn pull(&mut self) -> Result<Frame, SourceError> {
        if !self.running {
            return Err(SourceError::Stopped);
        }
        if self.disconnect {
            self.disconnect = false;
            self.stop()?;
            return Err(SourceError::Disconnected);
        }
        let settings = Settings {
            rate_hz: 123,
            samples_per_channel: 1,
        };
        Frame::new(
            Metadata {
                id: CaptureId {
                    origin: Origin::Simulated,
                    session: 88,
                    number: 1,
                },
                requested: settings,
                applied: Some(settings),
                first_index: Some(0),
                host_elapsed: None,
                preceding: Boundary::First,
                within: Continuity::Continuous,
            },
            vec![Channel {
                id: 3,
                label: "fixture".into(),
                requested: None,
                applied: None,
                samples: Samples::Volts(vec![1.]),
            }],
        )
        .map_err(SourceError::InvalidFrame)
    }
}

fn consume(source: &mut dyn Source) -> Result<Vec<u8>, SourceError> {
    let settings = Settings {
        rate_hz: source.capabilities().rates_hz[0],
        samples_per_channel: 1,
    };
    source.start(settings)?;
    let frame = source.pull()?;
    source.stop()?;
    Ok(frame.channels().iter().map(|c| c.id).collect())
}

#[test]
fn consumer_uses_advertised_capabilities_and_recovers_after_disconnect() {
    let mut fixture = Fixture {
        running: false,
        disconnect: true,
    };
    assert_eq!(consume(&mut Simulator::new(1)), Ok(vec![1, 2]));
    assert_eq!(fixture.start(BASE), Err(SourceError::UnsupportedRate));
    assert_eq!(consume(&mut fixture), Err(SourceError::Disconnected));
    assert!(!fixture.running);
    assert_eq!(consume(&mut fixture), Ok(vec![3]));
    assert!(!fixture.running);
}
