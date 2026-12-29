use super::{Failure, SharedClient, protocol::Protocol};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::windows::io::{AsHandle, AsRawHandle},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

// Never hold Rust's process-wide stdout lock across a potentially blocked write.
// Only the worker owns the duplicated handle; it owns no session resources.
fn cancel(writer: std::thread::JoinHandle<()>) {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CancelSynchronousIo(thread: std::os::windows::io::RawHandle) -> i32;
    }
    let deadline = Instant::now() + Duration::from_millis(250);
    while !writer.is_finished() && Instant::now() < deadline {
        // SAFETY: the JoinHandle keeps the thread handle valid. Cancellation
        // can race entry to WriteFile, so retry within a bounded grace period.
        unsafe {
            CancelSynchronousIo(writer.as_raw_handle());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    if writer.is_finished() {
        let _ = writer.join();
    }
}

// Windows console and pipe handles have different readiness APIs. Bounded
// workers keep a stalled stdio peer from holding up session shutdown.
pub(super) fn serve(
    client: &mut SharedClient,
    owner: bool,
    stop: &AtomicBool,
) -> Result<(), Failure> {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .spawn(move || {
            let mut input = io::stdin().lock();
            loop {
                let mut buf = vec![0; 8192];
                let result = input.read(&mut buf).map(|size| {
                    buf.truncate(size);
                    buf
                });
                let end = result.as_ref().map_or(true, Vec::is_empty);
                if tx.send(result).is_err() || end {
                    break;
                }
            }
        })
        .map_err(io_error)?;
    let (send, receive) = mpsc::sync_channel::<Vec<u8>>(1);
    let (ack, done) = mpsc::sync_channel(1);
    let mut out = File::from(
        io::stdout()
            .as_handle()
            .try_clone_to_owned()
            .map_err(io_error)?,
    );
    let writer = std::thread::Builder::new()
        .spawn(move || {
            for bytes in receive {
                if ack
                    .send(out.write_all(&bytes).and_then(|_| out.flush()))
                    .is_err()
                {
                    break;
                }
            }
        })
        .map_err(io_error)?;
    let mut line = Vec::new();
    let mut protocol = Protocol::default();
    while !stop.load(Ordering::Relaxed) {
        if client.wait_for_end(Duration::ZERO)? {
            return Err(isds_session::Error::Ending.into());
        }
        let chunk = match rx.recv_timeout(Duration::from_millis(50)) {
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => return Err(Failure::new("session_io", "MCP input ended")),
            Ok(result) => result.map_err(io_error)?,
        };
        if chunk.is_empty() {
            break;
        }
        for byte in chunk {
            if byte == b'\n' {
                if let Some(reply) = protocol.handle(&line, client, owner) {
                    let mut response = serde_json::to_vec(&reply)
                        .map_err(|e| Failure::new("output_failed", e.to_string()))?;
                    response.push(b'\n');
                    send.send(response)
                        .map_err(|_| Failure::new("output_failed", "MCP output closed"))?;
                    let deadline = Instant::now() + Duration::from_secs(5);
                    loop {
                        match done.recv_timeout(Duration::from_millis(50)) {
                            Ok(result) => {
                                result.map_err(io_error)?;
                                break;
                            }
                            Err(mpsc::RecvTimeoutError::Timeout)
                                if !stop.load(Ordering::Relaxed) && Instant::now() < deadline =>
                            {
                                continue;
                            }
                            Err(_) => {
                                drop(send);
                                cancel(writer);
                                return Err(Failure::new(
                                    "output_failed",
                                    "MCP output interrupted or timed out",
                                ));
                            }
                        }
                    }
                }
                line.clear()
            } else if line.len() == 65536 {
                return Err(Failure::new(
                    "invalid_arguments",
                    "MCP line exceeds 65536 bytes",
                ));
            } else {
                line.push(byte)
            }
        }
    }
    drop(send);
    writer
        .join()
        .map_err(|_| Failure::new("output_failed", "MCP writer stopped"))
}
fn io_error(e: io::Error) -> Failure {
    Failure::new("session_io", format!("MCP pipe: {e}"))
}
