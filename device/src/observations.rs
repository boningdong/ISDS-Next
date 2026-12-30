//! One synchronous transaction per calling thread. Never flush while claimed.
use std::{cell::RefCell, fmt, time::Instant};

pub const FIXTURE: bool = cfg!(isds_offline_fixture);
const CAPACITY: usize = 1024;

// Cumulative ceilings in wire order. Even a saturated phase leaves the next
// phase its own space for the attempt and the complete terminal exchange.
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Stage {
    Operation = 768,
    Drain = 832,
    Stop2 = 920,
    Stop1 = 1016,
    Release = CAPACITY,
}

pub struct Segment {
    origin: Instant,
    pub rows: Vec<String>,
    pub truncated: bool,
    stage: Stage,
}
thread_local! {
    static CURRENT: RefCell<Option<Segment>> = const {RefCell::new(None)};
}

pub fn begin() {
    CURRENT.set(Some(Segment {
        origin: Instant::now(),
        rows: Vec::with_capacity(CAPACITY),
        truncated: false,
        stage: Stage::Operation,
    }));
}

pub fn take() -> Option<Segment> {
    CURRENT.take()
}

pub(crate) fn enter(stage: Stage) {
    CURRENT.with_borrow_mut(|slot| {
        if let Some(s) = slot {
            s.stage = stage;
        }
    });
}

pub(crate) fn event(message: fmt::Arguments<'_>) {
    CURRENT.with_borrow_mut(|slot| {
        let Some(s) = slot else { return };
        let limit = s.stage as usize;
        if s.rows.len() >= limit {
            s.truncated = true;
            // Keep the phase prefix and slide only its last twelve observations.
            // A final read includes timing, byte count, status and phase outcome.
            s.rows.remove(limit - 12);
        }
        s.rows
            .push(format!("{} {message}", s.origin.elapsed().as_nanos()));
    });
}
