//! In-process desktop ownership. See `docs/local-sessions.md` for the v1 contract.
#![cfg(unix)]

mod endpoint;
mod json;
mod local;
mod server;
mod wire;

use endpoint::{Directory, Endpoint, Reservation};
use isds_device::{CaptureOwner, CaptureSettings, RawCapture};
use serde::{Deserialize, Serialize};
use server::Server;
use std::time::{Duration, Instant};
pub use wire::Client;

const TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Device,
    Simulator,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Identity {
    pub source: Source,
    pub instance: u64,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Error {
    Busy,
    Unavailable,
    UnsafePath,
    Conflict,
    Access,
    Malformed,
    Incompatible,
    Timeout,
    Lost,
    Ending,
    Io,
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        use std::io::ErrorKind::*;
        match error.kind() {
            TimedOut => Self::Timeout,
            UnexpectedEof | BrokenPipe | ConnectionReset | ConnectionAborted => Self::Lost,
            PermissionDenied => Self::Access,
            ConnectionRefused | NotFound => Self::Unavailable,
            AlreadyExists | AddrInUse => Self::Conflict,
            _ => Self::Io,
        }
    }
}

type Result<T> = std::result::Result<T, Error>;

pub enum Session<T> {
    Host(Host<T>),
    Attached(Client),
}

/// Borrowed access to the guarded device. The reservation stays in the host.
pub struct DeviceAccess<'a>(&'a mut CaptureOwner);

impl DeviceAccess<'_> {
    pub fn capture(
        &mut self,
        settings: CaptureSettings,
    ) -> std::result::Result<RawCapture, isds_device::Error> {
        self.0.capture(settings)
    }
}

/// Dropped in order, including on unwind: stop transport, release application
/// state, retire the endpoint, then surrender the reservation.
pub struct Host<T> {
    server: Server,
    state: T,
    endpoint: Endpoint,
    reservation: Reservation,
}

impl<T> Host<T> {
    pub fn identity(&self) -> Identity {
        self.endpoint.identity()
    }

    pub fn parts(&mut self) -> (&mut T, Option<DeviceAccess<'_>>) {
        (&mut self.state, self.reservation.device().map(DeviceAccess))
    }

    pub fn shutdown(mut self) -> Result<()> {
        self.server.stop()?;
        drop(self.state);
        self.endpoint.retire()
    }
}

/// The initializer runs once on the winner only, before advertising readiness.
pub fn start_or_attach<T>(
    source: Source,
    initialize: impl FnOnce(Identity, Option<DeviceAccess<'_>>) -> Result<T>,
) -> Result<Session<T>> {
    let directory = Directory::open(source, true)?;
    let until = Instant::now() + TIMEOUT;
    let mut reservation = match directory.reserve() {
        Ok(guard) => guard,
        Err(Error::Busy) => {
            #[cfg(test)]
            tests::pause("busy", Some(until));
            loop {
                let remaining = until
                    .checked_duration_since(Instant::now())
                    .ok_or(Error::Busy)?;
                match directory.connect(until) {
                    Err(Error::Unavailable) => {
                        std::thread::sleep(remaining.min(Duration::from_millis(10)))
                    }
                    result => return result.map(Session::Attached),
                }
            }
        }
        Err(error) => return Err(error),
    };
    #[cfg(test)]
    tests::pause("reserved", None);
    let (mut endpoint, listener) = directory.bind()?;
    #[cfg(test)]
    tests::pause("bound", None);
    let identity = endpoint.identity();
    let state = initialize(identity, reservation.device().map(DeviceAccess))?;
    let server = Server::start(listener, identity)?;
    endpoint.publish()?;
    Ok(Session::Host(Host {
        server,
        state,
        endpoint,
        reservation,
    }))
}

/// Never creates a directory, takes a lock or starts a session.
pub fn attach(source: Source) -> Result<Client> {
    Directory::open(source, false)?.connect(Instant::now() + TIMEOUT)
}

#[cfg(test)]
mod tests;
