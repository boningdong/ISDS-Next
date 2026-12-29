use crate::{Error, Result};
use Stream as UnixStream;
pub use rustix::event::PollFlags;
use rustix::event::{PollFd, poll};
use rustix::net::{self, AddressFamily, SocketAddrUnix, SocketType};
use std::io;
pub use std::os::unix::net::{UnixListener as Listener, UnixStream as Stream};
use std::path::Path;
use std::time::Instant;

pub fn uid() -> u32 {
    // SAFETY: geteuid has no preconditions.
    unsafe { libc::geteuid() }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn peer(stream: &UnixStream) -> Option<u32> {
    net::sockopt::socket_peercred(stream)
        .ok()
        .map(|cred| cred.uid.as_raw())
}

#[cfg(any(
    target_vendor = "apple",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
))]
fn peer(stream: &UnixStream) -> Option<u32> {
    use std::os::fd::AsRawFd;
    let (mut user, mut group) = (0, 0);
    // SAFETY: the borrowed socket is live and both output pointers are writable.
    let rc = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut user, &mut group) };
    (rc == 0).then_some(user)
}

#[cfg(not(any(
    target_vendor = "apple",
    target_os = "linux",
    target_os = "android",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
)))]
fn peer(_: &UnixStream) -> Option<u32> {
    None
}

fn authorize(user: Option<u32>) -> Result<()> {
    if user == Some(uid()) {
        Ok(())
    } else {
        Err(Error::Access)
    }
}

pub fn verify(stream: &UnixStream) -> Result<()> {
    authorize(peer(stream))
}

pub fn wait(fds: &mut [PollFd<'_>], until: Option<Instant>) -> Result<()> {
    loop {
        let timeout = until.map(|end| {
            let left = end.saturating_duration_since(Instant::now());
            rustix::event::Timespec {
                tv_sec: left.as_secs() as _,
                tv_nsec: left.subsec_nanos().into(),
            }
        });
        match poll(fds, timeout.as_ref()) {
            Err(rustix::io::Errno::INTR) => continue,
            Err(_) => return Err(Error::Io),
            Ok(_) => return Ok(()),
        }
    }
}

pub fn ready(stream: &UnixStream, events: PollFlags, end: Instant) -> Result<()> {
    wait(&mut [PollFd::new(stream, events)], Some(end))?;
    if Instant::now() >= end {
        Err(Error::Timeout)
    } else {
        Ok(())
    }
}

pub fn readable(stream: &Stream, end: Option<Instant>) -> Result<bool> {
    let mut fds = [PollFd::new(stream, PollFlags::IN)];
    wait(&mut fds, end)?;
    Ok(!fds[0].revents().is_empty())
}

pub fn address(path: &Path) -> Result<SocketAddrUnix> {
    SocketAddrUnix::new(path).map_err(|_| Error::UnsafePath)
}

// Even a full listener backlog must not turn discovery into a blocking connect.
pub fn connect(path: &Path, end: Instant) -> io::Result<UnixStream> {
    let fd = net::socket(AddressFamily::UNIX, SocketType::STREAM, None)?;
    rustix::io::ioctl_fioclex(&fd)?;
    let stream = UnixStream::from(fd);
    stream.set_nonblocking(true)?;
    match net::connect(&stream, &SocketAddrUnix::new(path)?) {
        Err(rustix::io::Errno::INPROGRESS) => {
            ready(&stream, PollFlags::OUT, end).map_err(|_| io::ErrorKind::TimedOut)?;
            if let Some(error) = stream.take_error()? {
                return Err(error);
            }
        }
        result => result?,
    }
    Ok(stream)
}

#[test]
fn unknown_and_different_peer_uids_are_rejected() {
    assert_eq!(authorize(None), Err(Error::Access));
    assert_eq!(authorize(Some(uid().wrapping_add(1))), Err(Error::Access));
    assert_eq!(authorize(Some(uid())), Ok(()));
}
