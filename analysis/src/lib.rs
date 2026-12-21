//! Measurements on one selected interval of an original acquisition frame.
//!
//! ```
//! use isds_acquisition::{Settings, Simulator, Source};
//! use isds_analysis::{measure, Clipping};
//! let mut source = Simulator::new(1);
//! source.start(Settings { rate_hz: 1_000_000, samples_per_channel: 1600 }).unwrap();
//! let frame = source.pull().unwrap();
//! let result = measure(&frame, 1, 0..1200, Clipping::Clear).unwrap();
//! assert_eq!(result.statistics.peak_to_peak, 3.3);
//! assert_eq!(result.pulse.unwrap().duty, 0.4);
//! ```
mod pulse;
pub use pulse::{Pulse, PulseUnavailable};

use isds_acquisition::{CaptureId, Continuity, Frame, Samples};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clipping {
    Unknown,
    Clear,
    Clipped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Volts,
    AdcCodes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeasurementError {
    MissingChannel,
    EmptyInterval,
    ReversedInterval,
    OutOfBounds,
    Gap,
    Clipped,
    NumericOverflow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quality {
    pub clipping: Clipping,
    /// A raw endpoint code signals possible saturation, not confirmed clipping.
    pub rail_hit: bool,
    pub continuity_unknown: bool,
    pub clock_unconfirmed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Statistics {
    pub unit: Unit,
    pub mean: f64,
    pub peak_to_peak: f64,
    /// Includes the DC component.
    pub rms: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Measurement {
    pub capture: CaptureId,
    pub channel: u8,
    pub interval: Range<usize>,
    pub quality: Quality,
    pub statistics: Statistics,
    /// Statistics remain available even if timing or complete cycles are missing.
    pub pulse: Result<Pulse, PulseUnavailable>,
}

/// Select by channel ID and half-open, frame-local sample indices.
/// Supply clipping evidence for this channel and interval only.
pub fn measure(
    frame: &Frame,
    channel: u8,
    interval: Range<usize>,
    clipping: Clipping,
) -> Result<Measurement, MeasurementError> {
    let samples = &frame
        .channels()
        .iter()
        .find(|c| c.id == channel)
        .ok_or(MeasurementError::MissingChannel)?
        .samples;
    let metadata = frame.metadata();
    let count = metadata
        .applied
        .unwrap_or(metadata.requested)
        .samples_per_channel;
    if interval.start > interval.end {
        return Err(MeasurementError::ReversedInterval);
    }
    if interval.end > count {
        return Err(MeasurementError::OutOfBounds);
    }
    if interval.is_empty() {
        return Err(MeasurementError::EmptyInterval);
    }
    if let Continuity::Breaks(breaks) = &metadata.within
        && breaks
            .iter()
            .any(|&i| interval.start < i && i < interval.end)
    {
        return Err(MeasurementError::Gap);
    }
    if clipping == Clipping::Clipped {
        return Err(MeasurementError::Clipped);
    }
    let (statistics, rail_hit, pulse) = match samples {
        Samples::AdcCodes(codes) => {
            let selected = &codes[interval.clone()];
            let rails = selected.iter().any(|&code| code == 0 || code == u8::MAX);
            let (stats, _) = statistics(selected, Unit::AdcCodes)?;
            (stats, rails, Err(PulseUnavailable::RawCodes))
        }
        Samples::Volts(volts) => {
            let selected = &volts[interval.clone()];
            let (stats, midpoint) = statistics(selected, Unit::Volts)?;
            let pulse = if metadata.within == Continuity::Unknown {
                Err(PulseUnavailable::UnknownContinuity)
            } else if let Some((_, rate)) = frame.elapsed_seconds(interval.start, interval.end - 1)
            {
                pulse::measure(selected, midpoint, rate)
            } else {
                Err(PulseUnavailable::UnconfirmedClock)
            };
            (stats, false, pulse)
        }
    };
    Ok(Measurement {
        capture: metadata.id,
        channel,
        interval,
        quality: Quality {
            clipping,
            rail_hit,
            continuity_unknown: metadata.within == Continuity::Unknown,
            clock_unconfirmed: metadata.applied.is_none(),
        },
        statistics,
        pulse,
    })
}

fn statistics<T: Copy + Into<f64>>(
    values: &[T],
    unit: Unit,
) -> Result<(Statistics, Option<f64>), MeasurementError> {
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    for &value in values {
        let x = value.into();
        min = min.min(x);
        max = max.max(x);
    }
    let peak_to_peak = max - min;
    if !peak_to_peak.is_finite() {
        return Err(MeasurementError::NumericOverflow);
    }
    // Normalize before squaring; all-zero input needs no scaling.
    let scale = min.abs().max(max.abs());
    let divisor = if scale == 0.0 { 1.0 } else { scale };
    let mut sum = 0.0;
    let mut squares = 0.0;
    for &value in values {
        let x = value.into() / divisor;
        sum += x;
        squares += x * x;
    }
    let count = values.len() as f64;
    let stats = Statistics {
        unit,
        mean: (sum / count) * scale,
        peak_to_peak,
        rms: (squares / count).sqrt() * scale,
    };
    Ok((stats, (min != max).then(|| min.midpoint(max))))
}
