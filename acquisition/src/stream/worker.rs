use super::{Command, Receiver, Settings, Slot, Source, SourceError, StreamError, SyncSender};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Mutex, mpsc::RecvTimeoutError},
    time::{Duration, Instant},
};

struct Pace {
    next: Instant,
    period: Duration,
}

impl Pace {
    fn new(settings: Settings) -> Result<Self, SourceError> {
        if settings.rate_hz == 0 {
            return Err(SourceError::UnsupportedRate);
        }
        let period = Duration::try_from_secs_f64(
            settings.samples_per_channel as f64 / f64::from(settings.rate_hz),
        )
        .map_err(|_| SourceError::InvalidCount)?;
        let next = Instant::now();
        next.checked_add(period).ok_or(SourceError::InvalidCount)?;
        Ok(Self { next, period })
    }
}

fn apply(
    source: &mut impl Source,
    active: bool,
    command: Command,
) -> Result<Option<Pace>, SourceError> {
    match command {
        Command::Start(_) if active => Err(SourceError::AlreadyRunning),
        Command::Configure(_) | Command::Stop if !active => Err(SourceError::Stopped),
        Command::Start(settings) | Command::Configure(settings) => {
            let pace = Pace::new(settings)?;
            if active {
                source.configure(settings)?;
            } else {
                source.start(settings)?;
            }
            Ok(Some(pace))
        }
        Command::Stop => source.stop().map(|()| None),
    }
}

pub(super) fn run(
    mut source: impl Source,
    requests: Receiver<Command>,
    responses: &SyncSender<Result<(), StreamError>>,
    slot: &Mutex<Slot>,
) {
    let mut pace: Option<Pace> = None;
    let (failure, needs_stop) = loop {
        let command = if let Some(clock) = &mut pace {
            match requests.recv_timeout(clock.next.saturating_duration_since(Instant::now())) {
                Ok(command) => command,
                Err(RecvTimeoutError::Disconnected) => {
                    let _ = source.stop();
                    return;
                }
                Err(RecvTimeoutError::Timeout) => {
                    let result = source
                        .pull()
                        .and_then(|frame| slot.lock().unwrap().publish(frame));
                    if let Err(error) = result {
                        break (error, true);
                    }
                    // Preserve cadence under small jitter; never accumulate a backlog.
                    let Some(next) = clock.next.checked_add(clock.period) else {
                        break (SourceError::CounterExhausted, true);
                    };
                    clock.next = next.max(Instant::now());
                    continue;
                }
            }
        } else {
            let Ok(command) = requests.recv() else { return };
            command
        };
        let stopping = matches!(command, Command::Stop);
        let reply = match apply(&mut source, pace.is_some(), command) {
            Ok(updated) => {
                pace = updated;
                slot.lock().unwrap().transition(pace.is_some());
                Ok(())
            }
            Err(
                error @ (SourceError::Stopped
                | SourceError::AlreadyRunning
                | SourceError::UnsupportedRate
                | SourceError::InvalidCount),
            ) if !stopping || pace.is_none() => Err(StreamError::Source(error)),
            Err(error) => break (error, !stopping && pace.is_some()),
        };
        let _ = responses.send(reply);
    };
    // Retire stale output before cleanup, but notify failure only after release.
    slot.lock().unwrap().transition(false);
    // Keep the first failure outside both unwind boundaries. After a failed
    // stop the only remaining operation on the source is destruction.
    let stopped = if needs_stop {
        catch_unwind(AssertUnwindSafe(|| source.stop()))
    } else {
        Ok(Ok(()))
    };
    let released = catch_unwind(AssertUnwindSafe(|| drop(source)));
    let panics = u64::from(stopped.is_err()) + u64::from(released.is_err());
    let cleanup = match stopped {
        Ok(Err(error)) if error != SourceError::Stopped => Some(error),
        _ => None,
    };
    slot.lock()
        .unwrap()
        .fail(StreamError::Source(failure), cleanup, panics);
}
