use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Simulated,
    Device,
}

/// The caller assigns distinct sessions per source instance and increasing
/// capture numbers within a session, including across restarts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptureId {
    pub origin: Origin,
    pub session: u64,
    pub number: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub rate_hz: u32,
    pub samples_per_channel: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Boundary {
    First,
    Continuous,
    Discontinuity,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Continuity {
    Continuous,
    /// Strictly increasing indices of the first samples after internal gaps.
    Breaks(Vec<usize>),
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Metadata {
    pub id: CaptureId,
    pub requested: Settings,
    /// None when the sampling clock or settings have not been confirmed.
    pub applied: Option<Settings>,
    /// Index in the current time segment, unrelated to host elapsed time.
    pub first_index: Option<u64>,
    pub host_elapsed: Option<Duration>,
    pub preceding: Boundary,
    pub within: Continuity,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Samples {
    AdcCodes(Vec<u8>),
    Volts(Vec<f64>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputSettings {
    pub gain: String,
    pub coupling: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    pub id: u8,
    pub label: String,
    pub requested: Option<InputSettings>,
    pub applied: Option<InputSettings>,
    pub samples: Samples,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameError {
    Empty,
    InvalidRate,
    InvalidChannel,
    LengthMismatch,
    NonfiniteVoltage,
    InvalidBreaks,
    Overflow,
}

/// Live-only connector estimates in channel order. Never an applied setting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoltageScale {
    pub step_v: f64,
    pub at_zero_v: f64,
}

impl VoltageScale {
    pub fn connector_v(self, code: u8) -> f64 {
        self.at_zero_v + self.step_v * f64::from(code)
    }
}

#[derive(Debug, PartialEq)]
pub struct Frame {
    metadata: Metadata,
    channels: Vec<Channel>,
    scales: Option<[VoltageScale; 2]>,
}

impl Frame {
    pub fn new(metadata: Metadata, channels: Vec<Channel>) -> Result<Self, FrameError> {
        let settings = metadata.applied.unwrap_or(metadata.requested);
        let count = settings.samples_per_channel;
        if channels.is_empty() || count == 0 || metadata.requested.samples_per_channel == 0 {
            return Err(FrameError::Empty);
        }
        if settings.rate_hz == 0 || metadata.requested.rate_hz == 0 {
            return Err(FrameError::InvalidRate);
        }
        count
            .checked_mul(channels.len())
            .ok_or(FrameError::Overflow)?;
        if let Some(first) = metadata.first_index {
            first
                .checked_add((count - 1) as u64)
                .ok_or(FrameError::Overflow)?;
        }
        if let Continuity::Breaks(indices) = &metadata.within {
            let mut previous = 0;
            if indices.is_empty() {
                return Err(FrameError::InvalidBreaks);
            }
            for &index in indices {
                if index <= previous || index >= count {
                    return Err(FrameError::InvalidBreaks);
                }
                previous = index;
            }
        }
        let mut seen = [false; 256];
        for channel in &channels {
            if channel.id == 0 || seen[channel.id as usize] {
                return Err(FrameError::InvalidChannel);
            }
            seen[channel.id as usize] = true;
            let length = match &channel.samples {
                Samples::AdcCodes(values) => values.len(),
                Samples::Volts(values) => {
                    if values.iter().any(|v| !v.is_finite()) {
                        return Err(FrameError::NonfiniteVoltage);
                    }
                    values.len()
                }
            };
            if length != count {
                return Err(FrameError::LengthMismatch);
            }
        }
        Ok(Self {
            metadata,
            channels,
            scales: None,
        })
    }

    pub fn scales(&self) -> Option<[VoltageScale; 2]> {
        self.scales
    }

    /// A missing or unusable estimate leaves the entire capture in ADC units.
    pub fn with_scales(mut self, scales: Option<[VoltageScale; 2]>) -> Self {
        self.scales = scales.filter(|pair| {
            self.metadata.id.origin == Origin::Device
                && self.metadata.applied.is_none()
                && self.channels.len() == pair.len()
                && self.channels.iter().enumerate().all(|(i, c)| {
                    c.id as usize == i + 1
                        && c.applied.is_none()
                        && c.requested.is_some()
                        && matches!(c.samples, Samples::AdcCodes(_))
                })
                && pair.iter().all(|s| {
                    s.step_v > 0.
                        && (-100.0..0.).contains(&s.at_zero_v)
                        && s.connector_v(255) > 0.
                        && s.connector_v(255) <= 100.
                })
        });
        self
    }

    pub fn metadata(&self) -> &Metadata {
        &self.metadata
    }

    pub fn channels(&self) -> &[Channel] {
        &self.channels
    }

    /// Exact seconds as (sample intervals, samples per second), only for
    /// ordered, in-frame endpoints on the same confirmed continuous span.
    pub fn elapsed_seconds(&self, from: usize, to: usize) -> Option<(usize, u32)> {
        let settings = self.metadata.applied?;
        if from > to || to >= settings.samples_per_channel {
            return None;
        }
        match &self.metadata.within {
            Continuity::Unknown => return None,
            Continuity::Breaks(b) if b.iter().any(|&i| from < i && i <= to) => return None,
            _ => {}
        }
        Some((to - from, settings.rate_hz))
    }
}
