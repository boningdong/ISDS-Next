use super::*;
use crate::profile::{
    Invalid,
    transition::{Input, resolve},
};
use crate::{profile, raw_frame};
use isds_acquisition::{Capabilities, CaptureId, InputSettings, Origin};
use std::sync::{Arc, Mutex};

// Settings has no analog fields. Pair exactly one staged request with the
// synchronous start/configure call, including rejection in the stream worker.
#[derive(Clone, Default)]
pub(super) struct Staging(Arc<Mutex<Option<[Request; 2]>>>);

impl Staging {
    pub fn submit<R>(&self, pair: [Request; 2], command: impl FnOnce() -> R) -> R {
        assert!(self.0.lock().unwrap().replace(pair).is_none());
        let reply = command();
        self.0.lock().unwrap().take();
        reply
    }

    pub fn empty(&self) -> bool {
        self.0.lock().unwrap().is_none()
    }
}

#[derive(Default, Debug)]
pub(super) struct Audit {
    pub phases: Vec<&'static str>,
    pub released: usize,
    pub dropped: usize,
}

struct Port<'a> {
    script: Script,
    audit: std::cell::RefCell<&'a mut Audit>,
}

impl Drop for Port<'_> {
    fn drop(&mut self) {
        self.audit.get_mut().dropped += 1;
    }
}

impl protocol::Transport for Port<'_> {
    fn write(&mut self, bytes: &[u8], timeout: Duration) -> Result<usize, Error> {
        self.script.write(bytes, timeout)
    }
    fn read(&mut self, bytes: &mut [u8], timeout: Duration) -> Result<usize, Error> {
        self.script.read(bytes, timeout)
    }
}

impl protocol::SampleTransport for Port<'_> {
    fn samples(&mut self, bytes: &mut [u8], timeout: Duration) -> Result<usize, Error> {
        self.script.samples(bytes, timeout)
    }
    fn phase(&self, name: &'static str) {
        self.audit.borrow_mut().phases.push(name);
    }
}

type NextScript = dyn FnMut(u64, u64) -> (Script, Result<(), Error>) + Send;

pub(super) struct Scripted {
    pub staging: Staging,
    pub descriptor: Vec<u8>,
    pub generation: u64,
    pub plan: Option<[Input; 2]>,
    pub rejection: Option<Invalid>,
    pub failure: Option<Error>,
    pub audit: Audit,
    session: u64,
    number: u64,
    next: Box<NextScript>,
}

impl Scripted {
    pub fn new(
        session: u64,
        next: impl FnMut(u64, u64) -> (Script, Result<(), Error>) + Send + 'static,
    ) -> Self {
        Self {
            staging: Staging::default(),
            descriptor: fixture(),
            generation: 0,
            plan: None,
            rejection: None,
            failure: None,
            audit: Audit::default(),
            session,
            number: 0,
            next: Box::new(next),
        }
    }

    fn accept(&mut self, settings: Settings) -> Result<(), SourceError> {
        self.capabilities().validate(settings)?;
        if settings != preset() {
            return Err(SourceError::InvalidCount);
        }
        let pair = self
            .staging
            .0
            .lock()
            .unwrap()
            .take()
            .expect("unstaged request");
        // The worker only recognizes rate/count as recoverable setting errors.
        // Keep the precise analog rejection here, outside the public error type.
        self.rejection = None;
        let plan = resolve(&self.descriptor, pair).map_err(|reason| {
            self.rejection = Some(reason);
            SourceError::InvalidCount
        })?;
        self.generation += 1;
        self.plan = Some(plan);
        Ok(())
    }

    pub fn change(&mut self, pair: [Request; 2]) -> Result<(), SourceError> {
        self.staging.clone().submit(pair, || {
            if self.plan.is_some() {
                self.configure(preset())
            } else {
                self.start(preset())
            }
        })
    }
}

impl Source for Scripted {
    fn capabilities(&self) -> Capabilities<'_> {
        Capabilities {
            channels: &[1, 2],
            rates_hz: &[1_000_000],
            max_samples_per_channel: 16_384,
        }
    }
    fn start(&mut self, settings: Settings) -> Result<(), SourceError> {
        if self.failure.is_some() {
            return Err(SourceError::Stopped);
        }
        if self.plan.is_some() {
            return Err(SourceError::AlreadyRunning);
        }
        self.accept(settings)
    }
    fn configure(&mut self, settings: Settings) -> Result<(), SourceError> {
        self.plan.ok_or(SourceError::Stopped)?;
        self.accept(settings)
    }
    fn stop(&mut self) -> Result<(), SourceError> {
        self.plan.take().ok_or(SourceError::Stopped)?;
        Ok(())
    }
    fn pull(&mut self) -> Result<Frame, SourceError> {
        let plan = self.plan.ok_or(SourceError::Stopped)?;
        self.number += 1;
        let (script, release) = (self.next)(self.generation, self.number);
        self.audit = Audit::default();
        let result = usb::claimed(
            Port {
                script,
                audit: std::cell::RefCell::new(&mut self.audit),
            },
            |port| protocol::acquisition::scripted_receipt(port, &self.descriptor, plan),
            |port| {
                assert!(port.script.0.is_empty(), "missing scripted exchanges");
                port.audit.borrow_mut().released += 1;
                release
            },
        );
        assert_eq!((self.audit.released, self.audit.dropped), (1, 1));
        let (elapsed, codes) = result.map_err(|error| {
            self.plan = None;
            self.failure = Some(error);
            SourceError::CaptureFailed
        })?;
        let id = CaptureId {
            origin: Origin::Simulated,
            session: self.session,
            number: self.number,
        };
        Ok(
            raw_frame::assemble(profile::raw_settings(), elapsed, codes, id, |offset| {
                let input = plan[offset];
                InputSettings {
                    gain: format!("{}/{}", input.coarse_word, input.fine_word),
                    coupling: "DC".into(),
                }
            })
            .expect("complete scripted receipt"),
        )
    }
}
