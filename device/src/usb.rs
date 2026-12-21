use crate::{
    Error, finish,
    protocol::{SampleTransport, Transport},
};
use rusb::{Context, DeviceHandle, UsbContext};
use std::time::Duration;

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

pub(crate) fn with_port<R>(
    operation: impl FnOnce(&mut ControlPort) -> Result<R, Error>,
) -> Result<R, Error> {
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
        trace: trace_enabled(std::env::var_os("ISDS_USB_TRACE").as_deref()),
    };
    port.handle.claim_interface(0).map_err(usb_error)?;
    port.event("Logic d4a2:5661 claimed interface", 0);
    claimed(port, operation, |port| {
        port.handle.release_interface(0).map_err(usb_error)?;
        port.event("released interface", 0);
        Ok(())
    })
}

pub(crate) fn claimed<T: Transport, R>(
    mut port: T,
    operation: impl FnOnce(&mut T) -> Result<R, Error>,
    release: impl FnOnce(T) -> Result<(), Error>,
) -> Result<R, Error> {
    let result = operation(&mut port);
    finish(
        result,
        release(port).map_err(|e| Error::Phase("release interface", Box::new(e))),
    )
}

fn usb_error(error: rusb::Error) -> Error {
    match error {
        rusb::Error::Timeout => Error::Timeout,
        rusb::Error::Busy => Error::Busy,
        rusb::Error::Interrupted => Error::Interrupted,
        rusb::Error::NoDevice => Error::Disconnected,
        _ => Error::Usb,
    }
}

pub(crate) struct ControlPort {
    handle: DeviceHandle<Context>,
    trace: bool,
}

pub(crate) fn trace_enabled(setting: Option<&std::ffi::OsStr>) -> bool {
    setting == Some(std::ffi::OsStr::new("1"))
}

impl SampleTransport for ControlPort {
    fn samples(&mut self, data: &mut [u8], timeout: Duration) -> Result<usize, Error> {
        let count = self
            .handle
            .read_bulk(0x82, data, timeout)
            .map_err(usb_error)?;
        self.event("sample bytes", count);
        Ok(count)
    }

    fn phase(&self, phase: &'static str) {
        self.event(phase, 1);
    }

    fn diagnostic(&self, message: std::fmt::Arguments<'_>) {
        if self.trace {
            use std::io::Write;
            let _ = writeln!(std::io::stderr(), "{message}");
        }
    }
}

impl ControlPort {
    fn event(&self, label: &str, count: usize) {
        self.diagnostic(format_args!("{label}: {count}"));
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
