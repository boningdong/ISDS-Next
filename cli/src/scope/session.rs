use super::{Failure, SharedClient, View};
use crate::record::healthy;
use isds_acquisition::Delivery;
use isds_session::{Rejection, SharedError, Snapshot};

#[derive(Default, Debug)]
pub(super) struct Counts {
    pub last: u64,
    pub deliveries: u64,
    pub skipped: u64,
}

pub(super) struct Live {
    pub client: SharedClient,
    pub counts: Counts,
}

impl Live {
    pub fn new(client: SharedClient) -> Self {
        Self {
            client,
            counts: Counts::default(),
        }
    }
    pub fn health(&mut self) -> Result<(), Failure> {
        healthy(self.client.inspect()?.fault)
    }

    fn change(
        &mut self,
        v: &mut View,
        result: Result<Snapshot, SharedError>,
    ) -> Result<(), Failure> {
        let state = match result {
            Ok(state) => {
                v.notice = None;
                state
            }
            Err(SharedError::Rejected(reason)) => {
                v.notice = Some(Failure::from(SharedError::Rejected(reason)).code);
                self.client.inspect()?
            }
            Err(e) => return Err(e.into()),
        };
        v.settings = state.settings();
        v.update_session(state);
        Ok(())
    }
    pub fn reclaim(&mut self, v: &mut View) -> Result<(), Failure> {
        if let Some(state) = &v.session
            && state.controller != 0
        {
            let result = self.client.reclaim(state);
            #[cfg(test)]
            eprintln!("operator reclaim {result:?}");
            self.change(v, result)?;
        }
        Ok(())
    }
    pub fn refresh(&mut self, v: &mut View) -> Result<(), Failure> {
        if let Some(state) = &v.session
            && v.rate_available()
            && !v.held
            && state.settings() != v.settings
        {
            // Submit the original painted basis once, never rebase a draft on a new inspection.
            let result = self.client.configure(state, v.settings);
            self.change(v, result)?;
        }
        let state = self.client.inspect()?;
        healthy(state.fault)?;
        if v.session.is_none() {
            if state.capabilities.channels != super::CHANNELS {
                return Err(Failure::unsupported());
            }
            v.rates.clone_from(&state.capabilities.rates_hz);
        }
        let latest = state.latest;
        let revision = state.revision;
        v.update_session(state);
        let capture = if v.library.recording() {
            let Some(c) = v.library.take_capture() else {
                return Ok(());
            };
            c
        } else if latest > self.counts.last {
            match self.client.display(None) {
                Ok(c) => c,
                Err(SharedError::Rejected(Rejection::Unavailable)) => return Ok(()),
                Err(SharedError::Transport(isds_session::Error::Malformed)) if v.device => {
                    return Err(Failure::new(
                        "session_incompatible",
                        "Invalid device display response; check session host version",
                    ));
                }
                Err(e) => return Err(e.into()),
            }
        } else {
            return Ok(());
        };
        let number = capture.frame.metadata().id.number;
        if number <= self.counts.last {
            return Ok(());
        }
        let skipped = number - self.counts.last - 1;
        self.counts.last = number;
        self.counts.skipped += skipped;
        self.counts.deliveries += 1;
        // The worker can finish an old pull after acceptance, and a newer
        // revision can race inspection. Never trigger or relabel either.
        if v.player.is_none() && capture.revision == revision {
            v.deliver(Delivery {
                frame: capture.frame,
                skipped,
            })?;
        }
        Ok(())
    }
}
