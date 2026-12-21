use crate::shared::protocol::{Envelope, Payload, Reply, Request};
use crate::{Error, Identity, Result, Source, TIMEOUT, local};
use rustix::event::PollFlags;
use serde::{Deserialize, Serialize};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

const MAX: usize = 65536;

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Hello,
    Ready,
    Status,
    Ending,
    Failure,
    Shared,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
    version: u32,
    #[serde(deserialize_with = "crate::json::string_enum")]
    source: Source,
    instance: String,
    #[serde(deserialize_with = "crate::json::string_enum")]
    kind: Kind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "error_code"
    )]
    error: Option<Error>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "extension"
    )]
    shared: Option<Envelope>,
}

fn extension<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<Envelope>, D::Error> {
    crate::json::object(d).map(Some)
}
fn error_code<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<Error>, D::Error> {
    crate::json::string_enum(d).map(Some)
}

pub(crate) fn encode(id: Identity, kind: Result<Kind>) -> Result<Vec<u8>> {
    packet(id, kind, None)
}

pub(crate) fn shared(id: Identity, payload: Payload) -> Result<Vec<u8>> {
    packet(id, Ok(Kind::Shared), Some(Envelope { api: 1, payload }))
}

fn packet(id: Identity, kind: Result<Kind>, shared: Option<Envelope>) -> Result<Vec<u8>> {
    let mut frame = vec![0; 4];
    serde_json::to_writer(
        &mut frame,
        &Message {
            version: 1,
            source: id.source,
            instance: format!("{:016x}", id.instance),
            kind: kind.unwrap_or(Kind::Failure),
            error: kind.err(),
            shared,
        },
    )
    .map_err(|_| Error::Io)?;
    let size = frame.len() - 4;
    if size > MAX {
        return Err(Error::Malformed);
    }
    frame[..4].copy_from_slice(&(size as u32).to_be_bytes());
    Ok(frame)
}

#[derive(Default)]
pub(crate) struct Input {
    header: [u8; 4],
    body: Vec<u8>,
    offset: usize,
}

impl Input {
    /// One nonblocking read per call. Allocate only after the full header.
    pub fn step(&mut self, stream: &mut UnixStream) -> Result<Option<()>> {
        let header = self.body.is_empty();
        let remaining = if header {
            &mut self.header[self.offset..]
        } else {
            &mut self.body[self.offset..]
        };
        match stream.read(remaining) {
            Ok(0) => return Err(Error::Lost),
            Ok(count) => self.offset += count,
            Err(e) if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) => {
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
        }
        if header && self.offset == 4 {
            let size = u32::from_be_bytes(self.header) as usize;
            if !(1..=MAX).contains(&size) {
                return Err(Error::Malformed);
            }
            self.body.resize(size, 0);
            self.offset = 0;
        } else if !header && self.offset == self.body.len() {
            return Ok(Some(()));
        }
        Ok(None)
    }

    fn decode(&self, id: Identity) -> Result<Message> {
        // Serde structs also accept positional arrays; v1 requires named fields.
        if !self.body.trim_ascii_start().starts_with(b"{") {
            return Err(Error::Malformed);
        }
        let message: Message = serde_json::from_slice(&self.body).map_err(|_| Error::Malformed)?;
        if message.version != 1
            || message.source != id.source
            || message.instance != format!("{:016x}", id.instance)
        {
            return Err(Error::Incompatible);
        }
        if (message.kind == Kind::Failure) != message.error.is_some()
            || (message.kind == Kind::Shared) != message.shared.is_some()
        {
            return Err(Error::Malformed);
        }
        if message.shared.as_ref().is_some_and(|e| e.api != 1) {
            return Err(Error::Incompatible);
        }
        Ok(message)
    }

    pub fn request(&self, id: Identity, attached: bool) -> Result<Dispatch> {
        let message = self.decode(id)?;
        match (attached, message.kind, message.shared.map(|e| e.payload)) {
            (false, Kind::Hello, None) => Ok(Dispatch::Base(Kind::Ready)),
            (true, Kind::Status, None) => Ok(Dispatch::Base(Kind::Status)),
            (true, Kind::Shared, Some(Payload::Request(request))) => Ok(Dispatch::Shared(request)),
            _ => Err(Error::Malformed),
        }
    }
}

pub(crate) enum Dispatch {
    Base(Kind),
    Shared(Request),
}

pub(crate) fn send(stream: &mut UnixStream, frame: &[u8], sent: &mut usize) -> Result<bool> {
    match stream.write(&frame[*sent..]) {
        Ok(0) => return Err(Error::Lost),
        Ok(count) => *sent += count,
        Err(e) if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) => (),
        Err(e) => return Err(e.into()),
    }
    Ok(*sent == frame.len())
}

pub struct Client {
    stream: Option<UnixStream>,
    identity: Identity,
}

impl Client {
    pub(crate) fn hello(stream: UnixStream, identity: Identity, end: Instant) -> Result<Self> {
        let mut client = Self {
            stream: Some(stream),
            identity,
        };
        client.exchange(Kind::Hello, Kind::Ready, end)?;
        Ok(client)
    }

    pub fn identity(&self) -> Identity {
        self.identity
    }

    pub fn status(&mut self) -> Result<Identity> {
        // Read any pending terminal event before writing to a closed owner.
        if self.wait_for_end(Duration::ZERO)? {
            return Err(Error::Ending);
        }
        self.exchange(Kind::Status, Kind::Status, Instant::now() + TIMEOUT)?;
        Ok(self.identity)
    }

    /// Returns false on idle expiry. Once a message begins it has two seconds to finish.
    pub fn wait_for_end(&mut self, idle: Duration) -> Result<bool> {
        use rustix::event::PollFd;
        let mut fds = [PollFd::new(
            self.stream.as_ref().ok_or(Error::Lost)?,
            PollFlags::IN,
        )];
        local::wait(&mut fds, Instant::now().checked_add(idle))?;
        if fds[0].revents().is_empty() {
            return Ok(false);
        }
        let result = self.receive(Kind::Ending, Instant::now() + TIMEOUT);
        self.stream.take();
        result.map(|_| true)
    }

    fn exchange(&mut self, request: Kind, expected: Kind, end: Instant) -> Result<()> {
        let frame = encode(self.identity, Ok(request))?;
        self.transact(frame, end, |client| client.receive(expected, end))
    }

    pub(crate) fn call<T>(
        &mut self,
        request: Request,
        read: impl FnOnce(Reply, &mut UnixStream, Instant) -> Result<T>,
    ) -> Result<T> {
        let end = Instant::now() + TIMEOUT;
        if self.wait_for_end(Duration::ZERO)? {
            return Err(Error::Ending);
        }
        let op = request.op();
        let frame = shared(self.identity, Payload::Request(request))?;
        self.transact(frame, end, |client| {
            let message = client.message(Kind::Shared, end)?;
            match message.shared.map(|e| e.payload) {
                Some(Payload::Reply(reply)) if reply.op == op => {
                    read(reply, client.stream.as_mut().ok_or(Error::Lost)?, end)
                }
                _ => Err(Error::Malformed),
            }
        })
    }

    fn transact<T>(
        &mut self,
        frame: Vec<u8>,
        end: Instant,
        receive: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let mut sent = 0;
        let result = (|| {
            loop {
                let stream = self.stream.as_mut().ok_or(Error::Lost)?;
                local::ready(stream, PollFlags::OUT, end)?;
                if send(stream, &frame, &mut sent)? {
                    break;
                }
            }
            receive(self)
        })();
        if result.is_err() {
            self.stream.take();
        }
        result
    }

    fn receive(&mut self, expected: Kind, end: Instant) -> Result<()> {
        self.message(expected, end).map(|_| ())
    }

    fn message(&mut self, expected: Kind, end: Instant) -> Result<Message> {
        let mut input = Input::default();
        loop {
            let stream = self.stream.as_mut().ok_or(Error::Lost)?;
            local::ready(stream, PollFlags::IN, end)?;
            if input.step(stream)?.is_some() {
                break;
            }
        }
        let message = input.decode(self.identity)?;
        if let Some(error) = message.error {
            return Err(error);
        }
        if message.kind == expected {
            Ok(message)
        } else if message.kind == Kind::Ending {
            Err(Error::Ending)
        } else {
            Err(Error::Malformed)
        }
    }
}
