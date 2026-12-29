use crate::local::{Listener, Stream};
use crate::shared::{
    protocol::Payload,
    state::{Body, Connection, Hub, lock},
};
use crate::wire::{Dispatch, Input, Kind, encode, send};
use crate::{Error, Identity, Result, TIMEOUT, local};
#[cfg(unix)]
use rustix::event::{PollFd, PollFlags};
use std::io::ErrorKind;
use std::thread::{self, JoinHandle};
use std::time::Instant;

const LIMIT: usize = 8;

pub struct Server {
    wake: Option<Stream>,
    worker: Option<JoinHandle<Result<()>>>,
}

impl Server {
    pub fn start(listener: Listener, id: Identity, hub: Option<Hub>) -> Result<Self> {
        listener.set_nonblocking(true)?;
        let (wake, stop) = Stream::pair()?;
        let worker = thread::Builder::new()
            .name("isds-session".into())
            .spawn(move || {
                #[cfg(isds_qualification)]
                let _panic = crate::qualification::OnPanic("server panic");
                #[cfg(isds_offline_fixture)]
                if crate::qualification::fault("server-panic") {
                    panic!("injected server panic")
                }
                let result = serve(listener, stop, id, hub.as_ref());
                #[cfg(isds_qualification)]
                if result.is_err() {
                    crate::qualification::owner().fail("server failed");
                }
                if let Some(hub) = hub {
                    lock(&hub).stop();
                }
                result
            })?;
        Ok(Self {
            wake: Some(wake),
            worker: Some(worker),
        })
    }

    pub fn stop(&mut self) -> Result<()> {
        #[cfg(isds_qualification)]
        if self.wake.is_some() {
            crate::qualification::owner().closing();
        }
        self.wake.take();
        match self.worker.take() {
            Some(worker) => worker.join().map_err(|_| Error::Io)?,
            None => Ok(()),
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

struct Peer {
    stream: Stream,
    attached: bool,
    input: Input,
    output: Vec<u8>,
    connection: Option<Connection>,
    body: Option<Body>,
    sent: usize,
    terminal: bool,
    deadline: Option<Instant>,
}

impl Peer {
    fn new(stream: Stream, hub: Option<&Hub>) -> Result<Self> {
        stream.set_nonblocking(true)?;
        local::verify(&stream)?;
        #[cfg(isds_qualification)]
        crate::qualification::verify(&stream, true)?;
        #[cfg(all(test, unix))]
        crate::tests::load::constrain(&stream);
        Ok(Self {
            stream,
            attached: false,
            input: Input::default(),
            output: Vec::new(),
            connection: hub.cloned().map(Connection::new),
            body: None,
            sent: 0,
            terminal: false,
            deadline: Some(Instant::now() + TIMEOUT),
        })
    }

    #[cfg(unix)]
    fn poll(&self) -> PollFd<'_> {
        let events = if self.output.is_empty() && self.body.is_none() {
            PollFlags::IN
        } else {
            PollFlags::OUT
        };
        PollFd::new(&self.stream, events)
    }

    fn queue(&mut self, id: Identity, response: Result<Kind>) -> Result<()> {
        self.input = Input::default();
        self.output = encode(id, response)?;
        self.sent = 0;
        self.terminal = matches!(response, Err(_) | Ok(Kind::Ending));
        if self.attached || self.terminal {
            self.deadline = Some(Instant::now() + TIMEOUT);
        }
        Ok(())
    }

    fn respond(&mut self, id: Identity, request: Result<Dispatch>) -> Result<()> {
        let result = match request {
            Ok(Dispatch::Base(kind)) => return self.queue(id, Ok(kind)),
            Ok(Dispatch::Shared(request)) => self
                .connection
                .as_mut()
                .ok_or(Error::Incompatible)
                .and_then(|c| c.handle(request)),
            Err(error) => Err(error),
        };
        match result {
            Err(error) => self.queue(id, Err(error)),
            Ok((reply, body)) => {
                self.input = Input::default();
                self.output = crate::wire::shared(id, Payload::Reply(reply))?;
                self.body = body;
                self.sent = 0;
                self.deadline = Some(Instant::now() + TIMEOUT);
                Ok(())
            }
        }
    }

    // Spend at most one read or write per peer per turn.
    fn advance(&mut self, id: Identity, ready: bool, stopping: bool) -> Result<()> {
        if self.deadline.is_some_and(|end| Instant::now() >= end) {
            #[cfg(all(test, unix))]
            crate::tests::load::expired(!self.output.is_empty() || self.body.is_some());
            return Err(Error::Timeout);
        }
        if stopping && self.output.is_empty() && self.body.is_none() {
            if !self.attached {
                return Err(Error::Ending);
            }
            return self.queue(id, Ok(Kind::Ending));
        }
        if !ready {
            return Ok(());
        }
        if !self.output.is_empty() || self.body.is_some() {
            let header = !self.output.is_empty();
            let bytes = if header {
                &self.output[..]
            } else {
                self.body.as_deref().ok_or(Error::Io)?
            };
            if send(&mut self.stream, bytes, &mut self.sent)? {
                if self.terminal {
                    return Err(Error::Ending);
                }
                self.attached = true;
                self.output.clear();
                self.sent = 0;
                if header && self.body.is_some() {
                    return Ok(());
                }
                self.body = None;
                self.deadline = None;
                if stopping {
                    self.queue(id, Ok(Kind::Ending))?;
                }
            }
        } else {
            self.deadline
                .get_or_insert_with(|| Instant::now() + TIMEOUT);
            let response = match self.input.step(&mut self.stream) {
                Ok(None) => return Ok(()),
                Ok(Some(())) => self.input.request(id, self.attached),
                Err(Error::Malformed) => Err(Error::Malformed),
                Err(error) => return Err(error),
            };
            self.respond(id, response)?;
        }
        Ok(())
    }
}

fn serve(listener: Listener, stop: Stream, id: Identity, hub: Option<&Hub>) -> Result<()> {
    let mut peers = Vec::<Peer>::with_capacity(LIMIT);
    let mut drain = None;
    loop {
        #[cfg(unix)]
        let active = {
            let mut fds: Vec<_> = peers.iter().map(Peer::poll).collect();
            if drain.is_none() {
                fds.push(PollFd::new(&stop, PollFlags::IN));
                fds.push(PollFd::new(&listener, PollFlags::IN));
            }
            let until = peers.iter().filter_map(|p| p.deadline).chain(drain).min();
            local::wait(&mut fds, until)?;
            let mut active = [false; LIMIT + 2];
            for (slot, fd) in active.iter_mut().zip(fds) {
                *slot = !fd.revents().is_empty();
            }
            active
        };
        #[cfg(windows)]
        let active = {
            // Named pipes use PIPE_NOWAIT. A turn never blocks on an individual peer.
            thread::sleep(std::time::Duration::from_millis(1));
            let mut active = [true; LIMIT + 2];
            for (slot, peer) in active.iter_mut().zip(&peers) {
                // Starting a partial-input deadline for an idle peer would
                // disconnect observers after two seconds without a request.
                *slot = !peer.output.is_empty()
                    || peer.body.is_some()
                    || local::readable(&peer.stream, Some(Instant::now())).unwrap_or(true);
            }
            active[peers.len()] = drain.is_none() && stop.closed();
            active
        };
        let count = peers.len();
        if active[count] {
            if let Some(hub) = hub {
                lock(hub).stop();
            }
            drain = Some(Instant::now() + TIMEOUT);
        }
        let mut events = active.into_iter();
        peers.retain_mut(|peer| {
            let kept = peer
                .advance(id, events.next().unwrap_or(false), drain.is_some())
                .is_ok();
            #[cfg(isds_qualification)]
            if !kept && drain.is_none() {
                crate::qualification::owner().fail("owner lost");
            }
            kept
        });
        if let Some(end) = drain {
            if peers.is_empty() || Instant::now() >= end {
                #[cfg(all(test, unix))]
                if std::env::var("MODE").as_deref() == Ok("live-transport-conflict") {
                    return Err(Error::Io);
                }
                return Ok(());
            }
        } else if active[count + 1] {
            match listener.accept() {
                Ok((stream, _)) if peers.len() < LIMIT => {
                    if let Ok(peer) = Peer::new(stream, hub) {
                        peers.push(peer);
                        #[cfg(all(test, unix))]
                        crate::tests::load::admitted(peers.len());
                    } else {
                        #[cfg(isds_qualification)]
                        crate::qualification::owner().fail("peer rejected");
                    }
                }
                Ok(_) => (),
                Err(e)
                    if matches!(
                        e.kind(),
                        ErrorKind::WouldBlock
                            | ErrorKind::Interrupted
                            | ErrorKind::ConnectionAborted
                    ) => {}
                Err(e) => return Err(e.into()),
            }
        }
    }
}
