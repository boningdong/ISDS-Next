use super::{protocol::*, state::MAX_BYTES};
use crate::{Client, Error, Identity, Result, local};
use isds_acquisition::{CaptureId, Frame, Settings};
use rustix::event::PollFlags;
use std::io::{ErrorKind, Read};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq, Eq)]
pub enum SharedError {
    /// Terminal. Never replay this request on another connection.
    Transport(Error),
    /// This connection can continue.
    Rejected(Rejection),
}

type Response<T> = std::result::Result<T, SharedError>;

#[derive(Debug)]
pub struct Capture {
    pub revision: u64,
    pub frame: Frame,
}

pub struct SharedClient {
    client: Client,
    peer: u64,
}

impl SharedClient {
    pub(crate) fn join(client: Client, role: Role) -> Result<Self> {
        let mut shared = Self { client, peer: 0 };
        match shared.state(Request::Join(Join { role })) {
            Ok(snapshot) => {
                shared.peer = snapshot.peer;
                Ok(shared)
            }
            Err(SharedError::Transport(error)) => Err(error),
            Err(_) => Err(Error::Malformed),
        }
    }

    pub fn identity(&self) -> Identity {
        self.client.identity()
    }
    pub fn wait_for_end(&mut self, idle: Duration) -> Result<bool> {
        self.client.wait_for_end(idle)
    }

    fn state(&mut self, request: Request) -> Response<Snapshot> {
        let instance = self.identity().instance;
        let peer = self.peer;
        self.client
            .call(request, |reply, _, _| match reply.outcome {
                Outcome::State(s)
                    if s.instance == instance
                        && s.peer != 0
                        && (peer == 0 || peer == s.peer)
                        && s.revision != 0
                        && s.epoch != 0
                        && s.oldest <= s.latest
                        && (s.oldest == 0) == (s.latest == 0)
                        && (s.latest_revision == 0) == (s.latest == 0)
                        && s.latest_revision <= s.revision
                        && s.capabilities.supports(s.settings()) =>
                {
                    Ok(Ok(s))
                }
                Outcome::Rejected(r) => Ok(Err(SharedError::Rejected(r.reason))),
                _ => Err(Error::Malformed),
            })
            .map_err(SharedError::Transport)?
    }

    fn epoch(&self, basis: &Snapshot) -> Response<Epoch> {
        if basis.instance != self.identity().instance || basis.peer != self.peer {
            return Err(SharedError::Rejected(Rejection::Foreign));
        }
        Ok(Epoch { epoch: basis.epoch })
    }

    pub fn inspect(&mut self) -> Response<Snapshot> {
        self.state(Request::Inspect(Empty {}))
    }
    pub fn claim(&mut self, basis: &Snapshot) -> Response<Snapshot> {
        self.state(Request::Claim(self.epoch(basis)?))
    }
    pub fn release(&mut self, basis: &Snapshot) -> Response<Snapshot> {
        self.state(Request::Release(self.epoch(basis)?))
    }
    pub fn reclaim(&mut self, basis: &Snapshot) -> Response<Snapshot> {
        self.state(Request::Reclaim(self.epoch(basis)?))
    }
    pub fn configure(&mut self, basis: &Snapshot, settings: Settings) -> Response<Snapshot> {
        let epoch = self.epoch(basis)?.epoch;
        self.state(Request::Configure(Change {
            epoch,
            revision: basis.revision,
            rate_hz: settings.rate_hz,
            samples_per_channel: settings.samples_per_channel,
        }))
    }

    pub fn latest(&mut self) -> Response<Capture> {
        self.read(None, false)
    }
    pub fn exact(&mut self, id: CaptureId) -> Response<Capture> {
        if self.identity().capture_id(id.number) != id {
            return Err(SharedError::Rejected(Rejection::Foreign));
        }
        self.read(Some(id.number), false)
    }

    /// Opt into live estimates only on device sessions. `None` selects latest.
    pub fn display(&mut self, id: Option<CaptureId>) -> Response<Capture> {
        if id.is_some_and(|id| self.identity().capture_id(id.number) != id) {
            return Err(SharedError::Rejected(Rejection::Foreign));
        }
        self.read(
            id.map(|id| id.number),
            self.identity().source == crate::Source::Device,
        )
    }

    fn read(&mut self, number: Option<u64>, display: bool) -> Response<Capture> {
        let request = match (number, display) {
            (None, false) => Request::Latest(Empty {}),
            (Some(number), false) => Request::Exact(Exact { number }),
            (None, true) => Request::DisplayLatest(Empty {}),
            (Some(number), true) => Request::DisplayExact(Exact { number }),
        };
        let identity = self.identity();
        self.client
            .call(request, |reply, stream, end| match reply.outcome {
                Outcome::Capture(h)
                    if h.number != 0 && h.revision != 0 && number.is_none_or(|n| n == h.number) =>
                {
                    let frame = receive(stream, end, h.bytes)?;
                    if frame.metadata().id != identity.capture_id(h.number)
                        || (!display && h.scales.is_some())
                    {
                        return Err(Error::Malformed);
                    }
                    let scales = h.scales.map(|pair| {
                        pair.map(|[step, zero]| isds_acquisition::VoltageScale {
                            step_v: f64::from_bits(step),
                            at_zero_v: f64::from_bits(zero),
                        })
                    });
                    Ok(Ok(Capture {
                        revision: h.revision,
                        frame: if display {
                            isds_device::bind_display_scales(frame, scales)
                        } else {
                            frame
                        },
                    }))
                }
                Outcome::Rejected(r) => Ok(Err(SharedError::Rejected(r.reason))),
                _ => Err(Error::Malformed),
            })
            .map_err(SharedError::Transport)?
    }
}

fn receive(stream: &mut UnixStream, end: Instant, size: usize) -> Result<Frame> {
    if !(1..=MAX_BYTES).contains(&size) {
        return Err(Error::Malformed);
    }
    let mut bytes = vec![0; size];
    let mut offset = 0;
    while offset < size {
        local::ready(stream, PollFlags::IN, end)?;
        match stream.read(&mut bytes[offset..]) {
            Ok(0) => return Err(Error::Lost),
            Ok(n) => offset += n,
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => (),
            Err(e) => return Err(e.into()),
        }
    }
    isds_recording::single_frame(&bytes).map_err(|_| Error::Malformed)
}
