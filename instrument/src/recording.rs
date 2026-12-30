//! The observer saves every exact capture before replacing its display slot.
use crate::failure::Failure;
use crate::progress::{PROGRESS_LIMIT, healthy, next_exact};
use isds_recording::{Destination, FileError};
use isds_session::{Identity, Role, attach_shared};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[cfg(any(test, feature = "test-support"))]
mod tests;

fn incomplete(reason: &str) -> Failure {
    Failure::new(
        "recording_incomplete",
        format!("Recording not saved: {reason}"),
    )
}

pub struct Capture {
    pub number: u64,
    pub path: String,
    pub rate_hz: u32,
}

pub struct Saved {
    pub capture: Capture,
    pub elapsed: Duration,
    pub frames: u64,
    pub mixed_rate: bool,
}

#[derive(Default)]
pub struct Library {
    pub active: Option<(Capture, Instant)>,
    pub saved: Vec<Saved>,
    pub offset: usize,
    pub selected: usize,
    pub requested: bool,
    pub stopping: bool,
    pub failure: Option<Failure>,
    pub directory: Option<std::path::PathBuf>,
    sequence: u64,
    worker: Option<Worker>,
}

#[derive(Clone, Copy)]
enum End {
    Stop,
    Quit,
    Abort,
}

#[derive(Default)]
struct Output {
    latest: Mutex<Option<isds_session::Capture>>,
    cancel: AtomicBool,
    #[cfg(any(test, feature = "test-support"))]
    observing: AtomicBool,
}

struct Worker {
    output: Arc<Output>,
    end: mpsc::Sender<End>,
    handle: Option<JoinHandle<Result<Completion, Failure>>>,
}

struct Interval {
    file: Destination,
    frames: u64,
    rate: Option<u32>,
    mixed: bool,
}

enum Completion {
    Drained(Interval),
    Finished(Saved, Result<u64, FileError>),
}

impl Interval {
    fn abort(self, failure: Failure) -> Failure {
        match self.file.abort() {
            Ok(()) => failure,
            Err(e) => failure.with_cleanup(e.into()),
        }
    }

    fn drain(
        &mut self,
        id: Identity,
        commands: mpsc::Receiver<End>,
        output: &Output,
        interrupt: &AtomicBool,
    ) -> Result<End, Failure> {
        let mut client = attach_shared(id.source, Role::Observer)?;
        if client.identity() != id {
            return Err(incomplete("session changed"));
        }
        let state = client.inspect()?;
        healthy(state.fault)?;
        let mut number = state.latest;
        let mut progress = Instant::now();
        let mut boundary = None;
        #[cfg(feature = "record-metrics")]
        let mut costs = (Duration::ZERO, Duration::ZERO);
        #[cfg(any(test, feature = "test-support"))]
        {
            eprintln!("record after {number}");
            output.observing.store(true, Ordering::Release);
        }
        loop {
            if output.cancel.load(Ordering::Acquire) || interrupt.load(Ordering::Relaxed) {
                return Err(incomplete("interrupted"));
            }
            if boundary.is_none()
                && let Ok(command) = commands.try_recv()
            {
                if matches!(command, End::Abort) {
                    return Err(incomplete("interrupted"));
                }
                let state = client.inspect()?;
                healthy(state.fault)?;
                boundary = Some((state.latest, command));
            }
            if let Some((last, end)) = boundary
                && number == last
            {
                if self.frames == 0 {
                    return Err(incomplete("no frames yet"));
                }
                healthy(client.inspect()?.fault)?;
                #[cfg(any(test, feature = "test-support"))]
                eprintln!("record through {number}, {} frames", self.frames);
                return Ok(end);
            }
            #[cfg(feature = "record-metrics")]
            let read = Instant::now();
            let result = next_exact(number, progress, PROGRESS_LIMIT, |n| {
                client.display(Some(id.capture_id(n)))
            });
            #[cfg(feature = "record-metrics")]
            if let Err(error) = &result {
                // Sample only after failure. The producer may advance before inspection.
                let stop = boundary.as_ref().map(|(last, _)| *last);
                eprintln!(
                    "recorder failure={error:?} requested={} writer={number} saved={} stop={stop:?}",
                    number.saturating_add(1),
                    self.frames
                );
                match client.inspect() {
                    Ok(state) => eprintln!(
                        "after failure oldest={} latest={} lag={}",
                        state.oldest,
                        state.latest,
                        state.latest.saturating_sub(number)
                    ),
                    Err(e) => eprintln!("after failure history unavailable: {e:?}"),
                }
            }
            let Some((next, capture)) = result? else {
                continue;
            };
            #[cfg(any(test, feature = "test-support"))]
            tests::before_append(self.frames)?;
            #[cfg(feature = "record-metrics")]
            let write = Instant::now();
            self.file.append(&capture.frame)?;
            self.frames += 1;
            #[cfg(feature = "record-metrics")]
            {
                costs.0 += write - read;
                costs.1 += write.elapsed();
                if self.frames.is_multiple_of(100) {
                    let latest = client.inspect()?.latest;
                    eprintln!(
                        "recorder saved={} producer={latest} writer={next} lag={} mean_fetch_us={} mean_append_us={}",
                        self.frames,
                        latest - next,
                        costs.0.as_micros() / 100,
                        costs.1.as_micros() / 100
                    );
                    costs = Default::default();
                }
            }
            let rate = capture.frame.metadata().requested.rate_hz;
            self.mixed |= *self.rate.get_or_insert(rate) != rate;
            number = next;
            progress = Instant::now();
            // Never hold the slot across IPC, a disk write or finalization.
            *output.latest.lock().unwrap() = Some(capture);
        }
    }
}

impl Worker {
    fn start(
        id: Identity,
        number: u64,
        path: String,
        start: Instant,
        interrupt: &'static AtomicBool,
    ) -> Result<Self, Failure> {
        let output = Arc::new(Output::default());
        let sink = output.clone();
        let (end, commands) = mpsc::channel();
        let handle = thread::Builder::new()
            .name("scope-record".into())
            .spawn(move || {
                let file = Destination::begin(&path)?;
                let mut interval = Interval {
                    file,
                    frames: 0,
                    rate: None,
                    mixed: false,
                };
                match interval.drain(id, commands, &sink, interrupt) {
                    Err(error) => Err(interval.abort(error)),
                    Ok(_)
                        if interrupt.load(Ordering::Relaxed)
                            || sink.cancel.load(Ordering::Acquire) =>
                    {
                        Err(interval.abort(incomplete("interrupted")))
                    }
                    Ok(End::Quit) => Ok(Completion::Drained(interval)),
                    Ok(End::Stop) => {
                        let capture = Capture {
                            number,
                            path,
                            rate_hz: interval.rate.expect("nonempty interval"),
                        };
                        let saved = Saved {
                            capture,
                            elapsed: start.elapsed(),
                            frames: interval.frames,
                            mixed_rate: interval.mixed,
                        };
                        Ok(Completion::Finished(saved, interval.file.finish()))
                    }
                    Ok(End::Abort) => Err(interval.abort(incomplete("interrupted"))),
                }
            })
            .map_err(|e| incomplete(&e.to_string()))?;
        Ok(Self {
            output,
            end,
            handle: Some(handle),
        })
    }

    fn join(mut self) -> Result<Completion, Failure> {
        self.handle
            .take()
            .unwrap()
            .join()
            .map_err(|_| incomplete("writer panicked"))?
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            self.output.cancel.store(true, Ordering::Release);
            let _ = handle.join();
        }
    }
}

impl Library {
    #[cfg(any(test, feature = "test-support"))]
    pub fn observing(&self) -> bool {
        self.worker
            .as_ref()
            .unwrap()
            .output
            .observing
            .load(Ordering::Acquire)
    }

    pub fn completion_message(&self) -> &'static str {
        if self
            .saved
            .last()
            .is_some_and(|s| s.capture.number == self.sequence)
        {
            if self.failure.is_some() {
                "Recording saved; cleanup failed"
            } else {
                "Recording saved"
            }
        } else {
            "Recording failed"
        }
    }

    pub fn recording(&self) -> bool {
        self.active.is_some()
    }

    pub fn take_capture(&self) -> Option<isds_session::Capture> {
        self.worker.as_ref()?.output.latest.lock().unwrap().take()
    }

    pub fn finished(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|w| w.handle.as_ref().unwrap().is_finished())
    }

    pub fn check(&mut self) -> bool {
        if self.finished() {
            self.failure = self.complete().err();
            return true;
        }
        false
    }

    pub fn toggle(
        &mut self,
        id: Identity,
        rate_hz: u32,
        pending: bool,
        interrupt: &'static AtomicBool,
    ) {
        if self.stopping {
            return;
        }
        self.offset = 0;
        self.selected = 0;
        if let Some(worker) = &self.worker {
            self.stopping = true;
            let _ = worker.end.send(End::Stop);
        } else if pending {
            self.failure = Some(incomplete("resume to apply the pending rate first"));
        } else {
            self.failure = self.begin(id, rate_hz, interrupt).err();
        }
    }

    fn begin(
        &mut self,
        id: Identity,
        rate_hz: u32,
        interrupt: &'static AtomicBool,
    ) -> Result<(), Failure> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or_else(|| incomplete("session limit"))?;
        let number = self.sequence;
        let path = self
            .directory
            .as_deref()
            .unwrap_or(std::path::Path::new("."))
            .join(format!("capture-{:016x}-{number:02}.isds", id.instance))
            .into_os_string()
            .into_string()
            .map_err(|_| incomplete("invalid destination"))?;
        let start = Instant::now();
        self.worker = Some(Worker::start(id, number, path.clone(), start, interrupt)?);
        self.active = Some((
            Capture {
                number,
                path,
                rate_hz,
            },
            start,
        ));
        Ok(())
    }

    fn complete(&mut self) -> Result<Option<Interval>, Failure> {
        self.active = None;
        self.stopping = false;
        match self.worker.take().unwrap().join()? {
            Completion::Drained(interval) => Ok(Some(interval)),
            Completion::Finished(saved, result) => self.publish(saved, result).map(|_| None),
        }
    }

    pub fn close(&mut self, healthy: bool) -> Result<Option<Pending>, Failure> {
        let Some(worker) = &self.worker else {
            return self.failure.take().map_or(Ok(None), Err);
        };
        if !healthy {
            worker.output.cancel.store(true, Ordering::Release);
        }
        let _ = worker
            .end
            .send(if healthy { End::Quit } else { End::Abort });
        self.complete().map(|result| result.map(Pending))
    }

    fn publish(&mut self, saved: Saved, result: Result<u64, FileError>) -> Result<(), Failure> {
        if matches!(
            result,
            Ok(_)
                | Err(FileError::Cleanup {
                    committed: Some(_),
                    ..
                })
        ) {
            self.saved.push(saved);
        }
        result.map(drop).map_err(Into::into)
    }
}

/// Only normal quit defers publication until after the owner's shutdown report.
pub struct Pending(Interval);
impl Pending {
    pub fn finish(self, healthy: bool) -> Result<(), Failure> {
        if !healthy {
            return Err(self.0.abort(incomplete("interrupted")));
        }
        self.0.file.finish().map(drop).map_err(Into::into)
    }
}
