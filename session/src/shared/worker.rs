use super::state::{Body, Hub, MAX_BYTES, State, lock};
use super::{Capabilities, Fault};
use crate::{Error, Identity, Result};
use isds_acquisition::{Frame, Settings, Source, SourceError};
use isds_device::CaptureFailure;
use std::sync::mpsc::Receiver;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub(crate) struct Input {
    pub source: Box<dyn Source + Send>,
    pub minimum: usize,
    pub failures: Option<Receiver<CaptureFailure>>,
}

/// A device failure may include a secondary shutdown error. Retain it for the owner.
#[derive(Debug, Default)]
pub struct Report {
    pub failure: Option<SourceError>,
    pub detail: Option<CaptureFailure>,
    pub cleanup: Option<SourceError>,
    pub panicked: bool,
}

pub(super) struct Worker {
    pub hub: Hub,
    thread: Option<JoinHandle<Report>>,
}

impl Worker {
    pub fn start(id: Identity, mut input: Input, initial: Settings) -> Result<Self> {
        let profile = input.source.capabilities();
        let capabilities = Capabilities {
            channels: profile.channels.to_vec(),
            rates_hz: profile.rates_hz.to_vec(),
            min_samples: input.minimum,
            max_samples: profile.max_samples_per_channel,
        };
        if !capabilities.supports(initial) {
            return Err(Error::UnsupportedSettings);
        }
        input.source.start(initial).map_err(|_| Error::Io)?;
        let hub = State::new(id.instance, capabilities.clone(), initial);
        let state = hub.clone();
        let thread = thread::Builder::new()
            .name("isds-pulls".into())
            .spawn(move || supervise(id, input, capabilities, state))?;
        Ok(Self {
            hub,
            thread: Some(thread),
        })
    }

    pub fn finish(&mut self) -> Result<Report> {
        #[cfg(isds_qualification)]
        crate::qualification::owner().closing();
        lock(&self.hub).stop();
        let handle = self.thread.take().ok_or(Error::Io)?;
        handle.thread().unpark();
        handle.join().map_err(|_| Error::Io)
    }
}

fn supervise(id: Identity, mut input: Input, capabilities: Capabilities, state: Hub) -> Report {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let mut report = Report::default();
    let result = catch_unwind(AssertUnwindSafe(|| {
        #[cfg(isds_qualification)]
        let _panic = crate::qualification::OnPanic("worker panic");
        run(id, input.source.as_mut(), &capabilities, &state)
    }));
    #[cfg(isds_qualification)]
    if !matches!(result, Ok(Ok(()))) {
        crate::qualification::owner().fail("worker failed");
    }
    match result {
        Ok(Ok(())) => (),
        Ok(Err(error)) => {
            report.failure = Some(error);
            report.detail = input.failures.and_then(|rx| rx.try_recv().ok());
            let fault = classify(error, report.detail.as_ref());
            lock(&state).fail(fault);
        }
        Err(_) => {
            report.panicked = true;
            lock(&state).fail(Fault::Worker);
        }
    }
    match catch_unwind(AssertUnwindSafe(|| input.source.stop())) {
        Ok(Err(SourceError::Stopped)) if report.failure.is_some() => (),
        Ok(Err(error)) => report.cleanup = Some(error),
        Ok(Ok(())) => (),
        Err(_) => report.panicked = true,
    }
    report
}

impl Drop for Worker {
    fn drop(&mut self) {
        if self.thread.is_some() {
            let _ = self.finish();
        }
    }
}

fn classify(error: SourceError, detail: Option<&CaptureFailure>) -> Fault {
    if let Some(CaptureFailure::Device(error)) = detail {
        let mut cause = error;
        loop {
            use isds_device::Error as Device;
            match cause {
                Device::Cleanup(primary, _) | Device::Phase(_, primary) => cause = primary,
                Device::ShortTransfer => return Fault::ShortTransfer,
                Device::Timeout => return Fault::Timeout,
                Device::Disconnected => return Fault::Disconnected,
                _ => break,
            }
        }
    }
    match error {
        SourceError::Timeout => Fault::Timeout,
        SourceError::Disconnected => Fault::Disconnected,
        SourceError::ShortTransfer { .. } => Fault::ShortTransfer,
        SourceError::InvalidFrame(_) => Fault::InvalidFrame,
        _ => Fault::Capture,
    }
}

fn encode(frame: &Frame) -> Option<Body> {
    let mut writer = isds_recording::Writer::begin(Vec::new()).ok()?;
    writer.append(frame).ok()?;
    let (bytes, _) = writer.finish().ok()?;
    (bytes.len() <= MAX_BYTES).then(|| bytes.into())
}

fn run(
    id: Identity,
    source: &mut dyn Source,
    capabilities: &Capabilities,
    hub: &Hub,
) -> std::result::Result<(), SourceError> {
    let mut number = 0u64;
    let mut configured = 1;
    loop {
        let Some((revision, settings)) = lock(hub).begin_pull() else {
            return Ok(());
        };
        let start = Instant::now();
        if revision != configured {
            source.configure(settings)?;
            configured = revision;
        }
        number = number.checked_add(1).ok_or(SourceError::CounterExhausted)?;
        #[cfg(isds_qualification)]
        if !crate::qualification::owner().charge(id, number, &mut |commit| {
            let mut state = lock(hub);
            state.begin_pull() == Some((revision, settings)) && revision == 1 && commit()
        }) {
            return Err(SourceError::CaptureFailed);
        }
        #[cfg(isds_offline_fixture)]
        if crate::qualification::fault("worker-panic") {
            panic!("injected worker panic")
        }
        let frame = source.pull()?;
        if frame.metadata().id != id.capture_id(number)
            || frame.metadata().requested != settings
            || frame
                .channels()
                .iter()
                .map(|c| c.id)
                .ne(capabilities.channels.iter().copied())
        {
            return Err(SourceError::CaptureFailed);
        }
        #[cfg(isds_qualification)]
        if !crate::qualification::owner().verified(&frame) {
            return Err(SourceError::CaptureFailed);
        }
        let body = encode(&frame).ok_or(SourceError::CaptureFailed)?;
        lock(hub).publish(number, revision, body, frame.scales());
        #[cfg(isds_qualification)]
        if number == 2 {
            return Ok(());
        }
        let span =
            Duration::from_secs_f64(settings.samples_per_channel as f64 / settings.rate_hz as f64);
        let period = span.max(Duration::from_millis(16));
        while start.elapsed() < period {
            if lock(hub).is_stopping() {
                return Ok(());
            }
            thread::park_timeout(period.saturating_sub(start.elapsed()));
        }
    }
}
