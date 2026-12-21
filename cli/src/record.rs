use crate::arguments::{Backend, Request};
use crate::failure::Failure;
use crate::operation::{Output, convert_numbered, session_id};
use isds_acquisition::{Frame, Settings, Simulator, Source};
use isds_device::{CaptureOwner, CaptureSettings, Error, RawCapture};
use isds_recording::Destination;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(test)]
mod tests;

pub struct Summary {
    pub path: String,
    pub frames: u64,
    pub reason: &'static str,
    pub settings: Settings,
    pub channels: Vec<u8>,
}

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn interrupt(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}

pub fn execute(request: Request, backend: Backend) -> Result<Output, Failure> {
    // SAFETY: this single-command process installs the handler once. Its C signature
    // matches SIGINT and its only action is a lock-free store to a static atomic.
    if unsafe { libc::signal(libc::SIGINT, interrupt as *const () as libc::sighandler_t) }
        == libc::SIG_ERR
    {
        return Err(Failure::new(
            "source_failed",
            "cannot install Ctrl-C handler",
        ));
    }
    record(request, backend, &STOP, || {
        let mut owner = CaptureOwner::acquire()?;
        Ok(move |settings| owner.capture(settings))
    })
}

fn record<C>(
    request: Request,
    backend: Backend,
    stop: &AtomicBool,
    acquire: impl FnOnce() -> Result<C, Error>,
) -> Result<Output, Failure>
where
    C: FnMut(CaptureSettings) -> Result<RawCapture, Error>,
{
    let session = session_id()?;
    match backend {
        Backend::Device => {
            let preset = CaptureSettings::default();
            let settings = request.device_settings(&preset)?;
            save(request, settings, preset.channels.clone(), |run| {
                let mut capture = acquire()?;
                run.collect(stop, |number| {
                    convert_numbered(capture(preset.clone())?, session, number)
                })
            })
        }
        Backend::Simulated => simulated(request, stop, &mut Simulator::new(session)),
        Backend::Replay => Err(Failure::usage()),
    }
}

fn simulated(
    request: Request,
    stop: &AtomicBool,
    source: &mut impl Source,
) -> Result<Output, Failure> {
    let settings = request.simulator_settings();
    let caps = source.capabilities();
    caps.validate(settings)?;
    save(request, settings, caps.channels.to_vec(), |run| {
        source.start(settings)?;
        let result = run.collect(stop, |_| source.pull().map_err(Failure::from));
        match (result, source.stop()) {
            (Err(primary), Err(cleanup)) => Err(primary.with_cleanup(cleanup.into())),
            (_, Err(e)) => Err(e.into()),
            (result, _) => result,
        }
    })
}

struct Run<'a> {
    destination: &'a mut Destination,
    limit: Option<u64>,
}

impl Run<'_> {
    fn collect(
        &mut self,
        stop: &AtomicBool,
        pull: impl FnMut(u64) -> Result<Frame, Failure>,
    ) -> Result<&'static str, Failure> {
        collect(self.limit, stop, pull, |frame| {
            self.destination.append(frame).map_err(Failure::from)
        })
    }
}

fn collect(
    limit: Option<u64>,
    stop: &AtomicBool,
    mut pull: impl FnMut(u64) -> Result<Frame, Failure>,
    mut append: impl FnMut(&Frame) -> Result<(), Failure>,
) -> Result<&'static str, Failure> {
    let mut completed = 0u64;
    loop {
        if Some(completed) == limit {
            return Ok("limit");
        }
        if stop.load(Ordering::Relaxed) {
            return if completed == 0 {
                Err(Failure::new("interrupted", "stopped before first frame"))
            } else {
                Ok("user")
            };
        }
        let number = completed
            .checked_add(1)
            .ok_or_else(|| Failure::new("recording_limit", "frame counter exhausted"))?;
        let frame = pull(number)?;
        append(&frame)?;
        completed = number;
    }
}

fn save(
    request: Request,
    settings: Settings,
    channels: Vec<u8>,
    capture: impl FnOnce(&mut Run<'_>) -> Result<&'static str, Failure>,
) -> Result<Output, Failure> {
    let path = request.output.ok_or_else(Failure::usage)?;
    let mut destination = Destination::begin(&path)?;
    let reason = match capture(&mut Run {
        destination: &mut destination,
        limit: request.frames,
    }) {
        Ok(reason) => reason,
        Err(primary) => {
            return Err(match destination.abort() {
                Ok(()) => primary,
                Err(e) => primary.with_cleanup(e.into()),
            });
        }
    };
    let frames = destination.finish()?;
    Ok(Output::Recorded(Summary {
        path,
        frames,
        reason,
        settings,
        channels,
    }))
}
