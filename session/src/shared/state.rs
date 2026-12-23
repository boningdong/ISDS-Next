use super::protocol::*;
use crate::{Error, Result};
use isds_acquisition::Settings;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) mod metrics {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    pub static HIGH_COUNT: AtomicUsize = AtomicUsize::new(0);
    pub static HIGH_BYTES: AtomicUsize = AtomicUsize::new(0);

    pub fn retained(count: usize, bytes: usize) {
        HIGH_COUNT.fetch_max(count, SeqCst);
        HIGH_BYTES.fetch_max(bytes, SeqCst);
        assert!(count <= 32 && bytes <= 32 << 20);
    }
}
const LEASE: Duration = Duration::from_secs(30);
const COUNT: usize = 32;
const BUDGET: usize = 32 << 20;
pub(crate) const MAX_BYTES: usize = 2 << 20;

pub(crate) type Body = Arc<[u8]>;
pub(crate) type Hub = Arc<Mutex<State>>;
pub(crate) fn lock(hub: &Hub) -> MutexGuard<'_, State> {
    hub.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Copy)]
struct Peer {
    id: u64,
    role: Role,
}

struct Entry {
    scales: Option<[isds_acquisition::VoltageScale; 2]>,
    number: u64,
    revision: u64,
    body: Body,
}

pub(crate) struct State {
    snapshot: Snapshot,
    activity: Option<Instant>,
    last_peer: u64,
    frames: VecDeque<Entry>,
    bytes: usize,
    stopping: bool,
}

pub(crate) struct Connection {
    hub: Hub,
    peer: Option<Peer>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        if let Some(peer) = self.peer {
            let mut state = lock(&self.hub);
            if state.snapshot.controller == peer.id {
                state.revoke();
            }
        }
    }
}

impl Connection {
    pub fn new(hub: Hub) -> Self {
        Self { hub, peer: None }
    }

    pub fn handle(&mut self, request: Request) -> Result<(Reply, Option<Body>)> {
        self.dispatch(request, Instant::now)
    }

    fn dispatch(
        &mut self,
        request: Request,
        clock: impl FnOnce() -> Instant,
    ) -> Result<(Reply, Option<Body>)> {
        let mut state = lock(&self.hub);
        if state.stopping {
            return Err(Error::Ending);
        }
        let now = clock();
        state.expire(now);
        let op = request.op();
        let mut body = None;
        let result = match (self.peer, request) {
            (None, Request::Join(join)) => {
                state.last_peer = state.last_peer.checked_add(1).ok_or(Error::Io)?;
                let peer = Peer {
                    id: state.last_peer,
                    role: join.role,
                };
                self.peer = Some(peer);
                Ok(state.view(peer))
            }
            (None, _) | (Some(_), Request::Join(_)) => return Err(Error::Malformed),
            (_, Request::Latest(_) | Request::DisplayLatest(_)) => {
                state.read(state.snapshot.latest, &mut body, op == Op::DisplayLatest)
            }
            (_, Request::Exact(exact) | Request::DisplayExact(exact)) => {
                state.read(exact.number, &mut body, op == Op::DisplayExact)
            }
            (Some(peer), Request::Inspect(_)) => Ok(state.view(peer)),
            (Some(peer), change) => state.update(peer, change, now).map(|()| state.view(peer)),
        };
        let outcome = result.unwrap_or_else(|reason| Outcome::Rejected(Refusal { reason }));
        Ok((Reply { op, outcome }, body))
    }
}

impl State {
    pub(super) fn new(instance: u64, capabilities: Capabilities, settings: Settings) -> Hub {
        Arc::new(Mutex::new(Self {
            snapshot: Snapshot {
                instance,
                capabilities,
                peer: 0,
                controller: 0,
                epoch: 1,
                revision: 1,
                rate_hz: settings.rate_hz,
                samples_per_channel: settings.samples_per_channel,
                pending: false,
                oldest: 0,
                latest: 0,
                latest_revision: 0,
                fault: Fault::Running,
            },
            last_peer: 0,
            activity: None,
            frames: VecDeque::with_capacity(COUNT),
            bytes: 0,
            stopping: false,
        }))
    }

    fn view(&self, peer: Peer) -> Outcome {
        Outcome::State(Snapshot {
            peer: peer.id,
            ..self.snapshot.clone()
        })
    }

    fn expire(&mut self, now: Instant) {
        if self
            .activity
            .is_some_and(|last| now.duration_since(last) >= LEASE)
        {
            self.revoke();
        }
    }

    fn revoke(&mut self) {
        self.activity = None;
        self.snapshot.controller = 0;
        // Claims always reserve the following generation for revocation.
        self.snapshot.epoch = self.snapshot.epoch.saturating_add(1);
    }

    pub(crate) fn stop(&mut self) {
        if !self.stopping {
            self.stopping = true;
            self.revoke();
        }
    }

    pub(super) fn is_stopping(&self) -> bool {
        self.stopping
    }

    pub(super) fn fail(&mut self, fault: Fault) {
        self.snapshot.fault = fault;
        self.snapshot.pending = false;
        self.revoke();
    }

    fn update(
        &mut self,
        peer: Peer,
        request: Request,
        now: Instant,
    ) -> std::result::Result<(), Rejection> {
        use Rejection::*;
        let s = &mut self.snapshot;
        if s.fault != Fault::Running {
            return Err(Failed);
        }
        let epoch = match &request {
            Request::Configure(c) => c.epoch,
            Request::Claim(e) | Request::Release(e) | Request::Reclaim(e) => e.epoch,
            _ => return Err(Denied),
        };
        if epoch != s.epoch {
            return Err(StaleControl);
        }
        let holder = s.controller == peer.id;
        match request {
            Request::Claim(_) if peer.role == Role::Ai && s.controller == 0 => {
                s.epoch.checked_add(2).ok_or(Exhausted)?;
                s.epoch += 1;
                s.controller = peer.id;
                self.activity = Some(now);
            }
            Request::Release(_) if holder => self.revoke(),
            Request::Reclaim(_) if peer.role == Role::Operator && s.controller != 0 => {
                self.revoke()
            }
            Request::Configure(c)
                if holder || (s.controller == 0 && peer.role == Role::Operator) =>
            {
                if c.revision != s.revision {
                    return Err(StaleRevision);
                }
                if s.pending {
                    return Err(Pending);
                }
                if !s.capabilities.supports(Settings {
                    rate_hz: c.rate_hz,
                    samples_per_channel: c.samples_per_channel,
                }) {
                    return Err(UnsupportedSettings);
                }
                s.revision = s.revision.checked_add(1).ok_or(Exhausted)?;
                s.rate_hz = c.rate_hz;
                s.samples_per_channel = c.samples_per_channel;
                s.pending = true;
                if holder {
                    self.activity = Some(now);
                }
            }
            _ => return Err(Denied),
        }
        Ok(())
    }

    pub(super) fn begin_pull(&mut self) -> Option<(u64, Settings)> {
        if self.stopping {
            return None;
        }
        self.snapshot.pending = false;
        Some((self.snapshot.revision, self.snapshot.settings()))
    }

    pub(super) fn publish(
        &mut self,
        number: u64,
        revision: u64,
        body: Body,
        scales: Option<[isds_acquisition::VoltageScale; 2]>,
    ) {
        while self.frames.len() >= COUNT || self.bytes + body.len() > BUDGET {
            if let Some(old) = self.frames.pop_front() {
                self.bytes -= old.body.len();
            }
        }
        self.bytes += body.len();
        self.frames.push_back(Entry {
            scales,
            number,
            revision,
            body,
        });
        self.snapshot.latest = number;
        self.snapshot.latest_revision = revision;
        self.snapshot.oldest = self.frames.front().map_or(0, |f| f.number);
        #[cfg(test)]
        metrics::retained(self.frames.len(), self.bytes);
    }

    fn read(
        &self,
        number: u64,
        body: &mut Option<Body>,
        display: bool,
    ) -> std::result::Result<Outcome, Rejection> {
        if number == 0 && self.snapshot.fault != Fault::Running {
            return Err(Rejection::Failed);
        }
        if number == 0 {
            return Err(Rejection::Unavailable);
        }
        if number < self.snapshot.oldest {
            return Err(Rejection::Expired);
        }
        if let Some(frame) = self.frames.iter().find(|entry| entry.number == number) {
            *body = Some(frame.body.clone());
            return Ok(Outcome::Capture(Header {
                scales: frame
                    .scales
                    .filter(|_| display)
                    .map(|pair| pair.map(|s| [s.step_v.to_bits(), s.at_zero_v.to_bits()])),
                number,
                revision: frame.revision,
                bytes: frame.body.len(),
            }));
        }
        Err(if self.snapshot.fault == Fault::Running {
            Rejection::Unavailable
        } else {
            Rejection::Failed
        })
    }
}
