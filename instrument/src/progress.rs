use crate::failure::Failure;
use isds_session::{Fault, Rejection, SharedError};
use std::time::{Duration, Instant};
pub const PROGRESS_LIMIT: Duration = Duration::from_secs(15);
pub fn healthy(fault: Fault) -> Result<(), Failure> {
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
pub fn next_exact<T>(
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
