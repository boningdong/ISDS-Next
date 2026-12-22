use crate::{arguments::Request, failure::Failure, interrupt, operation::Output};
use isds_device::{BatchFailure, RawCapture};
use isds_session::{DeviceAccess, Source, short_operation};
use std::sync::atomic::AtomicBool;

pub fn execute(
    request: Request,
    capture: impl FnOnce(DeviceAccess<'_>, u64, &AtomicBool) -> Result<Vec<RawCapture>, BatchFailure>,
) -> Result<Output, Failure> {
    let count = request.frames.ok_or_else(Failure::usage)?;
    let stop = interrupt::install()?;
    short_operation(
        Source::Device,
        |access| {
            let access = access.ok_or(isds_device::Error::Ownership)?;
            capture(access, count, stop)
                .map(Output::Batch)
                .map_err(failure)
        },
        |_| {
            Err(Failure::new(
                "session_busy",
                "repeat requires standalone access; end the active session first",
            ))
        },
    )?
}

fn failure(error: BatchFailure) -> Failure {
    let mut failure = match error.cause {
        Some(cause) => Failure::from(cause),
        None => Failure::new("cancelled", "batch cancelled"),
    };
    failure.message = format!(
        "repeat attempted={} completed={} cancelled={}: {}",
        error.attempted, error.completed, error.cancelled, failure.message
    );
    failure
}

#[cfg(test)]
mod tests;
