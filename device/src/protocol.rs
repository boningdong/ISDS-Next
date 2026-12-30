use crate::{Capabilities, Error, profile};
use std::time::{Duration, Instant};

pub(crate) mod acquisition;
pub(crate) mod timing;
pub(crate) use acquisition::capture_timed;
pub use acquisition::{SampleTransport, capture};
use timing::{Event, Route, Timing};

const TRANSFER_WINDOW: Duration = Duration::from_secs(5);

pub(crate) fn deadline() -> Instant {
    Instant::now() + TRANSFER_WINDOW
}

/// Bulk control transfers for the InstruStar handshake, independent of platform USB.
pub trait Transport {
    fn write(&mut self, data: &[u8], timeout: Duration) -> Result<usize, Error>;
    fn read(&mut self, data: &mut [u8], timeout: Duration) -> Result<usize, Error>;
}

struct Exchange<'a, T> {
    port: &'a mut T,
    deadline: Instant,
    timing: Timing<'a>,
    pending: usize,
}

enum Check {
    Before,
    After,
}

impl<'a, T: Transport> Exchange<'a, T> {
    fn new(port: &'a mut T, deadline: Instant) -> Self {
        Self {
            port,
            deadline,
            timing: Timing::default(),
            pending: 0,
        }
    }

    fn budget(&mut self, route: Route, check: Check) -> Result<Duration, Error> {
        let now = self.timing.now();
        let left = self.deadline.saturating_duration_since(now);
        // A zero millisecond libusb timeout means infinite.
        if left.as_millis() == 0 {
            let event = match check {
                Check::Before => Event::RejectedBefore,
                Check::After => Event::RejectedAfter,
            };
            self.timing.record(now, left, self.pending, route, event);
            Err(Error::Timeout)
        } else {
            if matches!(check, Check::Before) {
                self.timing
                    .record(now, left, self.pending, route, Event::Start);
            }
            Ok(left)
        }
    }

    fn transfer(
        &mut self,
        route: Route,
        call: impl FnOnce(&mut T, Duration) -> Result<usize, Error>,
    ) -> Result<usize, Error> {
        let timeout = self.budget(route, Check::Before)?;
        let result = call(self.port, timeout);
        let mut short = false;
        if let (Route::Samples, Ok(count)) = (route, &result) {
            if *count == 0 || *count > self.pending {
                short = true;
            } else {
                self.pending -= count;
            }
        }
        if self.timing.active() {
            let now = self.timing.now();
            self.timing.record(
                now,
                self.deadline.saturating_duration_since(now),
                self.pending,
                route,
                Event::outcome(&result),
            );
        }
        if short {
            Err(Error::ShortTransfer)
        } else {
            result
        }
    }

    fn send(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if self.transfer(Route::Write, |port, timeout| port.write(bytes, timeout))? != bytes.len() {
            return Err(Error::ShortTransfer);
        }
        Ok(())
    }

    fn receive(&mut self, output: &mut [u8]) -> Result<(), Error> {
        // Request whole USB packets even for the final partial reply.
        let mut packet = [0; 512];
        let count = self.transfer(Route::Read, |port, timeout| port.read(&mut packet, timeout))?;
        if count == 0 {
            return Err(Error::ShortTransfer);
        }
        if count != output.len() {
            return Err(Error::Echo);
        }
        output.copy_from_slice(&packet[..count]);
        Ok(())
    }

    fn echo<const N: usize>(&mut self, message: &[u8; N]) -> Result<(), Error> {
        self.send(message)?;
        let mut reply = [0; N];
        self.receive(&mut reply)?;
        if &reply != message {
            return Err(Error::Echo);
        }
        Ok(())
    }

    fn descriptor<R>(
        &mut self,
        decode: impl FnOnce(&[u8; profile::LENGTH]) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let mut bytes = [0; profile::LENGTH];
        let mut pending = &mut bytes[..];
        while !pending.is_empty() {
            let mut packet = [0; 512];
            let count =
                self.transfer(Route::Read, |port, timeout| port.read(&mut packet, timeout))?;
            if count == 0 {
                return Err(Error::ShortTransfer);
            }
            if count > pending.len() {
                return Err(Error::Layout);
            }
            pending[..count].copy_from_slice(&packet[..count]);
            pending = &mut pending[count..];
        }
        decode(&bytes)
    }
}

/// Identify an already exclusively claimed control port without configuring it.
pub fn identify(port: &mut impl Transport, deadline: Instant) -> Result<Capabilities, Error> {
    handshake(port, deadline).map(|(scope, _)| scope)
}

fn handshake(
    port: &mut impl Transport,
    deadline: Instant,
) -> Result<(Capabilities, Option<profile::WidePreset>), Error> {
    handshake_with(port, deadline, profile::decode)
}

fn handshake_with<R>(
    port: &mut impl Transport,
    deadline: Instant,
    decode: impl FnOnce(&[u8; profile::LENGTH]) -> Result<R, Error>,
) -> Result<R, Error> {
    let mut exchange = Exchange::new(port, deadline);
    exchange.echo(&[0xff, 0xff, 0xff, 0xff, 0xff, 0x11, 0x22, 0x33, 0x44, 0x55])?;
    // This is a synchronization token; the device supplies the second half.
    let mut pair = [0x23, 0x51, 0x36, 0x1a, 0x71, 0, 0, 0, 0, 0];
    exchange.send(&pair[..5])?;
    exchange.receive(&mut pair[5..])?;
    exchange.send(&pair)?;
    let capabilities = exchange.descriptor(decode)?;
    #[cfg(isds_qualification)]
    crate::observations::event(format_args!("descriptor accepted"));
    exchange.echo(&[0xaa])?;
    exchange.budget(Route::Read, Check::After)?;
    Ok(capabilities)
}
