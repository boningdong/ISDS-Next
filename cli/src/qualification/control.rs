//! Single outstanding request on a private inherited socket pair.
use super::{FAILED, STATE, SeqCst, deny};
use serde_json::{Value, json};
use std::{
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::net::UnixStream,
    },
    time::Duration,
};

pub const SECOND: u64 = 1_000_000_000;
const FRESH: u64 = 250_000_000;
pub fn now() -> u64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: writable result for the same clock used by the parent.
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) } != 0 {
        return u64::MAX;
    }
    (t.tv_sec as u64)
        .saturating_mul(SECOND)
        .saturating_add(t.tv_nsec as u64)
}
pub fn inherited(name: &str) -> Option<i32> {
    let fd = std::env::var(name).ok()?.parse::<i32>().ok()?;
    // SAFETY: F_SETFD takes an integer argument; never take standard handles.
    (fd > 2 && unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } == 0).then_some(fd)
}

pub struct Control {
    socket: UnixStream,
    command: String,
    nonce: u64,
    sequence: u32,
    launch: u64,
    progress: u64,
    last: u64,
    issued: u64,
    pub session: Option<u64>,
    pub number: u64,
}

impl Control {
    pub fn open(command: String, fd: i32) -> Option<Self> {
        // SAFETY: supervisor transfers sole ownership of this validated descriptor at exec.
        let socket = unsafe { UnixStream::from_raw_fd(fd) };
        socket.peer_addr().ok()?;
        socket.set_nonblocking(true).ok()?;
        let launch = std::env::var("ISDS_START_NS").ok()?.parse::<u64>().ok()?;
        if launch > now() {
            return None;
        }
        Some(Self {
            socket,
            command,
            nonce: getrandom::u64().ok()?,
            sequence: 0,
            launch,
            progress: launch.checked_add(5 * SECOND)?,
            last: launch,
            issued: 0,
            session: None,
            number: 0,
        })
    }

    fn valid(&mut self, t: u64, deadline: u64) -> bool {
        if STATE.load(SeqCst) & FAILED != 0
            || t < self.last
            || t >= deadline
            || t >= self.progress
            || t - self.launch >= 30 * SECOND
        {
            return deny();
        }
        self.last = t;
        true
    }

    fn quiet(&self) -> bool {
        let fd = self.socket.as_raw_fd();
        let mut p = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let mut byte = 0u8;
        // SAFETY: one initialized pollfd, one writable byte; socket is nonblocking.
        unsafe {
            libc::poll(&mut p, 1, 0) == 0
                && libc::recv(fd, (&raw mut byte).cast(), 1, libc::MSG_PEEK) == -1
                && io::Error::last_os_error().kind() == io::ErrorKind::WouldBlock
        }
    }

    pub fn check(&mut self) -> bool {
        if !self.quiet() {
            return deny();
        }
        self.valid(now(), u64::MAX)
    }

    // Called only for a verified producer return or final consumer completion.
    pub fn progress(&mut self) -> bool {
        if !self.check() {
            return false;
        }
        self.progress = self.last.saturating_add(5 * SECOND);
        true
    }

    fn transfer(&mut self, mut bytes: &mut [u8], send: bool, until: u64) -> bool {
        while !bytes.is_empty() {
            if !self.valid(now(), until) {
                return false;
            }
            let result = if send {
                self.socket.write(bytes)
            } else {
                self.socket.read(bytes)
            };
            match result {
                Ok(0) => return deny(),
                Ok(n) => bytes = &mut bytes[n..],
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(1))
                }
                Err(_) => return deny(),
            }
        }
        true
    }

    pub fn ask(&mut self, phase: &str, data: Value, action: bool) -> bool {
        if !self.check() || self.sequence >= 32 {
            return deny();
        }
        self.sequence += 1;
        let Ok(challenge) = getrandom::u64() else {
            return deny();
        };
        let key = json!([
            self.nonce,
            std::process::id(),
            self.command,
            self.session,
            self.number,
            self.sequence,
            phase,
            challenge
        ]);
        let Ok(mut body) = serde_json::to_vec(&json!({"key":key,"data":data})) else {
            return deny();
        };
        if body.len() > 1 << 20 {
            return deny();
        }
        self.issued = now();
        let until = if action {
            self.issued.saturating_add(FRESH)
        } else {
            u64::MAX
        };
        let mut size = (body.len() as u32).to_be_bytes();
        if !self.transfer(&mut size, true, until)
            || !self.transfer(&mut body, true, until)
            || !self.transfer(&mut size, false, until)
        {
            return false;
        }
        let n = u32::from_be_bytes(size) as usize;
        if !(1..=512).contains(&n) {
            return deny();
        }
        body.resize(n, 0);
        if !self.transfer(&mut body, false, until) || body != key.to_string().as_bytes() {
            return deny();
        }
        self.check() && self.valid(now(), until)
    }

    pub fn commit(&mut self, phase: &str, expected: u32, next: u32, source: bool) -> bool {
        let mut end = self.issued.saturating_add(FRESH);
        if source {
            end = end.min(self.launch.saturating_add(15 * SECOND));
        }
        #[cfg(isds_offline_fixture)]
        super::fixture::pause(phase);
        if !self.quiet() {
            return deny();
        }
        let t = now();
        #[cfg(isds_offline_fixture)]
        let t = super::fixture::at(phase, self.issued, t);
        #[cfg(not(isds_offline_fixture))]
        let _ = phase;
        if !self.valid(t, end) {
            return false;
        }
        #[cfg(isds_offline_fixture)]
        {
            self.last = now();
        }
        STATE
            .compare_exchange(expected, next, SeqCst, SeqCst)
            .is_ok()
            || deny()
    }
}
