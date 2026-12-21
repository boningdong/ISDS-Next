//! Measurements on one selected interval of an original acquisition frame.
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
    let (statistics, rail_hit) = match samples {
        Samples::AdcCodes(codes) => {
            let selected = &codes[interval.clone()];
            let rails = selected.iter().any(|&code| code == 0 || code == u8::MAX);
            (statistics(selected, Unit::AdcCodes)?, rails)
        }
        Samples::Volts(volts) => (statistics(&volts[interval.clone()], Unit::Volts)?, false),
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
    })
}

fn statistics<T: Copy + Into<f64>>(
    values: &[T],
    unit: Unit,
) -> Result<Statistics, MeasurementError> {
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
    Ok(Statistics {
        unit,
        mean: (sum / count) * scale,
        peak_to_peak,
        rms: (squares / count).sqrt() * scale,
    })
}
