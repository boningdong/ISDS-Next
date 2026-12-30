//! Host observations only. No payloads or transport error strings enter the trace.
use crate::Error;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Default, Debug)]
pub(crate) enum Phase {
    #[default]
    Setup,
    Request,
    Samples,
    Drain,
    Stop2,
    Stop1,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Route {
    Write,
    Read,
    Samples,
}

#[derive(Debug)]
pub(crate) enum Event {
    Start,
    Complete(usize),
    TransportError(&'static str),
    RejectedBefore,
    RejectedAfter,
}

impl Event {
    pub(super) fn outcome(result: &Result<usize, Error>) -> Self {
        match result {
            Ok(n) => Self::Complete(*n),
            Err(error) => Self::TransportError(match error {
                Error::Timeout => "timeout",
                Error::Disconnected => "disconnected",
                Error::Interrupted => "interrupted",
                Error::Busy => "busy",
                _ => "usb",
            }),
        }
    }
}

pub(crate) struct Observation {
    pub offset: Duration,
    pub left: Duration,
    pub pending: usize,
    pub phase: Phase,
    pub route: Route,
    pub event: Event,
}

pub(crate) struct Trace {
    origin: Instant,
    pub records: Vec<Observation>,
    pub truncated: bool,
}

impl Trace {
    const CAPACITY: usize = 256;

    pub fn new(origin: Instant) -> Self {
        Self {
            origin,
            records: Vec::with_capacity(Self::CAPACITY),
            truncated: false,
        }
    }

    fn push(&mut self, record: Observation) {
        // Reserve independent space for drain and both stops, even under a heartbeat flood.
        let limit = match record.phase {
            Phase::Setup => return,
            Phase::Request | Phase::Samples => 160,
            Phase::Drain => 192,
            Phase::Stop2 => 224,
            Phase::Stop1 => Self::CAPACITY,
        };
        if self.records.len() < limit {
            self.records.push(record);
        } else {
            self.truncated = true;
            // Keep the terminal observation even for a truncated phase.
            self.records[limit - 1] = record;
        }
    }
}

#[derive(Default)]
pub(crate) struct Timing<'a> {
    pub phase: Phase,
    pub trace: Option<&'a mut Trace>,
    #[cfg(test)]
    pub clock: Option<&'a std::cell::Cell<Instant>>,
}

impl Timing<'_> {
    pub(super) fn now(&self) -> Instant {
        #[cfg(test)]
        if let Some(clock) = self.clock {
            return clock.get();
        }
        Instant::now()
    }

    pub(super) fn active(&self) -> bool {
        cfg!(isds_qualification) || (self.trace.is_some() && !matches!(self.phase, Phase::Setup))
    }

    pub(super) fn record(
        &mut self,
        now: Instant,
        left: Duration,
        pending: usize,
        route: Route,
        event: Event,
    ) {
        #[cfg(isds_qualification)]
        crate::observations::event(format_args!(
            "transfer {:?} {route:?} {pending} {} {event:?}",
            self.phase,
            left.as_nanos()
        ));
        if let Some(trace) = &mut self.trace {
            trace.push(Observation {
                offset: now.saturating_duration_since(trace.origin),
                left,
                pending,
                phase: self.phase,
                route,
                event,
            });
        }
    }
}
