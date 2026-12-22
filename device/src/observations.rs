//! One synchronous transaction per calling thread. Never flush while claimed.
use std::{cell::RefCell, fmt, time::Instant};

pub const FIXTURE: bool = cfg!(isds_offline_fixture);

pub struct Segment {
    origin: Instant,
    pub rows: Vec<String>,
    pub truncated: bool,
    cleanup: bool,
}
thread_local! {
    static CURRENT: RefCell<Option<Segment>> = const {RefCell::new(None)};
}

pub fn begin() {
    CURRENT.set(Some(Segment {
        origin: Instant::now(),
        rows: Vec::with_capacity(1024),
        truncated: false,
        cleanup: false,
    }));
}

pub fn take() -> Option<Segment> {
    CURRENT.take()
}

pub(crate) fn cleanup() {
    CURRENT.with_borrow_mut(|slot| {
        if let Some(s) = slot {
            s.cleanup = true
        }
    });
}

pub(crate) fn event(message: fmt::Arguments<'_>) {
    CURRENT.with_borrow_mut(|slot| {
        let Some(s) = slot else { return };
        let limit = if s.cleanup { 1024 } else { 768 };
        if s.rows.len() >= limit {
            s.truncated = true;
            s.rows.pop();
        }
        s.rows
            .push(format!("{} {message}", s.origin.elapsed().as_nanos()));
    });
}
