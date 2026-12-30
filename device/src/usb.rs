use crate::protocol::timing::{Event, Route, Timing, Trace};
use crate::{
    Error, finish,
    protocol::{SampleTransport, Transport},
};
#[cfg(not(isds_offline_fixture))]
use rusb::{Context, DeviceHandle, UsbContext};
#[cfg(isds_offline_fixture)]
mod fixture;
use std::io::Write;
use std::time::Duration;

const CONTROL_OUT: u8 = 0x01;
const CONTROL_IN: u8 = 0x81;
const SAMPLES_IN: u8 = 0x82;

pub(crate) fn capture(settings: crate::CaptureSettings) -> Result<crate::RawCapture, Error> {
    deferred_trace(
        || std::io::stderr().lock(),
        |trace| {
            with_port(|port| {
                *trace = port.trace.then(|| Trace::new(std::time::Instant::now()));
                crate::protocol::capture_timed(
                    port,
                    settings,
                    Timing {
                        trace: trace.as_mut(),
                        ..Default::default()
                    },
                )
            })
        },
    )
}

pub(crate) fn deferred_trace<W: Write, R>(
    sink: impl FnOnce() -> W,
    operation: impl FnOnce(&mut Option<Trace>) -> R,
) -> R {
    let mut trace = None;
    let result = operation(&mut trace);
    // Even failed release and handle drop precede potentially blocking diagnostics.
    if let Some(trace) = trace {
        let _ = write_trace(&trace, sink());
    }
    result
}

pub(crate) fn write_trace(trace: &Trace, mut sink: impl Write) -> std::io::Result<()> {
    if trace.truncated {
        writeln!(sink, "usb timing truncated")?;
    }
    for row in &trace.records {
        let (endpoint, direction) = match row.route {
            Route::Write => (CONTROL_OUT, "OUT"),
            Route::Read => (CONTROL_IN, "IN"),
            Route::Samples => (SAMPLES_IN, "IN"),
        };
        write!(
            sink,
            "usb t_us={} phase={:?} ep={endpoint:02x} {direction} pending_bytes={} remaining_us={} ",
            row.offset.as_micros(),
            row.phase,
            row.pending,
            row.left.as_micros()
        )?;
        match row.event {
            Event::Start => writeln!(sink, "start"),
            Event::Complete(n) => writeln!(sink, "complete bytes={n}"),
            Event::TransportError(class) => writeln!(sink, "transport_error={class}"),
            Event::RejectedBefore => writeln!(sink, "deadline_before"),
            Event::RejectedAfter => writeln!(sink, "deadline_after"),
        }?;
    }
    Ok(())
}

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

#[cfg(not(isds_offline_fixture))]
fn open() -> Result<DeviceHandle<Context>, Error> {
    let context = Context::new().map_err(usb_error)?;
    let devices = context.devices().map_err(usb_error)?;
    let candidates = devices
        .iter()
        .map(|device| {
            let info = device.device_descriptor().map_err(usb_error)?;
            Ok(((info.vendor_id(), info.product_id()), device))
        })
        .collect::<Result<Vec<_>, Error>>()?;
    select(candidates)?.open().map_err(usb_error)
}

pub(crate) fn with_port<R>(
    operation: impl FnOnce(&mut ControlPort) -> Result<R, Error>,
) -> Result<R, Error> {
    let port = ControlPort {
        #[cfg(not(isds_offline_fixture))]
        handle: open()?,
        #[cfg(isds_offline_fixture)]
        handle: fixture::Port::open()?,
        trace: !cfg!(isds_qualification)
            && trace_enabled(std::env::var_os("ISDS_USB_TRACE").as_deref()),
    };
    #[cfg(isds_qualification)]
    port.event("claim attempt", 0);
    if let Err(error) = port.handle.claim_interface(0) {
        #[cfg(isds_qualification)]
        crate::observations::enter(crate::observations::Stage::Release);
        drop(port);
        #[cfg(isds_qualification)]
        crate::observations::event(format_args!("port dropped without claim"));
        return Err(usb_error(error));
    }
    port.event("Logic d4a2:5661 claimed interface", 0);
    let result = claimed(port, operation, |port| {
        #[cfg(isds_qualification)]
        {
            crate::observations::enter(crate::observations::Stage::Release);
            port.event("release attempt", 0);
        }
        if let Err(error) = port.handle.release_interface(0) {
            #[cfg(isds_qualification)]
            port.event("release failed", 0);
            return Err(usb_error(error));
        }
        port.event("released interface", 0);
        Ok(())
    });
    #[cfg(isds_qualification)]
    crate::observations::event(format_args!("port dropped"));
    result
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

#[cfg(isds_offline_fixture)]
fn usb_error(error: Error) -> Error {
    error
}
#[cfg(not(isds_offline_fixture))]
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
    #[cfg(not(isds_offline_fixture))]
    handle: DeviceHandle<Context>,
    #[cfg(isds_offline_fixture)]
    handle: fixture::Port,
    trace: bool,
}

pub(crate) fn trace_enabled(setting: Option<&std::ffi::OsStr>) -> bool {
    setting == Some(std::ffi::OsStr::new("1"))
}

impl SampleTransport for ControlPort {
    fn samples(&mut self, data: &mut [u8], timeout: Duration) -> Result<usize, Error> {
        let count = self
            .handle
            .read_bulk(SAMPLES_IN, data, timeout)
            .map_err(usb_error)?;
        self.event("sample bytes", count);
        Ok(count)
    }

    fn phase(&self, phase: &'static str) {
        self.event(phase, 1);
    }

    fn diagnostic(&self, message: std::fmt::Arguments<'_>) {
        #[cfg(isds_qualification)]
        crate::observations::event(message);
        if self.trace {
            let _ = writeln!(std::io::stderr(), "{message}");
        }
    }
}

impl ControlPort {
    pub(crate) fn tracing(&self) -> bool {
        self.trace
    }

    fn event(&self, label: &str, count: usize) {
        self.diagnostic(format_args!("{label}: {count}"));
    }
}

impl Transport for ControlPort {
    fn write(&mut self, data: &[u8], timeout: Duration) -> Result<usize, Error> {
        #[cfg(isds_qualification)]
        if data.first() == Some(&2) {
            crate::observations::event(format_args!("command {data:02x?}"));
        }
        let count = self
            .handle
            .write_bulk(CONTROL_OUT, data, timeout)
            .map_err(usb_error)?;
        self.event("sent bytes", count);
        Ok(count)
    }

    fn read(&mut self, data: &mut [u8], timeout: Duration) -> Result<usize, Error> {
        let count = self
            .handle
            .read_bulk(CONTROL_IN, data, timeout)
            .map_err(usb_error)?;
        self.event("received bytes", count);
        Ok(count)
    }
}
