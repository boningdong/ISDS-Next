use isds_acquisition::{
    Delivery, Settings,
    trigger::{Config, Decision, Mode, Trigger},
};
use isds_instrument::{
    failure::Failure,
    progress::healthy,
    shutdown,
    snapshot::{Snapshot, TRIGGER, trigger_error},
};
use isds_session::{LiveHost, Role, SharedClient, Source, start_shared};
use std::time::Instant;

pub struct Live {
    pub host: Option<LiveHost>,
    pub client: SharedClient,
    pub state: isds_session::Snapshot,
    pub frame: Option<Snapshot>,
    pub hold: Option<&'static str>,
    pub waiting: bool,
    pub last: u64,
    pub progress: Instant,
    detector: Trigger,
}

fn initial(source: Source) -> Settings {
    match source {
        Source::Simulator => Settings {
            rate_hz: 1_000_000,
            samples_per_channel: 16_000,
        },
        Source::Device => {
            let preset = isds_device::CaptureSettings::default();
            Settings {
                rate_hz: preset.rate_hz,
                samples_per_channel: preset.samples_per_channel,
            }
        }
    }
}

// Offline builds reject the device before election, including retries.
#[cfg(any(feature = "offline-test", test))]
pub fn authorize(source: Source) -> Result<(), Failure> {
    if source == Source::Device {
        return Err(Failure::new(
            "device_missing",
            "Device disabled in offline test build",
        ));
    }
    let home = std::env::home_dir().ok_or(isds_session::Error::UnsafePath)?;
    if !home.is_absolute()
        || !home.join("isds-offline.fixture").is_file()
        || !home.symlink_metadata().is_ok_and(|m| m.is_dir())
        || (cfg!(unix) && home.canonicalize().ok().as_ref() != Some(&home))
        || !home
            .file_name()
            .is_some_and(|s| s.to_string_lossy().starts_with("isds-test-"))
    {
        return Err(isds_session::Error::UnsafePath.into());
    }
    Ok(())
}

impl Live {
    pub fn start(source: Source) -> Result<Self, Failure> {
        #[cfg(any(feature = "offline-test", test))]
        authorize(source)?;
        let detector = Trigger::new(TRIGGER).map_err(trigger_error)?;
        let (host, mut client) = start_shared(source, initial(source), Role::Operator)?;
        let state = match client.inspect().map_err(Failure::from).and_then(|s| {
            healthy(s.fault)?;
            if s.capabilities.channels != [1, 2] {
                return Err(Failure::unsupported());
            }
            Ok(s)
        }) {
            Ok(s) => s,
            Err(e) => {
                drop(client);
                return match host {
                    Some(h) => shutdown::combine(Err(e), h.shutdown()),
                    None => Err(e),
                };
            }
        };
        Ok(Self {
            host,
            client,
            state,
            detector,
            frame: None,
            hold: None,
            last: 0,
            progress: Instant::now(),
            waiting: false,
        })
    }

    pub fn basis(&self) -> String {
        format!(
            "{}:{}:{}",
            self.state.instance, self.state.epoch, self.state.revision
        )
    }

    pub fn change(&mut self, basis: &str, rate: Option<u32>) -> Result<(), Failure> {
        if self.basis() != basis {
            return Err(Failure::new(
                "stale_control",
                "Session changed; check controls",
            ));
        }
        let result = if let Some(rate_hz) = rate {
            let settings = Settings {
                rate_hz,
                ..self.state.settings()
            };
            if !self.state.capabilities.supports(settings) {
                return Err(Failure::unsupported());
            }
            self.client.configure(&self.state, settings)
        } else {
            self.client.reclaim(&self.state)
        };
        match result {
            Ok(s) => {
                self.state = s;
                self.detector.reset_adjacency();
                Ok(())
            }
            Err(e) => {
                self.state = self.client.inspect()?;
                Err(e.into())
            }
        }
    }

    pub fn resume(&mut self) {
        self.hold = None;
        self.detector.arm_single();
        self.detector.reset_adjacency();
    }

    pub fn refresh(&mut self, config: Config, replay: bool) -> Result<(), Failure> {
        let state = self.client.inspect()?;
        healthy(state.fault)?;
        if state.revision != self.state.revision {
            self.detector.reset_adjacency()
        }
        if state.latest != self.state.latest {
            self.progress = Instant::now()
        }
        self.state = state;
        if replay || self.hold.is_some() || self.state.latest <= self.last {
            return Ok(());
        }
        let capture = self.client.display(None)?;
        let n = capture.frame.metadata().id.number;
        let skipped = n.saturating_sub(self.last + 1);
        self.last = n;
        if capture.revision != self.state.revision {
            return Ok(());
        }
        self.detector.configure(config).map_err(trigger_error)?;
        let next = if self.client.identity().source == Source::Device {
            Snapshot::device(capture.frame, config, [1, 1], &self.detector)?
        } else {
            Snapshot::validate(&capture.frame, self.state.settings())?;
            let delivery = Delivery {
                frame: capture.frame,
                skipped,
            };
            match self.detector.inspect(&delivery).map_err(trigger_error)? {
                Decision::Waiting | Decision::Frozen(_) => None,
                decision => {
                    let event = if let Decision::Triggered(hit) = decision {
                        Some(hit)
                    } else {
                        None
                    };
                    Some(Snapshot::new(
                        delivery.frame,
                        config,
                        event,
                        &self.detector,
                    )?)
                }
            }
        };
        self.waiting = next.is_none();
        if let Some(frame) = next {
            if config.mode == Mode::Single && frame.event.is_some() {
                self.hold = Some("Single")
            }
            self.frame = Some(frame);
        }
        Ok(())
    }

    pub fn stop(self) -> Result<(), Failure> {
        drop(self.client);
        self.host
            .map_or(Ok(()), |h| shutdown::combine(Ok(()), h.shutdown()))
    }
}

#[test]
fn device_intent_and_retry_cannot_start_election() {
    for _ in 0..2 {
        assert!(matches!(Live::start(Source::Device),Err(e) if e.code=="device_missing"));
    }
}
