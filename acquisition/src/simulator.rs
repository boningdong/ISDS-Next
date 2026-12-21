use crate::{
    Boundary, Capabilities, CaptureId, Channel, Continuity, Frame, Metadata, Origin, Samples,
    Settings, Source, SourceError,
};

/// Ideal 2.5 kHz PWM and its RC-filtered output. No host clock or worker.
pub struct Simulator {
    session: u64,
    completed: u64,
    settings: Option<Settings>,
    next_index: u64,
}

impl Simulator {
    pub fn profile() -> Capabilities<'static> {
        Capabilities {
            channels: &[1, 2],
            rates_hz: &[1_000_000, 4_000_000, 8_000_000, 16_000_000, 48_000_000],
            max_samples_per_channel: 65_536,
        }
    }

    /// Give each independent source instance a unique session identifier.
    pub fn new(session: u64) -> Self {
        Self {
            session,
            completed: 0,
            settings: None,
            next_index: 0,
        }
    }
}

impl Source for Simulator {
    fn capabilities(&self) -> Capabilities<'_> {
        Self::profile()
    }

    fn start(&mut self, settings: Settings) -> Result<(), SourceError> {
        if self.settings.is_some() {
            return Err(SourceError::AlreadyRunning);
        }
        self.capabilities().validate(settings)?;
        self.next_index = 0;
        self.settings = Some(settings);
        Ok(())
    }

    fn configure(&mut self, settings: Settings) -> Result<(), SourceError> {
        let current = self.settings.ok_or(SourceError::Stopped)?;
        self.capabilities().validate(settings)?;
        if current.rate_hz != settings.rate_hz {
            self.next_index = 0;
        }
        self.settings = Some(settings);
        Ok(())
    }

    fn pull(&mut self) -> Result<Frame, SourceError> {
        let settings = self.settings.ok_or(SourceError::Stopped)?;
        let number = self
            .completed
            .checked_add(1)
            .ok_or(SourceError::CounterExhausted)?;
        let end = self
            .next_index
            .checked_add(settings.samples_per_channel as u64)
            .ok_or(SourceError::CounterExhausted)?;
        let preceding = match (self.completed, self.next_index) {
            (0, _) => Boundary::First,
            (_, 0) => Boundary::Discontinuity,
            _ => Boundary::Continuous,
        };
        let metadata = Metadata {
            id: CaptureId {
                origin: Origin::Simulated,
                session: self.session,
                number,
            },
            requested: settings,
            applied: Some(settings),
            first_index: Some(self.next_index),
            host_elapsed: None,
            preceding,
            within: Continuity::Continuous,
        };
        let frame = Frame::new(metadata, signals(settings, self.next_index))
            .map_err(SourceError::InvalidFrame)?;
        self.completed = number;
        self.next_index = end;
        Ok(frame)
    }

    fn stop(&mut self) -> Result<(), SourceError> {
        self.settings.take().ok_or(SourceError::Stopped)?;
        Ok(())
    }
}

fn signals(settings: Settings, start: u64) -> Vec<Channel> {
    const HIGH: f64 = 3.3;
    const TAU_US: f64 = 135.;
    // Steady state: the end of the discharge is also the next starting voltage.
    let peak = HIGH * (1. - (-160. / TAU_US).exp()) / (1. - (-400. / TAU_US).exp());
    let low = peak * (-240. / TAU_US).exp();
    // Every supported rate is an integer number of samples per microsecond.
    let per_us = u64::from(settings.rate_hz / 1_000_000);
    let period = 400 * per_us;
    let mut pwm = Vec::with_capacity(settings.samples_per_channel);
    let mut rc = Vec::with_capacity(settings.samples_per_channel);
    for offset in 0..settings.samples_per_channel {
        let phase = (start + offset as u64) % period;
        let us = phase as f64 / per_us as f64;
        if phase < 160 * per_us {
            pwm.push(HIGH);
            // Preserve the exact trough for strict trigger comparisons.
            rc.push(if phase == 0 {
                low
            } else {
                HIGH - (HIGH - low) * (-us / TAU_US).exp()
            });
        } else {
            pwm.push(0.);
            rc.push(peak * (-(us - 160.) / TAU_US).exp());
        }
    }
    let channel = |id, label: &str, values| Channel {
        id,
        label: label.into(),
        requested: None,
        applied: None,
        samples: Samples::Volts(values),
    };
    vec![channel(1, "PWM input", pwm), channel(2, "RC output", rc)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exhausted_counters_reject_pull_atomically() {
        let mut sim = Simulator::new(7);
        sim.start(Settings {
            rate_hz: 1_000_000,
            samples_per_channel: 2,
        })
        .unwrap();
        for (number, index) in [(u64::MAX, 0), (3, u64::MAX - 1)] {
            sim.completed = number;
            sim.next_index = index;
            assert_eq!(sim.pull(), Err(SourceError::CounterExhausted));
            assert_eq!((sim.completed, sim.next_index), (number, index));
        }
    }
}
