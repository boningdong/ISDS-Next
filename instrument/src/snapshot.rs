use crate::failure::Failure;
use isds_acquisition::{
    Continuity, Frame, Samples, Settings,
    trigger::{Config, Edge, Event, Mode, Trigger},
};
use isds_analysis::{Clipping, Measurement, measure};
pub const TRIGGER: Config = Config {
    mode: Mode::Auto,
    source: 1,
    edge: Edge::Rising,
    level_v: 1.65,
    hysteresis_v: 0.,
};
pub struct Snapshot {
    // Keep only the selected device projection; history owns the raw captures.
    projection: Option<Frame>,
    factors: [u8; 2],
    pub frame: Frame,
    pub settings: Settings,
    pub config: Config,
    pub event: Option<Event>,
    pub first: Option<usize>,
    pub readings: [Option<Measurement>; 2],
}

pub fn trigger_error(error: isds_acquisition::trigger::Error) -> Failure {
    Failure::new(
        "invalid_frame",
        format!("cannot trigger on this capture: {error:?}"),
    )
}

impl Snapshot {
    pub fn clear_projection(&mut self) {
        self.projection = None;
    }
    pub fn signal(&self) -> &Frame {
        self.projection.as_ref().unwrap_or(&self.frame)
    }
    pub fn estimated(&self) -> bool {
        self.projection.is_some()
    }

    pub fn project(&mut self, factors: [u8; 2]) {
        let Some(scales) = self.frame.scales() else {
            return;
        };
        let mut rails = [false; 2];
        let channels = self
            .frame
            .channels()
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let Samples::AdcCodes(codes) = &c.samples else {
                    unreachable!("scales require ADC channels")
                };
                rails[i] = codes.iter().any(|&v| v == 0 || v == 255);
                isds_acquisition::Channel {
                    id: c.id,
                    label: c.label.clone(),
                    requested: c.requested.clone(),
                    applied: None,
                    samples: Samples::Volts(
                        codes
                            .iter()
                            .map(|code| scales[i].connector_v(*code) * f64::from(factors[i]))
                            .collect(),
                    ),
                }
            })
            .collect();
        let signal = Frame::new(self.frame.metadata().clone(), channels)
            .expect("bounded conversion preserves sample counts");
        self.readings = std::array::from_fn(|i| {
            let mut m = isds_analysis::nominal_measure(
                &signal,
                i as u8 + 1,
                0..self.settings.samples_per_channel,
                Clipping::Unknown,
            )
            .ok()?;
            m.quality.rail_hit = rails[i];
            // One or two codes of idle-channel jitter can look like a fast pulse.
            if m.statistics.peak_to_peak < 2.5 * scales[i].step_v * f64::from(factors[i]) {
                m.pulse = Err(isds_analysis::PulseUnavailable::InsufficientEdges);
            }
            Some(m)
        });
        let source = usize::from(self.config.source - 1);
        self.config.level_v *= f64::from(factors[source]) / f64::from(self.factors[source]);
        if let Some(hit) = &mut self.event {
            hit.config = self.config;
        }
        self.factors = factors;
        self.projection = Some(signal);
    }

    pub fn device(
        frame: Frame,
        config: Config,
        factors: [u8; 2],
        detector: &Trigger,
    ) -> Result<Option<Self>, Failure> {
        if frame.scales().is_none() {
            return Ok(Some(Self::recorded(frame)));
        }
        let mut snap = Self {
            settings: frame.metadata().requested,
            frame,
            config,
            factors,
            projection: None,
            first: None,
            event: None,
            readings: [None, None],
        };
        snap.project(factors);
        let first = detector
            .estimate_in_frame(snap.signal(), 0)
            .map_err(trigger_error)?;
        if first.is_none() && config.mode != Mode::Auto {
            return Ok(None);
        }
        if let Some(hit) = first {
            snap.first = Some(hit.index);
            snap.event = detector
                .estimate_in_frame(
                    snap.signal(),
                    (snap.settings.samples_per_channel / 2).saturating_sub(1),
                )
                .map_err(trigger_error)?
                .or(Some(hit));
        }
        Ok(Some(snap))
    }

    pub fn indexed(&self) -> bool {
        self.signal()
            .channels()
            .iter()
            .any(|c| matches!(c.samples, Samples::AdcCodes(_)))
    }
    pub fn recorded(frame: Frame) -> Self {
        let meta = frame.metadata();
        let settings = meta.applied.unwrap_or(meta.requested);
        let readings = [1, 2].map(|id| {
            measure(
                &frame,
                id,
                0..settings.samples_per_channel,
                Clipping::Unknown,
            )
            .ok()
        });
        Self {
            projection: None,
            factors: [1; 2],
            frame,
            settings,
            config: TRIGGER,
            event: None,
            first: None,
            readings,
        }
    }
    pub fn samples(&self, lane: usize) -> &Samples {
        // Both live validation and the playback scan require the two channel IDs.
        &self
            .signal()
            .channels()
            .iter()
            .find(|c| usize::from(c.id) == lane + 1)
            .expect("validated channel")
            .samples
    }
    pub fn validate(frame: &Frame, expected: Settings) -> Result<(), Failure> {
        let meta = frame.metadata();
        if meta.applied != Some(expected)
            || meta.requested != expected
            || meta.within != Continuity::Continuous
            || frame.channels().len() != 2
            || !frame
                .channels()
                .iter()
                .enumerate()
                .all(|(i, c)| usize::from(c.id) == i + 1 && matches!(c.samples, Samples::Volts(_)))
        {
            return Err(Failure::new(
                "invalid_frame",
                "expected two continuous simulated voltage channels at the requested settings",
            ));
        }
        Ok(())
    }

    pub fn new(
        frame: Frame,
        config: Config,
        first: Option<Event>,
        detector: &Trigger,
    ) -> Result<Self, Failure> {
        let settings = frame.metadata().requested;
        // Prefer an edge with pre-trigger history without changing Single's decision.
        let event = match first {
            Some(hit) => detector
                .find_in_frame(&frame, (settings.samples_per_channel / 2).saturating_sub(1))
                .map_err(trigger_error)?
                .or(Some(hit)),
            None => None,
        };
        let read = |id| {
            measure(
                &frame,
                id,
                0..settings.samples_per_channel,
                Clipping::Unknown,
            )
            .map_err(|e| {
                Failure::new(
                    "measurement_failed",
                    format!("cannot measure CH{id}: {e:?}"),
                )
            })
        };
        let readings = [Some(read(1)?), Some(read(2)?)];
        Ok(Self {
            projection: None,
            factors: [1; 2],
            frame,
            settings,
            config,
            event,
            first: first.map(|hit| hit.index),
            readings,
        })
    }
}
