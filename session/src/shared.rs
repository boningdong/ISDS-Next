mod client;
pub(crate) mod protocol;
pub(crate) mod state;
pub(crate) mod worker;

use crate::{Endpoint, Error, Identity, Reservation, Result, Server, SessionWinner, Source, elect};
pub use client::{Capture, SharedClient, SharedError};
use isds_acquisition::{CaptureId, Origin, Settings, Simulator};
use isds_device::DeviceSource;
pub use protocol::{Capabilities, Fault, Rejection, Role, Snapshot};
use std::sync::{Arc, Mutex};
pub use worker::Report;
use worker::{Input, Worker};

impl Identity {
    pub fn capture_id(self, number: u64) -> CaptureId {
        CaptureId {
            origin: match self.source {
                Source::Simulator => Origin::Simulated,
                Source::Device => Origin::Device,
            },
            session: self.instance,
            number,
        }
    }
}

type Guard = Arc<Mutex<Reservation>>;

/// Keep this guard in the winning process, independently of its client connection.
/// Field order also enforces shutdown order on drop and on early returns.
pub struct LiveHost {
    server: Server,
    worker: Worker,
    endpoint: Endpoint,
    _guard: Guard,
}

/// All shutdown stages have run. A joined worker's report remains available
/// even when the transport or discovery cleanup failed.
#[derive(Debug)]
pub struct ShutdownError {
    pub transport: Option<Error>,
    pub worker: Result<Report>,
    pub endpoint: Option<Error>,
}

impl LiveHost {
    pub fn identity(&self) -> Identity {
        self.endpoint.identity()
    }

    pub fn shutdown(mut self) -> std::result::Result<Report, ShutdownError> {
        let transport = self.server.stop().err();
        let worker = self.worker.finish();
        let endpoint = self.endpoint.retire().err();
        match (transport, worker, endpoint) {
            (None, Ok(report), None) => Ok(report),
            (transport, worker, endpoint) => Err(ShutdownError {
                transport,
                worker,
                endpoint,
            }),
        }
    }
}

fn input(id: Identity, guard: Guard) -> Input {
    match id.source {
        Source::Simulator => Input {
            source: Box::new(Simulator::new(id.instance)),
            minimum: 1,
            failures: None,
        },
        Source::Device => {
            let (source, failures) = DeviceSource::new(id.instance, move |settings| {
                guard
                    .lock()
                    .map_err(|_| isds_device::Error::Ownership)?
                    .device()
                    .ok_or(isds_device::Error::Ownership)?
                    .capture(settings)
            });
            Input {
                minimum: source.settings().samples_per_channel,
                source: Box::new(source),
                failures: Some(failures),
            }
        }
    }
}

/// Only the winner applies `initial`. Attachers inspect the running session.
pub fn start_shared(
    source: Source,
    initial: Settings,
    role: Role,
) -> Result<(Option<LiveHost>, SharedClient)> {
    start_with(source, initial, role, input)
}

pub(crate) fn start_with(
    source: Source,
    initial: Settings,
    role: Role,
    make: impl FnOnce(Identity, Guard) -> Input,
) -> Result<(Option<LiveHost>, SharedClient)> {
    start_checked(source, initial, role, None, make)
}

/// Reject an incompatible local source before starting acquisition.
/// Attachers still validate the existing host's snapshot after joining.
pub fn start_shared_for_channels(
    source: Source,
    initial: Settings,
    role: Role,
    channels: &[u8],
) -> Result<(Option<LiveHost>, SharedClient)> {
    start_checked(source, initial, role, Some(channels), input)
}

fn start_checked(
    source: Source,
    initial: Settings,
    role: Role,
    channels: Option<&[u8]>,
    make: impl FnOnce(Identity, Guard) -> Input,
) -> Result<(Option<LiveHost>, SharedClient)> {
    match elect(source, |reservation, endpoint, listener| {
        let guard = Arc::new(Mutex::new(reservation));
        let mut endpoint = endpoint;
        let id = endpoint.identity();
        let input = make(id, guard.clone());
        if channels.is_some_and(|required| required != input.source.capabilities().channels) {
            return Err(Error::UnsupportedSettings);
        }
        let worker = Worker::start(id, input, initial)?;
        let server = Server::start(listener, id, Some(worker.hub.clone()))?;
        let client = SharedClient::join(endpoint.local_client()?, role)?;
        endpoint.publish()?;
        Ok((
            Some(LiveHost {
                server,
                worker,
                endpoint,
                _guard: guard,
            }),
            client,
        ))
    })? {
        SessionWinner::Host(pair) => Ok(pair),
        SessionWinner::Attached(client) => Ok((None, SharedClient::join(client, role)?)),
    }
}

pub fn attach_shared(source: Source, role: Role) -> Result<SharedClient> {
    SharedClient::join(crate::attach(source)?, role)
}

/// Exercise the real session lifecycle in isolated test homes without handing
/// the fixture access to the reservation or the production input factory.
#[cfg(feature = "test-support")]
pub mod fixture {
    use super::*;

    pub fn simulated(
        initial: Settings,
        channels: &[u8],
        make: impl FnOnce(u64) -> Box<dyn isds_acquisition::Source + Send>,
    ) -> Result<(Option<LiveHost>, SharedClient)> {
        start_checked(
            Source::Simulator,
            initial,
            Role::Operator,
            Some(channels),
            |id, _| Input {
                source: make(id.instance),
                minimum: 1,
                failures: None,
            },
        )
    }

    pub fn raw(
        initial: Settings,
        capture: impl FnMut(
            isds_device::CaptureSettings,
        ) -> std::result::Result<isds_device::RawCapture, isds_device::Error>
        + Send
        + 'static,
    ) -> Result<(Option<LiveHost>, SharedClient)> {
        start_with(Source::Device, initial, Role::Operator, |id, _| {
            let (source, failures) = DeviceSource::new(id.instance, capture);
            Input {
                minimum: source.settings().samples_per_channel,
                source: Box::new(source),
                failures: Some(failures),
            }
        })
    }
}
