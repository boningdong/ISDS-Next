use crate::{
    Capabilities, Error,
    protocol::{self, Transport},
};
use rusb::{Context, DeviceHandle, UsbContext};
use std::time::{Duration, Instant};

pub(crate) fn select<T>(devices: impl IntoIterator<Item = ((u16, u16), T)>) -> Result<T, Error> {
    let mut candidate = None;
    let mut missing = Error::Missing;
    for (id, device) in devices {
        match id {
            (0xd4a2, 0x5661) if candidate.is_none() => candidate = Some(device),
            (0xd4a2, 0x5661) => return Err(Error::Multiple),
            (0x0925, 0x3881) => missing = Error::WrongMode,
            _ => {}
        }
    }
    candidate.ok_or(missing)
}

pub(crate) fn identify() -> Result<Capabilities, Error> {
    let context = Context::new().map_err(usb_error)?;
    let devices = context.devices().map_err(usb_error)?;
    let candidates = devices
        .iter()
        .map(|device| {
            let info = device.device_descriptor().map_err(usb_error)?;
            Ok(((info.vendor_id(), info.product_id()), device))
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let port = ControlPort {
        handle: select(candidates)?.open().map_err(usb_error)?,
        trace: std::env::var_os("ISDS_USB_TRACE").is_some(),
    };
    port.handle.claim_interface(0).map_err(usb_error)?;
    port.event("Logic d4a2:5661 claimed interface", 0);
    identify_claimed(port, |port| {
        port.handle.release_interface(0).map_err(usb_error)?;
        port.event("released interface", 0);
        Ok(())
    })
}

pub(crate) fn identify_claimed<T: Transport>(
    mut port: T,
    release: impl FnOnce(T) -> Result<(), Error>,
) -> Result<Capabilities, Error> {
    let result = protocol::identify(&mut port, Instant::now() + Duration::from_secs(5));
    let released = release(port);
    result.and_then(|scope| released.map(|()| scope))
}

fn usb_error(error: rusb::Error) -> Error {
    match error {
        rusb::Error::Timeout => Error::Timeout,
        rusb::Error::Busy => Error::Busy,
        _ => Error::Usb,
    }
}

struct ControlPort {
    handle: DeviceHandle<Context>,
    trace: bool,
}

impl ControlPort {
    fn event(&self, label: &str, count: usize) {
        if self.trace {
            use std::io::Write;
            let _ = writeln!(std::io::stderr(), "{label}: {count}");
        }
    }
}

impl Transport for ControlPort {
    fn write(&mut self, data: &[u8], timeout: Duration) -> Result<usize, Error> {
        let count = self
            .handle
            .write_bulk(0x01, data, timeout)
            .map_err(usb_error)?;
        self.event("sent bytes", count);
        Ok(count)
    }

    fn read(&mut self, data: &mut [u8], timeout: Duration) -> Result<usize, Error> {
        let count = self
            .handle
            .read_bulk(0x81, data, timeout)
            .map_err(usb_error)?;
        self.event("received bytes", count);
        Ok(count)
    }
}
