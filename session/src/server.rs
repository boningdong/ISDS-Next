use crate::wire::{Input, Kind, encode, send};
use crate::{Error, Identity, Result, TIMEOUT, local};
use rustix::event::{PollFd, PollFlags};
use std::io::ErrorKind;
use std::os::unix::net::{UnixListener, UnixStream};
use std::thread::{self, JoinHandle};
use std::time::Instant;

const LIMIT: usize = 8;

pub struct Server {
    wake: Option<UnixStream>,
    worker: Option<JoinHandle<Result<()>>>,
}

impl Server {
    pub fn start(listener: UnixListener, id: Identity) -> Result<Self> {
        listener.set_nonblocking(true)?;
        let (wake, stop) = UnixStream::pair()?;
        let worker = thread::Builder::new()
            .name("isds-session".into())
            .spawn(move || serve(listener, stop, id))?;
        Ok(Self {
            wake: Some(wake),
            worker: Some(worker),
        })
    }

    pub fn stop(&mut self) -> Result<()> {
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
    stream: UnixStream,
    attached: bool,
    input: Input,
    output: Vec<u8>,
    sent: usize,
    terminal: bool,
    deadline: Option<Instant>,
}

impl Peer {
    fn new(stream: UnixStream) -> Result<Self> {
        stream.set_nonblocking(true)?;
        local::verify(&stream)?;
        #[cfg(test)]
        crate::tests::load::constrain(&stream);
        Ok(Self {
            stream,
            attached: false,
            input: Input::default(),
            output: Vec::new(),
            sent: 0,
            terminal: false,
            deadline: Some(Instant::now() + TIMEOUT),
        })
    }

    fn poll(&self) -> PollFd<'_> {
        let events = if self.output.is_empty() {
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

    // Spend at most one read or write per peer per turn.
    fn advance(&mut self, id: Identity, ready: bool, stopping: bool) -> Result<()> {
        if self.deadline.is_some_and(|end| Instant::now() >= end) {
            #[cfg(test)]
            crate::tests::load::expired(!self.output.is_empty());
            return Err(Error::Timeout);
        }
        if stopping && self.output.is_empty() {
            if !self.attached {
                return Err(Error::Ending);
            }
            return self.queue(id, Ok(Kind::Ending));
        }
        if !ready {
            return Ok(());
        }
        if !self.output.is_empty() {
            if send(&mut self.stream, &self.output, &mut self.sent)? {
                if self.terminal {
                    return Err(Error::Ending);
                }
                self.attached = true;
                self.output.clear();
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
            self.queue(id, response)?;
        }
        Ok(())
    }
}

fn serve(listener: UnixListener, stop: UnixStream, id: Identity) -> Result<()> {
    let mut peers = Vec::<Peer>::with_capacity(LIMIT);
    let mut drain = None;
    loop {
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
        let count = peers.len();
        if active[count] {
            drain = Some(Instant::now() + TIMEOUT);
        }
        let mut events = active.into_iter();
        peers.retain_mut(|peer| {
            peer.advance(id, events.next().unwrap_or(false), drain.is_some())
                .is_ok()
        });
        if let Some(end) = drain {
            if peers.is_empty() || Instant::now() >= end {
                return Ok(());
            }
        } else if active[count + 1] {
            match listener.accept() {
                Ok((stream, _)) if peers.len() < LIMIT => {
                    if let Ok(peer) = Peer::new(stream) {
                        peers.push(peer);
                        #[cfg(test)]
                        crate::tests::load::admitted(peers.len());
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
