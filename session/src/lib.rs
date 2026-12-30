//! In-process desktop ownership. See `docs/local-sessions.md` for the v1 contract.
#![cfg(any(unix, windows))]

#[cfg_attr(windows, path = "windows/endpoint.rs")]
mod endpoint;
mod json;
#[cfg_attr(windows, path = "windows/local.rs")]
mod local;
#[cfg(isds_qualification)]
pub mod qualification;
mod server;
mod shared;
#[cfg(feature = "test-support")]
pub use shared::fixture;
mod wire;
pub use shared::{
    Capabilities, Capture, Fault, LiveHost, Rejection, Report, Role, SharedClient, SharedError,
    ShutdownError, Snapshot, attach_shared, start_shared, start_shared_for_channels,
};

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
    UnsupportedSettings,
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
    pub fn identify(
        &mut self,
    ) -> std::result::Result<isds_device::Capabilities, isds_device::Error> {
        self.0.identify()
    }

    pub fn capture(
        &mut self,
        settings: CaptureSettings,
    ) -> std::result::Result<RawCapture, isds_device::Error> {
        self.0.capture(settings)
    }

    /// Borrow the existing reservation for a finite batch on one open port.
    pub fn repeat(
        &mut self,
        count: u64,
        stop: &std::sync::atomic::AtomicBool,
    ) -> std::result::Result<Vec<RawCapture>, isds_device::BatchFailure> {
        self.0.repeat(count, stop)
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
    match elect(source, |mut reservation, mut endpoint, listener| {
        let identity = endpoint.identity();
        let state = initialize(identity, reservation.device().map(DeviceAccess))?;
        let server = Server::start(listener, identity, None)?;
        endpoint.publish()?;
        Ok(Host {
            server,
            state,
            endpoint,
            reservation,
        })
    })? {
        SessionWinner::Host(host) => Ok(Session::Host(host)),
        SessionWinner::Attached(client) => Ok(Session::Attached(client)),
    }
}

enum SessionWinner<T> {
    Host(T),
    // Keep the normal result handling shared; restricted election refuses Busy.
    #[cfg_attr(isds_qualification, allow(dead_code))]
    Attached(Client),
}

fn elect<T>(
    source: Source,
    // Keep the reservation alive through endpoint cleanup on failed initialization.
    start: impl FnOnce(Reservation, Endpoint, local::Listener) -> Result<T>,
) -> Result<SessionWinner<T>> {
    reserve_or_attach(source, |directory, reservation| {
        let (endpoint, listener) = directory.bind()?;
        #[cfg(all(test, unix))]
        tests::pause("bound", None);
        start(reservation, endpoint, listener)
    })
}

/// Run one guarded operation or read from the existing owner. No retry after contention.
pub fn short_operation<T>(
    source: Source,
    direct: impl FnOnce(Option<DeviceAccess<'_>>) -> T,
    attached: impl FnOnce(SharedClient) -> T,
) -> Result<T> {
    match reserve_or_attach(source, |directory, mut reservation| {
        directory.recover()?;
        Ok(direct(reservation.device().map(DeviceAccess)))
    })? {
        SessionWinner::Host(value) => Ok(value),
        SessionWinner::Attached(client) => {
            Ok(attached(SharedClient::join(client, Role::Observer)?))
        }
    }
}

fn reserve_or_attach<T>(
    source: Source,
    start: impl FnOnce(Directory, Reservation) -> Result<T>,
) -> Result<SessionWinner<T>> {
    let directory = Directory::open(source, true)?;
    #[cfg(not(isds_qualification))]
    let until = Instant::now() + TIMEOUT;
    #[cfg(isds_qualification)]
    qualification::owner().event("election");
    let reservation = match directory.reserve() {
        Ok(guard) => guard,
        #[cfg(not(isds_qualification))]
        Err(Error::Busy) => {
            #[cfg(all(test, unix))]
            tests::pause("busy", Some(until));
            loop {
                let remaining = until
                    .checked_duration_since(Instant::now())
                    .ok_or(Error::Busy)?;
                match directory.connect(until) {
                    Err(Error::Unavailable) => {
                        std::thread::sleep(remaining.min(Duration::from_millis(10)))
                    }
                    result => return result.map(SessionWinner::Attached),
                }
            }
        }
        Err(error) => {
            #[cfg(isds_qualification)]
            qualification::owner().fail(if matches!(error, Error::Busy) {
                "reservation busy"
            } else {
                "reservation failed"
            });
            return Err(error);
        }
    };
    #[cfg(isds_qualification)]
    {
        let Reservation::Device(owner, ..) = &reservation else {
            return Err(Error::Access);
        };
        if !qualification::owner().reserved(owner.lock_identity().map_err(|_| Error::UnsafePath)?) {
            return Err(Error::Conflict);
        }
    }
    #[cfg(all(test, unix))]
    tests::pause("reserved", None);
    start(directory, reservation).map(SessionWinner::Host)
}

/// Never creates a directory, takes a lock or starts a session.
pub fn attach(source: Source) -> Result<Client> {
    Directory::open(source, false)?.connect(Instant::now() + TIMEOUT)
}

#[cfg(all(test, unix))]
mod tests;
