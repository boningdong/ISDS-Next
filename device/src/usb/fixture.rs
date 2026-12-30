//! Scripted bulk transfers. This build does not compile the rusb backend.
use super::*;
use std::cell::RefCell;
use std::sync::atomic::{AtomicUsize, Ordering};
static OPENS: AtomicUsize = AtomicUsize::new(0);

pub(super) struct Port {
    replies: RefCell<std::vec::IntoIter<Vec<u8>>>,
    fault: String,
}

impl Port {
    pub fn open() -> Result<Self, Error> {
        let n = OPENS.fetch_add(1, Ordering::Relaxed) + 1;
        std::fs::write(format!("open-{n}"), []).map_err(|_| Error::Usb)?;
        let fault = std::env::var("ISDS_CASE").map_err(|_| Error::Missing)?;
        if fault == "overflow" {
            for _ in 0..800 {
                crate::observations::event(format_args!("overflow"));
            }
        }
        if fault == "missing" {
            return select(std::iter::empty());
        }
        let script = std::fs::read("transfers").map_err(|_| Error::Missing)?;
        let mut bytes = script.as_slice();
        let mut replies = Vec::new();
        while !bytes.is_empty() {
            let (size, tail) = bytes.split_at_checked(2).ok_or(Error::Layout)?;
            let (reply, rest) = tail
                .split_at_checked(u16::from_be_bytes([size[0], size[1]]) as usize)
                .ok_or(Error::Layout)?;
            replies.push(reply.to_vec());
            bytes = rest;
        }
        select([(
            (0xd4a2, 0x5661),
            Self {
                replies: RefCell::new(replies.into_iter()),
                fault,
            },
        )])
    }
    pub fn claim_interface(&self, _: u8) -> Result<(), Error> {
        if self.fault == "claim" {
            Err(Error::Busy)
        } else {
            Ok(())
        }
    }
    pub fn release_interface(&self, _: u8) -> Result<(), Error> {
        if self.fault.contains("release") {
            Err(Error::Usb)
        } else {
            Ok(())
        }
    }
    pub fn write_bulk(&self, _: u8, data: &[u8], _: Duration) -> Result<usize, Error> {
        if self.fault == "short" {
            Ok(0)
        } else {
            Ok(data.len())
        }
    }
    pub fn read_bulk(&self, ep: u8, data: &mut [u8], _: Duration) -> Result<usize, Error> {
        if ep == SAMPLES_IN && self.fault.contains("timeout") {
            return Err(Error::Timeout);
        }
        let reply = self
            .replies
            .borrow_mut()
            .next()
            .ok_or(Error::Disconnected)?;
        data.get_mut(..reply.len())
            .ok_or(Error::ShortTransfer)?
            .copy_from_slice(&reply);
        Ok(reply.len())
    }
}
impl Drop for Port {
    fn drop(&mut self) {
        crate::observations::event(format_args!("fixture drop"));
    }
}
