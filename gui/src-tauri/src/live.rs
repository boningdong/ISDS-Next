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

#[cfg(test)]
mod rates;

pub struct Live {
    pub(crate) history: crate::history::History,
    pub host: Option<LiveHost>,
    pub client: SharedClient,
    pub state: isds_session::Snapshot,
    pub frame: Option<Snapshot>,
    pub hold: Option<&'static str>,
    pub waiting: bool,
    pub requested_trigger: Config,
    pub last: u64,
    /// Missing IDs between display reads, independent of recorder progress.
    pub skipped: u64,
    pub shown_revision: Option<u64>,
    /// Distinct frames accepted for display by this live session, across reloads.
    pub received: u64,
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

#[cfg(feature = "offline-test")]
pub static FACTORY: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(feature = "offline-test")]
pub static DISCOVERY: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl Live {
    pub fn start(source: Source) -> Result<Self, Failure> {
        #[cfg(feature = "offline-test")]
        FACTORY.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        #[cfg(any(feature = "offline-test", test))]
        authorize(source)?;
        #[cfg(feature = "offline-test")]
        DISCOVERY.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (host, client) = start_shared(source, initial(source), Role::Operator)?;
        Self::from_session(host, client)
    }

    fn from_session(host: Option<LiveHost>, mut client: SharedClient) -> Result<Self, Failure> {
        let requested_trigger = Config {
            level_v: 0.5,
            ..TRIGGER
        };
        let detector = Trigger::new(requested_trigger).map_err(trigger_error)?;
        #[cfg(feature = "offline-test")]
        eprintln!("stage: election completed owner={}", host.is_some());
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
        #[cfg(feature = "offline-test")]
        eprintln!("stage: initial inspection completed");
        Ok(Self {
            history: Default::default(),
            host,
            client,
            state,
            detector,
            frame: None,
            hold: None,
            last: 0,
            skipped: 0,
            shown_revision: None,
            received: 0,
            progress: Instant::now(),
            waiting: false,
            requested_trigger,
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
        if !replay {
            self.requested_trigger = config;
        }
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
        let received_at = Instant::now();
        let n = capture.frame.metadata().id.number;
        let skipped = n.saturating_sub(self.last + 1);
        if self.last != 0 {
            self.skipped += skipped;
        }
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
            self.history.accept(&frame, capture.revision, received_at);
            self.shown_revision = Some(capture.revision);
            self.received += 1;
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
