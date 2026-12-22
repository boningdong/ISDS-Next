use crate::arguments::{Backend, Request};
use crate::failure::Failure;
use crate::operation::Output;
#[cfg(test)]
use isds_acquisition::Simulator;
use isds_acquisition::{Frame, Settings};
use isds_recording::Destination;
use isds_session::{Fault, Rejection, Role, SharedClient, SharedError, start_shared};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
#[cfg(isds_qualification)]
use {crate::qualification::run, isds_session::qualification::Admission};

pub(crate) mod shutdown;
pub(crate) const PROGRESS_LIMIT: Duration = Duration::from_secs(15);
#[cfg(test)]
mod tests;

pub struct Summary {
    pub path: String,
    pub frames: u64,
    pub reason: &'static str,
    pub settings: Settings,
    pub mixed: bool,
    pub channels: Vec<u8>,
}

struct Interval {
    reason: &'static str,
    first: Settings,
    mixed: bool,
    channels: Vec<u8>,
}

pub fn execute(request: Request, backend: Backend) -> Result<Output, Failure> {
    let stop = crate::interrupt::install()?;
    save(request, backend, |request, initial, destination| {
        let (host, mut client) = start_shared(backend.live()?, initial, Role::Observer)?;
        let result = record(request, &mut client, host.is_some(), stop, destination);
        #[cfg(isds_qualification)]
        if result.is_err() {
            run().fail("collector failed");
        }
        let result = match host {
            Some(owner) => shutdown::combine(result, owner.shutdown()),
            None => result,
        };
        #[cfg(isds_qualification)]
        {
            run().event("released");
            if result.is_ok() {
                run().before_finish()?;
            }
        }
        result
    })
}

fn save(
    mut request: Request,
    backend: Backend,
    capture: impl FnOnce(&Request, Settings, &mut Destination) -> Result<Interval, Failure>,
) -> Result<Output, Failure> {
    let initial = request.initial(backend)?;
    let path = request.output.take().ok_or_else(Failure::usage)?;
    #[cfg(not(isds_qualification))]
    let mut destination = Destination::begin(&path)?;
    #[cfg(isds_qualification)]
    let mut destination = Destination::checked(std::path::Path::new(&path), run())?;
    #[cfg(isds_offline_fixture)]
    if crate::qualification::fixture::case("drop") {
        run().event("before drop");
        return Err(Failure::new("recording_io", "injected early return"));
    }
    let interval = match capture(&request, initial, &mut destination) {
        Ok(interval) => interval,
        Err(primary) => {
            return Err(match destination.abort() {
                Ok(()) => primary,
                Err(e) => primary.with_cleanup(Failure::from(e).stage("abort")),
            });
        }
    };
    let frames = destination.finish()?;
    Ok(Output::Recorded(Summary {
        path,
        frames,
        reason: interval.reason,
        settings: interval.first,
        mixed: interval.mixed,
        channels: interval.channels,
    }))
}

fn record(
    request: &Request,
    client: &mut SharedClient,
    owner: bool,
    stop: &AtomicBool,
    destination: &mut Destination,
) -> Result<Interval, Failure> {
    #[cfg(isds_offline_fixture)]
    if crate::qualification::fixture::case("inspect") {
        return Err(Failure::usage());
    }
    let state = client.inspect()?;
    healthy(state.fault)?;
    if !owner {
        request.check_settings(state.settings())?;
    }
    let before = if owner { 0 } else { state.latest };
    let id = client.identity();
    #[cfg(isds_qualification)]
    {
        crate::qualification::require(
            owner
                && state.latest == 0
                && state.revision == 1
                && state.settings() == request.initial(Backend::Device)?,
        )?;
        run().ready(id)?;
    }
    let interval = collect(
        request,
        before,
        stop,
        |number| {
            #[cfg(isds_offline_fixture)]
            if number == 2 && crate::qualification::fixture::case("reader") {
                return Err(SharedError::Transport(isds_session::Error::Lost));
            }
            client
                .exact(id.capture_id(number))
                .map(|capture| capture.frame)
        },
        |frame| {
            #[cfg(isds_offline_fixture)]
            let replacement = crate::qualification::fixture::altered(frame);
            #[cfg(isds_offline_fixture)]
            let frame = replacement.as_ref().unwrap_or(frame);
            #[cfg(isds_qualification)]
            run().consume(frame, "append")?;
            #[cfg(isds_offline_fixture)]
            crate::qualification::fixture::before_append(frame.metadata().id.number)?;
            destination.append(frame)?;
            #[cfg(isds_qualification)]
            run().appended()?;
            Ok(())
        },
        PROGRESS_LIMIT,
    )?;
    if !owner {
        healthy(client.inspect()?.fault)?;
    }
    Ok(interval)
}

pub(crate) fn healthy(fault: Fault) -> Result<(), Failure> {
    if fault == Fault::Running {
        Ok(())
    } else {
        Err(Failure::new(
            "session_failed",
            format!("acquisition stopped: {fault:?}"),
        ))
    }
}

/// A missing future frame is transient. Eviction and all other rejections
/// invalidate the interval; neither recorder may substitute the latest frame.
pub(crate) fn next_exact<T>(
    number: u64,
    progress: Instant,
    timeout: Duration,
    mut exact: impl FnMut(u64) -> Result<T, SharedError>,
) -> Result<Option<(u64, T)>, Failure> {
    let next = number
        .checked_add(1)
        .ok_or_else(|| Failure::new("recording_limit", "capture number exhausted"))?;
    if progress.elapsed() >= timeout {
        return Err(Failure::new(
            "session_timeout",
            format!("no recording progress waiting for capture {next}"),
        ));
    }
    match exact(next) {
        Ok(frame) => Ok(Some((next, frame))),
        Err(SharedError::Rejected(Rejection::Unavailable)) => {
            std::thread::sleep(Duration::from_millis(4));
            Ok(None)
        }
        Err(error) => Err(error.into()),
    }
}

fn collect(
    request: &Request,
    before: u64,
    stop: &AtomicBool,
    mut exact: impl FnMut(u64) -> Result<Frame, SharedError>,
    mut append: impl FnMut(&Frame) -> Result<(), Failure>,
    timeout: Duration,
) -> Result<Interval, Failure> {
    let mut number = before;
    let mut interval: Option<Interval> = None;
    let mut progress = Instant::now();
    loop {
        if request.frames == Some(number - before) || stop.load(Ordering::Relaxed) {
            return interval
                .ok_or_else(|| Failure::new("interrupted", "stopped before first frame"));
        }
        let Some((next, frame)) = next_exact(number, progress, timeout, &mut exact)? else {
            continue;
        };
        let settings = frame.metadata().requested;
        request.check_settings(settings)?;
        append(&frame)?;
        number = next;
        progress = Instant::now();
        let summary = interval.get_or_insert_with(|| Interval {
            reason: "user",
            first: settings,
            mixed: false,
            channels: frame.channels().iter().map(|ch| ch.id).collect(),
        });
        summary.mixed |= summary.first != settings;
        if request.frames == Some(number - before) {
            summary.reason = "limit";
        }
    }
}
