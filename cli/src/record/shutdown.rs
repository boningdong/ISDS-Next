use crate::failure::Failure;
use isds_device::CaptureFailure;
use isds_session::{Report, ShutdownError};

/// A generic session fault can arrive before the owning worker returns its device cause.
pub(crate) fn combine<T>(
    result: Result<T, Failure>,
    shutdown: Result<Report, ShutdownError>,
) -> Result<T, Failure> {
    let (transport, worker, endpoint) = match shutdown {
        Ok(report) => (None, Ok(report), None),
        Err(e) => (e.transport, e.worker, e.endpoint),
    };
    let mut failures = Vec::new();
    let mut acquisition = None;
    if let Ok(report) = worker {
        acquisition = match report.detail {
            Some(CaptureFailure::Device(error)) => Some(Failure::from(error)),
            Some(CaptureFailure::Invalid(error)) => Some(Failure::new(
                "invalid_frame",
                format!("invalid capture: {error:?}"),
            )),
            None => report.failure.map(Failure::from),
        };
        if let Some(error) = report.cleanup {
            failures.push(Failure::from(error).stage("source stop"));
        }
        if report.panicked {
            failures
                .push(Failure::new("source_failed", "acquisition worker panicked").stage("worker"));
        }
    } else if let Err(error) = worker {
        failures.push(Failure::from(error).stage("worker join"));
    }
    if let Some(error) = transport {
        failures.insert(0, Failure::from(error).stage("transport"));
    }
    if let Some(error) = endpoint {
        failures.push(Failure::from(error).stage("endpoint"));
    }
    let primary = match result {
        Ok(value) => match acquisition {
            Some(error) => error,
            None if failures.is_empty() => return Ok(value),
            None => failures.remove(0),
        },
        Err(error) if error.code == "session_failed" => acquisition.unwrap_or(error),
        Err(error) => {
            if let Some(cause) = acquisition {
                failures.insert(0, cause.stage("acquisition"));
            }
            error
        }
    };
    Err(failures.into_iter().fold(primary, Failure::with_cleanup))
}
