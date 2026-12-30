use crate::{Boundary, Continuity, Frame, Settings, Source, SourceError};
use std::{
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
};

mod worker;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamError {
    Source(SourceError),
    WorkerPanicked,
}

/// Lifetime totals across starts. Source gaps include frames the reader missed.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamStats {
    pub running: bool,
    pub produced: u64,
    pub taken: u64,
    pub overwritten: u64,
    pub cleared: u64,
    pub pending: bool,
    pub boundary_gaps: u64,
    pub internal_breaks: u64,
    pub unknown_boundaries: u64,
    pub unknown_interiors: u64,
    pub timeouts: u64,
    pub other_errors: u64,
    pub terminal: Option<StreamError>,
    pub cleanup_error: Option<SourceError>,
    /// Unwinds during terminal cleanup, also counted in `other_errors`.
    pub cleanup_panics: u64,
}

#[derive(Debug)]
pub struct Delivery {
    pub frame: Frame,
    /// Successful pulls not delivered since the previous take (or creation).
    pub skipped: u64,
}

#[derive(Default)]
struct Slot {
    stats: StreamStats,
    unread: Option<Frame>,
    skipped: u64,
}

impl Slot {
    fn publish(&mut self, frame: Frame) -> Result<(), SourceError> {
        let meta = frame.metadata();
        let breaks = match &meta.within {
            Continuity::Breaks(indices) => indices.len() as u64,
            _ => 0,
        };
        let stats = &mut self.stats;
        let exhausted = SourceError::CounterExhausted;
        let produced = stats.produced.checked_add(1).ok_or(exhausted)?;
        stats.internal_breaks = stats.internal_breaks.checked_add(breaks).ok_or(exhausted)?;
        stats.produced = produced;
        // All other frame counters are bounded by produced.
        stats.boundary_gaps += u64::from(meta.preceding == Boundary::Discontinuity);
        stats.unknown_boundaries += u64::from(meta.preceding == Boundary::Unknown);
        stats.unknown_interiors += u64::from(meta.within == Continuity::Unknown);
        if self.unread.replace(frame).is_some() {
            stats.overwritten += 1;
            self.skipped += 1;
        }
        stats.pending = true;
        Ok(())
    }

    fn transition(&mut self, running: bool) {
        self.stats.running = running;
        if self.unread.take().is_some() {
            self.stats.pending = false;
            self.stats.cleared += 1;
            self.skipped += 1;
        }
    }

    fn fail(&mut self, error: StreamError, cleanup: Option<SourceError>, cleanup_panics: u64) {
        self.transition(false);
        self.stats.terminal = Some(error);
        self.stats.cleanup_error = cleanup;
        self.stats.cleanup_panics = cleanup_panics;
        self.stats.other_errors += cleanup_panics;
        for cause in [Some(error), cleanup.map(StreamError::Source)]
            .into_iter()
            .flatten()
        {
            if cause == StreamError::Source(SourceError::Timeout) {
                self.stats.timeouts += 1;
            } else {
                self.stats.other_errors += 1;
            }
        }
    }
}

enum Command {
    Start(Settings),
    Configure(Settings),
    Stop,
}

/// Single reader and controller for an initially stopped source.
/// All source operations must be bounded: stop and drop wait for an in-flight call.
pub struct Stream {
    commands: Option<SyncSender<Command>>,
    replies: Receiver<Result<(), StreamError>>,
    slot: Arc<Mutex<Slot>>,
    worker: Option<JoinHandle<()>>,
}

impl Stream {
    pub fn new(source: impl Source + Send + 'static) -> std::io::Result<Self> {
        let (commands, requests) = mpsc::sync_channel(1);
        let (responses, replies) = mpsc::sync_channel(1);
        let slot = Arc::new(Mutex::new(Slot::default()));
        let shared = Arc::clone(&slot);
        let worker = thread::Builder::new().spawn(move || {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                worker::run(source, requests, &responses, &shared)
            }));
            if outcome.is_err() {
                shared
                    .lock()
                    .unwrap()
                    .fail(StreamError::WorkerPanicked, None, 0);
            }
        })?;
        Ok(Self {
            commands: Some(commands),
            replies,
            slot,
            worker: Some(worker),
        })
    }

    pub fn start(&mut self, settings: Settings) -> Result<(), StreamError> {
        self.request(Command::Start(settings))
    }

    pub fn configure(&mut self, settings: Settings) -> Result<(), StreamError> {
        self.request(Command::Configure(settings))
    }

    pub fn stop(&mut self) -> Result<(), StreamError> {
        self.request(Command::Stop)
    }

    fn request(&mut self, command: Command) -> Result<(), StreamError> {
        // Exclusive access permits only one outstanding command and reply.
        let _ = self.commands.as_ref().unwrap().send(command);
        self.replies
            .recv()
            .unwrap_or_else(|_| Err(self.stats().terminal.unwrap_or(StreamError::WorkerPanicked)))
    }

    pub fn stats(&self) -> StreamStats {
        self.slot.lock().unwrap().stats
    }

    /// Never waits for acquisition. A terminal failure remains observable.
    pub fn take(&mut self) -> Result<Option<Delivery>, StreamError> {
        let mut slot = self.slot.lock().unwrap();
        if let Some(error) = slot.stats.terminal {
            return Err(error);
        }
        Ok(slot.unread.take().map(|frame| {
            slot.stats.pending = false;
            slot.stats.taken += 1;
            Delivery {
                frame,
                skipped: std::mem::take(&mut slot.skipped),
            }
        }))
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.commands.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Simulator;

    #[test]
    fn exhausted_ledger_rejects_publication_without_wrapping() {
        let mut source = Simulator::new(1);
        source
            .start(Settings {
                rate_hz: 1_000_000,
                samples_per_channel: 1,
            })
            .unwrap();
        let mut slot = Slot::default();
        slot.stats.produced = u64::MAX;
        let before = slot.stats;
        assert_eq!(
            slot.publish(source.pull().unwrap()),
            Err(SourceError::CounterExhausted)
        );
        assert_eq!(slot.stats, before);
        assert!(slot.unread.is_none());
    }
}
