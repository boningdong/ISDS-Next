use crate::protocol::SampleTransport;
use crate::protocol::acquisition::Qualified;
use crate::protocol::timing::{Timing, Trace};
use crate::{CaptureOwner, Error, RawCapture, usb};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

pub const MAX_FRAMES: u64 = 100;

#[derive(Debug)]
pub struct BatchFailure {
    /// Zero until the first transaction starts.
    pub attempted: usize,
    /// Frames with full receipt and both stops acknowledged.
    pub completed: usize,
    pub cancelled: bool,
    /// None only for clean cooperative cancellation.
    pub cause: Option<Error>,
}

impl CaptureOwner {
    /// One claim and qualification. Set `stop` once to cancel at a frame boundary.
    pub fn repeat(
        &mut self,
        count: u64,
        stop: &AtomicBool,
    ) -> Result<Vec<RawCapture>, BatchFailure> {
        run(
            count,
            stop,
            || std::io::stderr().lock(),
            |batch| {
                usb::with_port(|port| {
                    let tracing = port.tracing();
                    batch.acquire(port, tracing)
                })
            },
        )
    }
}

pub(crate) struct Batch<'a> {
    stop: &'a AtomicBool,
    limit: usize,
    attempted: usize,
    frames: Vec<RawCapture>,
    traces: Vec<Trace>,
}

pub(crate) fn run<W: Write>(
    count: u64,
    stop: &AtomicBool,
    sink: impl FnOnce() -> W,
    with_port: impl FnOnce(&mut Batch<'_>) -> Result<(), Error>,
) -> Result<Vec<RawCapture>, BatchFailure> {
    let invalid = !(1..=MAX_FRAMES).contains(&count);
    let cancelled = stop.load(Ordering::Relaxed);
    if invalid || cancelled {
        return Err(BatchFailure {
            attempted: 0,
            completed: 0,
            cancelled,
            cause: invalid.then_some(Error::UnsupportedCapture),
        });
    }
    let mut batch = Batch {
        stop,
        limit: count as usize,
        attempted: 0,
        frames: Vec::with_capacity(count as usize),
        traces: Vec::new(),
    };
    let result = with_port(&mut batch);
    // The port has been released and dropped even if cleanup failed.
    if !batch.traces.is_empty() {
        let mut out = sink();
        for (i, trace) in batch.traces.iter().enumerate() {
            let _ = writeln!(out, "batch timing frame={}", i + 1);
            let _ = usb::write_trace(trace, &mut out);
        }
    }
    // A short successful loop also records a cancellation observed in the loop,
    // even if the caller subsequently cleared the flag.
    let cancelled =
        stop.load(Ordering::Relaxed) || (result.is_ok() && batch.frames.len() != batch.limit);
    if result.is_err() || cancelled {
        return Err(BatchFailure {
            attempted: batch.attempted,
            completed: batch.frames.len(),
            cancelled,
            cause: result.err(),
        });
    }
    Ok(batch.frames)
}

impl Batch<'_> {
    pub(crate) fn acquire(
        &mut self,
        port: &mut impl SampleTransport,
        tracing: bool,
    ) -> Result<(), Error> {
        let origin = Instant::now();
        if self.stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let mut qualified = Qualified::open(port, Default::default())?;
        for index in 1..=self.limit {
            if self.stop.load(Ordering::Relaxed) {
                break;
            }
            self.attempted = index;
            qualified.progress(index, "start");
            let trace = if tracing {
                self.traces.push(Trace::new(origin));
                self.traces.last_mut()
            } else {
                None
            };
            let frame = qualified.frame(Timing {
                trace,
                ..Default::default()
            })?;
            self.frames.push(frame);
            qualified.progress(index, "complete");
        }
        Ok(())
    }
}
