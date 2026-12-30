//! Exclusive scope identification and bounded raw acquisition.
mod batch;
#[cfg(isds_qualification)]
pub mod observations;
mod profile;
pub mod protocol;
mod raw_frame;
mod source;
mod usb;
#[cfg(all(isds_offline_fixture, not(isds_qualification)))]
compile_error!("fixture requires qualification");

pub use batch::{BatchFailure, MAX_FRAMES};
pub use raw_frame::{ConversionError, bind_display_scales};
pub use source::{CaptureFailure, DeviceSource};

use std::fmt;
use std::fs::{File, OpenOptions};
use std::path::Path;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureSettings {
    pub channels: Vec<u8>,
    pub rate_hz: u32,
    pub samples_per_channel: usize,
}

impl Default for CaptureSettings {
    fn default() -> Self {
        profile::raw_settings()
    }
}

#[derive(Debug)]
pub struct UnverifiedInputs {
    pub requested_gain: &'static str,
    pub requested_coupling: &'static str,
}

#[derive(Debug)]
pub struct RawCapture {
    pub scales: Option<[isds_acquisition::VoltageScale; 2]>,
    pub settings: CaptureSettings,
    /// Input requests only; acknowledgements do not establish applied analog settings.
    pub unverified_inputs: UnverifiedInputs,
    /// Host elapsed time from setup through sample receipt, excluding shutdown.
    pub elapsed: Duration,
    /// Interleaved unsigned ADC codes in settings channel order.
    /// Within-frame sample continuity is unknown.
    pub adc_codes: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Capabilities {
    pub model: String,
    pub channels: u8,
    pub advertised_hz: Vec<u32>,
}

impl Capabilities {
    /// Check advertised settings only. This cannot establish sample continuity.
    pub fn validate(&self, channels: &[u8], rate_hz: u32) -> Result<(), Error> {
        if channels.is_empty()
            || channels
                .iter()
                .enumerate()
                .any(|(i, ch)| !(1..=self.channels).contains(ch) || channels[..i].contains(ch))
        {
            return Err(Error::Channels);
        }
        if !self.advertised_hz.contains(&rate_hz) {
            return Err(Error::Rate);
        }
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Ownership,
    Busy,
    Missing,
    WrongMode,
    Multiple,
    Usb,
    Timeout,
    ShortTransfer,
    Echo,
    Revision,
    Layout,
    Channels,
    Rate,
    UnsupportedCapture,
    GainLayout,
    Ack,
    Interrupted,
    Disconnected,
    Phase(&'static str, Box<Error>),
    Cleanup(Box<Error>, Box<Error>),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Ownership => "cannot lock scope; check home directory permissions",
            Self::Busy => "scope busy; close the other scope session",
            Self::Missing => "scope absent; check USB connection and Logic mode",
            Self::WrongMode => "possible Saleae mode; check the Logic switch",
            Self::Multiple => "multiple candidate scopes; connect only one",
            Self::Usb => "USB access failed; check connection and interface access",
            Self::Timeout => "transfer timed out; stop and check scope responsiveness",
            Self::ShortTransfer => "incomplete USB transfer; check the connection",
            Self::Echo => "invalid identification echo; check device compatibility",
            Self::Revision => "unsupported model or descriptor revision; check supported hardware",
            Self::Layout => "unexpected descriptor layout; check firmware compatibility",
            Self::Channels => "select distinct available channels",
            Self::Rate => "select an advertised sample rate",
            Self::UnsupportedCapture => "unsupported capture settings; use the raw capture preset",
            Self::GainLayout => {
                "input levels do not match the supported wide preset; check scope compatibility"
            }
            Self::Ack => "invalid command acknowledgement; stop and check scope compatibility",
            Self::Interrupted => "USB transfer interrupted; check scope state",
            Self::Disconnected => "scope disconnected; check USB connection",
            Self::Phase(phase, error) => return write!(f, "{phase}: {error}"),
            Self::Cleanup(primary, cleanup) => return write!(f, "{primary}; cleanup: {cleanup}"),
        })
    }
}

impl std::error::Error for Error {}

pub fn identify() -> Result<Capabilities, Error> {
    CaptureOwner::acquire()?.identify()
}

pub fn capture(settings: CaptureSettings) -> Result<RawCapture, Error> {
    CaptureOwner::acquire()?.capture(settings)
}

/// Exclusive across pulls. Each capture or batch opens and releases its own port.
/// Drop the owner after the last pull, including on acquisition failure.
pub struct CaptureOwner {
    _lock: File,
}

impl CaptureOwner {
    pub fn identify(&mut self) -> Result<Capabilities, Error> {
        usb::with_port(|port| protocol::identify(port, protocol::deadline()))
    }

    pub fn acquire() -> Result<Self, Error> {
        let home = std::env::home_dir()
            .filter(|path| path.is_absolute())
            .ok_or(Error::Ownership)?;
        Self::at(&home.join(".isds.lock"))
    }

    pub fn capture(&mut self, settings: CaptureSettings) -> Result<RawCapture, Error> {
        usb::capture(settings)
    }

    fn at(path: &Path) -> Result<Self, Error> {
        // Keep the inode in place across runs so competing processes lock the same file.
        let mut options = OpenOptions::new();
        options.create(!cfg!(isds_qualification)).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            // A FIFO must not stall startup. Never follow a substituted lock.
            options
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
            if let Ok(metadata) = path.symlink_metadata()
                && !metadata.is_file()
            {
                return Err(Error::Ownership);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // FILE_SHARE_READ | FILE_SHARE_WRITE (no delete) and OPEN_REPARSE_POINT.
            options.share_mode(3).custom_flags(0x00200000);
        }
        let owner = options.open(path).map_err(|_| Error::Ownership)?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            let metadata = owner.metadata().map_err(|_| Error::Ownership)?;
            if !metadata.is_file() || metadata.file_attributes() & 0x400 != 0 {
                return Err(Error::Ownership);
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let metadata = owner.metadata().map_err(|_| Error::Ownership)?;
            // SAFETY: geteuid has no arguments or preconditions.
            if !metadata.is_file()
                || metadata.nlink() != 1
                || metadata.uid() != unsafe { libc::geteuid() }
            {
                return Err(Error::Ownership);
            }
        }
        owner.try_lock().map_err(|err| match err {
            std::fs::TryLockError::WouldBlock => Error::Busy,
            _ => Error::Ownership,
        })?;
        #[cfg(isds_qualification)]
        {
            use std::os::unix::fs::MetadataExt;
            let path = path.symlink_metadata().map_err(|_| Error::Ownership)?;
            let metadata = owner.metadata().map_err(|_| Error::Ownership)?;
            if (path.dev(), path.ino()) != (metadata.dev(), metadata.ino()) || path.nlink() != 1 {
                return Err(Error::Ownership);
            }
        }
        Ok(Self { _lock: owner })
    }

    #[cfg(isds_qualification)]
    pub fn lock_identity(&self) -> Result<(u64, u64), Error> {
        use std::os::unix::fs::MetadataExt;
        let m = self._lock.metadata().map_err(|_| Error::Ownership)?;
        Ok((m.dev(), m.ino()))
    }
}

fn finish<T>(result: Result<T, Error>, cleanup: Result<(), Error>) -> Result<T, Error> {
    match (result, cleanup) {
        (result, Ok(())) => result,
        (Ok(_), Err(error)) => Err(error),
        (Err(primary), Err(error)) => Err(Error::Cleanup(Box::new(primary), Box::new(error))),
    }
}

#[cfg(test)]
mod tests;
