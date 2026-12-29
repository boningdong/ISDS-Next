use super::{Failure, SharedClient, protocol::Protocol};
use std::{
    io::{self, Read, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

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
    std::thread::Builder::new()
        .spawn(move || {
            let mut out = io::stdout().lock();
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
                    done.recv_timeout(Duration::from_secs(5))
                        .map_err(|_| Failure::new("output_failed", "MCP output timed out"))?
                        .map_err(io_error)?;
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
    Ok(())
}
fn io_error(e: io::Error) -> Failure {
    Failure::new("session_io", format!("MCP pipe: {e}"))
}
