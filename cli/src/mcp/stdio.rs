use super::{Failure, SharedClient, protocol::Protocol};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    fs::{OFlags, fcntl_getfl, fcntl_setfl},
    io::{Errno, read, write},
};
use std::{
    io,
    os::fd::AsFd,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const MAX_LINE: usize = 65536;
const OUTPUT_LIMIT: Duration = Duration::from_secs(5);

fn io_error(error: Errno) -> Failure {
    Failure::new("session_io", format!("MCP pipe: {error}"))
}

fn ready(fd: &impl AsFd, flags: PollFlags) -> Result<bool, Failure> {
    let mut fds = [PollFd::new(fd, flags)];
    let timeout = Timespec {
        tv_sec: 0,
        tv_nsec: 50_000_000,
    };
    match poll(&mut fds, Some(&timeout)) {
        Ok(n) => Ok(n != 0),
        Err(Errno::INTR) => Ok(false),
        Err(e) => Err(io_error(e)),
    }
}

fn send(mut bytes: &[u8]) -> Result<(), Failure> {
    let out = io::stdout();
    // A writable pipe may fit only a prefix of a full-resolution frame.
    let flags = fcntl_getfl(&out).map_err(io_error)?;
    fcntl_setfl(&out, flags | OFlags::NONBLOCK).map_err(io_error)?;
    let deadline = Instant::now() + OUTPUT_LIMIT;
    let result = (|| {
        while !bytes.is_empty() {
            if Instant::now() >= deadline {
                return Err(Failure::new("output_failed", "MCP output timed out"));
            }
            match write(&out, bytes) {
                Ok(0) => return Err(Failure::new("output_failed", "MCP pipe closed")),
                Ok(n) => bytes = &bytes[n..],
                Err(Errno::INTR) => continue,
                Err(Errno::AGAIN) => {
                    ready(&out, PollFlags::OUT)?;
                }
                Err(e) => return Err(Failure::new("output_failed", format!("MCP output: {e}"))),
            }
        }
        Ok(())
    })();
    result.and(fcntl_setfl(&out, flags).map_err(io_error))
}

pub(super) fn serve(
    client: &mut SharedClient,
    owner: bool,
    stop: &AtomicBool,
) -> Result<(), Failure> {
    let input = io::stdin();
    let mut buffer = [0; 8192];
    let mut line = Vec::new();
    // Keep one encoding buffer across calls, including repeated full-frame reads.
    let mut response = Vec::new();
    let mut protocol = Protocol::default();
    while !stop.load(Ordering::Relaxed) {
        if client.wait_for_end(Duration::ZERO)? {
            return Err(isds_session::Error::Ending.into());
        }
        if !ready(&input, PollFlags::IN)? {
            continue;
        }
        let size = match read(&input, &mut buffer[..]) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(Errno::INTR | Errno::AGAIN) => continue,
            Err(e) => return Err(io_error(e)),
        };
        for byte in &buffer[..size] {
            if *byte == b'\n' {
                if let Some(reply) = protocol.handle(&line, client, owner) {
                    response.clear();
                    serde_json::to_writer(&mut response, &reply)
                        .map_err(|e| Failure::new("output_failed", e.to_string()))?;
                    drop(reply);
                    response.push(b'\n');
                    send(&response)?;
                }
                line.clear();
            } else if line.len() == MAX_LINE {
                return Err(Failure::new(
                    "invalid_arguments",
                    "MCP line exceeds 65536 bytes",
                ));
            } else {
                line.push(*byte);
            }
        }
    }
    Ok(())
}
