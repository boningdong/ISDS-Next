use crate::{Capabilities, Error, profile};
use std::time::{Duration, Instant};

mod acquisition;
pub use acquisition::{SampleTransport, capture};

pub(crate) fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(5)
}

/// Bulk control transfers for the InstruStar handshake, independent of platform USB.
pub trait Transport {
    fn write(&mut self, data: &[u8], timeout: Duration) -> Result<usize, Error>;
    fn read(&mut self, data: &mut [u8], timeout: Duration) -> Result<usize, Error>;
}

struct Exchange<'a, T> {
    port: &'a mut T,
    deadline: Instant,
}

impl<T: Transport> Exchange<'_, T> {
    fn remaining(&self) -> Result<Duration, Error> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        // A zero millisecond libusb timeout means infinite.
        if left.as_millis() == 0 {
            Err(Error::Timeout)
        } else {
            Ok(left)
        }
    }

    fn send(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if self.port.write(bytes, self.remaining()?)? != bytes.len() {
            return Err(Error::ShortTransfer);
        }
        Ok(())
    }

    fn receive(&mut self, output: &mut [u8]) -> Result<(), Error> {
        // Request whole USB packets even for the final partial reply.
        let mut packet = [0; 512];
        let count = self.port.read(&mut packet, self.remaining()?)?;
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

    fn descriptor(&mut self) -> Result<(Capabilities, Option<profile::WidePreset>), Error> {
        let mut bytes = [0; profile::LENGTH];
        let mut pending = &mut bytes[..];
        while !pending.is_empty() {
            let mut packet = [0; 512];
            let count = self.port.read(&mut packet, self.remaining()?)?;
            if count == 0 {
                return Err(Error::ShortTransfer);
            }
            if count > pending.len() {
                return Err(Error::Layout);
            }
            pending[..count].copy_from_slice(&packet[..count]);
            pending = &mut pending[count..];
        }
        profile::decode(&bytes)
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
    let mut exchange = Exchange { port, deadline };
    exchange.echo(&[0xff, 0xff, 0xff, 0xff, 0xff, 0x11, 0x22, 0x33, 0x44, 0x55])?;
    // This is a synchronization token; the device supplies the second half.
    let mut pair = [0x23, 0x51, 0x36, 0x1a, 0x71, 0, 0, 0, 0, 0];
    exchange.send(&pair[..5])?;
    exchange.receive(&mut pair[5..])?;
    exchange.send(&pair)?;
    let capabilities = exchange.descriptor()?;
    exchange.echo(&[0xaa])?;
    exchange.remaining()?;
    Ok(capabilities)
}
