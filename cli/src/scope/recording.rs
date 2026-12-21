//! The worker appends before Stream can replace an unread delivery.
use super::{Failure, Settings, Source, combine};
use isds_acquisition::{Capabilities, Frame, SourceError};
use isds_recording::{Destination, FileError};
use std::{
    sync::{
        Arc, LockResult, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[cfg(test)]
mod tests;

#[derive(Default)]
struct Interval {
    #[cfg(test)]
    write_delay: Duration,
    file: Option<Destination>,
    frames: u64,
    failure: Option<Failure>,
}

impl Interval {
    fn abort(mut self) -> Result<(), Failure> {
        let result = self.failure.take().map_or(Ok(()), Err);
        let cleanup = self
            .file
            .map_or(Ok(()), |file| file.abort().map_err(Into::into));
        combine(result, cleanup)
    }
}

#[derive(Default)]
struct Shared {
    transition: Mutex<()>,
    interval: Mutex<Interval>,
    failed: AtomicBool,
}

#[derive(Clone, Default)]
pub struct Recorder(Arc<Shared>);

struct RecordingSource<S> {
    source: S,
    recorder: Recorder,
}

impl<S: Source> Source for RecordingSource<S> {
    fn capabilities(&self) -> Capabilities<'_> {
        self.source.capabilities()
    }
    fn start(&mut self, settings: Settings) -> Result<(), SourceError> {
        self.source.start(settings)
    }
    fn configure(&mut self, settings: Settings) -> Result<(), SourceError> {
        if self.recorder.boundary().unwrap().file.is_some() {
            return Err(SourceError::UnsupportedRate);
        }
        self.source.configure(settings)
    }
    fn stop(&mut self) -> Result<(), SourceError> {
        self.source.stop()
    }
    fn pull(&mut self) -> Result<Frame, SourceError> {
        // Serialize arm/detach with a whole pull, including its failure.
        // No stream command or display lock may be awaited under this guard.
        let mut interval = self.recorder.boundary().unwrap();
        let result = self.source.pull();
        #[cfg(test)]
        if !interval.write_delay.is_zero() {
            std::thread::sleep(interval.write_delay);
        }
        if interval.failure.is_none()
            && let Some(file) = &mut interval.file
        {
            let write = match &result {
                Err(_) => Err(incomplete("source failed")),
                Ok(frame) => file.append(frame).map_err(Failure::from),
            };
            match write {
                Ok(()) => interval.frames += 1,
                Err(e) => {
                    interval.failure = Some(e);
                    self.recorder.0.failed.store(true, Ordering::Release);
                }
            }
        }
        result
    }
}

fn incomplete(reason: &str) -> Failure {
    Failure::new(
        "recording_incomplete",
        format!("Recording not saved: {reason}"),
    )
}

impl Recorder {
    fn boundary(&self) -> LockResult<MutexGuard<'_, Interval>> {
        // Hold the entrance only while acquiring the interval. A waiting Stop
        // can then block the next pull even when a fast worker never sleeps.
        let _entrance = self.0.transition.lock().unwrap();
        self.0.interval.lock()
    }

    pub fn wrap<S: Source + Send>(&self, source: S) -> impl Source + Send + use<S> {
        RecordingSource {
            source,
            recorder: self.clone(),
        }
    }

    fn arm(&self, file: Destination) -> Result<Instant, Failure> {
        let Ok(mut slot) = self.boundary() else {
            let failure = incomplete("worker failed");
            return Err(match file.abort() {
                Ok(()) => failure,
                Err(e) => failure.with_cleanup(e.into()),
            });
        };
        slot.file = Some(file);
        Ok(Instant::now())
    }

    fn detach(&self) -> Interval {
        let result = self.boundary();
        self.0.failed.store(false, Ordering::Release);
        match result {
            Ok(mut slot) => std::mem::take(&mut *slot),
            Err(poison) => {
                let mut interval = std::mem::take(&mut *poison.into_inner());
                interval.failure = Some(incomplete("worker failed"));
                interval
            }
        }
    }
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
}

#[derive(Default)]
pub struct Library {
    pub active: Option<(Capture, Instant)>,
    pub saved: Vec<Saved>,
    pub offset: usize,
    pub selected: usize,
    pub requested: bool,
    pub failure: Option<Failure>,
    sequence: u64,
}

impl Library {
    pub fn recording(&self) -> bool {
        self.active.is_some()
    }

    pub fn check(&mut self, recorder: &Recorder) {
        if self.recording() && recorder.0.failed.load(Ordering::Acquire) {
            self.active = None;
            self.failure = recorder.detach().abort().err();
        }
    }

    pub fn toggle(
        &mut self,
        recorder: &Recorder,
        session: u64,
        active: Settings,
        requested: Settings,
        stop: &AtomicBool,
    ) {
        self.offset = 0;
        self.selected = 0;
        self.failure = if self.recording() {
            self.close(recorder, true, stop)
        } else if active != requested {
            Err(incomplete("resume to apply the pending rate first"))
        } else {
            self.begin(recorder, session, active.rate_hz)
        }
        .err();
    }

    fn begin(&mut self, recorder: &Recorder, session: u64, rate_hz: u32) -> Result<(), Failure> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or_else(|| incomplete("session limit"))?;
        let number = self.sequence;
        let path = format!("./capture-{session:016x}-{number:02}.isds");
        let file = Destination::begin(&path).map_err(|e| {
            let mut failure = Failure::from(e);
            failure.message = format!("{path}: {}", failure.message);
            failure
        })?;
        let start = recorder.arm(file)?;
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

    pub fn close(
        &mut self,
        recorder: &Recorder,
        healthy: bool,
        stop: &AtomicBool,
    ) -> Result<(), Failure> {
        let Some((capture, start)) = self.active.take() else {
            return self.failure.take().map_or(Ok(()), Err);
        };
        let mut interval = recorder.detach();
        let elapsed = start.elapsed();
        if interval.failure.is_some() {
            return interval.abort();
        }
        if !healthy || stop.load(Ordering::Relaxed) || interval.frames == 0 {
            let reason = if !healthy || stop.load(Ordering::Relaxed) {
                "interrupted"
            } else {
                "no frames yet"
            };
            return combine(Err(incomplete(reason)), interval.abort());
        }
        let file = interval
            .file
            .take()
            .ok_or_else(|| incomplete("writer unavailable"))?;
        let saved = Saved {
            capture,
            elapsed,
            frames: interval.frames,
        };
        self.publish(saved, file.finish())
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
