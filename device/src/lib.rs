//! Scope identification and capability checks. No acquisition commands.
mod profile;
pub mod protocol;
mod usb;

use std::fmt;
use std::fs::{File, OpenOptions};
use std::path::Path;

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
            Self::Timeout => "identification timed out; stop and check scope responsiveness",
            Self::ShortTransfer => "incomplete USB transfer; check the connection",
            Self::Echo => "invalid identification echo; check device compatibility",
            Self::Revision => "unsupported model or descriptor revision; check supported hardware",
            Self::Layout => "unexpected descriptor layout; check firmware compatibility",
            Self::Channels => "select distinct available channels",
            Self::Rate => "select an advertised sample rate",
        })
    }
}

impl std::error::Error for Error {}

pub fn identify() -> Result<Capabilities, Error> {
    let home = std::env::home_dir()
        .filter(|path| path.is_absolute())
        .ok_or(Error::Ownership)?;
    with_owner(&home.join(".isds.lock"), usb::identify)
}

fn with_owner<T>(path: &Path, operation: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    // Keep the inode in place across runs so competing processes lock the same file.
    let owner: File = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .map_err(|_| Error::Ownership)?;
    owner.try_lock().map_err(|err| match err {
        std::fs::TryLockError::WouldBlock => Error::Busy,
        _ => Error::Ownership,
    })?;
    operation()
}

#[cfg(test)]
mod tests;
