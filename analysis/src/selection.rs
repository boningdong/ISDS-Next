use crate::{Clipping, MeasurementError};
use isds_acquisition::{Continuity, Frame, Samples};
use std::ops::Range;

/// Channel ID and clipping evidence for the selected span only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Input {
    pub channel: u8,
    pub clipping: Clipping,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnalysisError {
    Selection(MeasurementError),
    RawCodes { channel: u8 },
    UnknownContinuity,
    UnconfirmedClock,
    DivisionByZero { index: usize },
    ArithmeticOverflow { index: usize },
}

pub(crate) fn select<'a>(
    frame: &'a Frame,
    input: Input,
    interval: &Range<usize>,
) -> Result<&'a Samples, MeasurementError> {
    let samples = &frame
        .channels()
        .iter()
        .find(|c| c.id == input.channel)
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
    if input.clipping == Clipping::Clipped {
        return Err(MeasurementError::Clipped);
    }
    Ok(samples)
}

pub(crate) fn volts<'a>(
    frame: &'a Frame,
    input: Input,
    interval: &Range<usize>,
) -> Result<&'a [f64], AnalysisError> {
    match select(frame, input, interval).map_err(AnalysisError::Selection)? {
        Samples::Volts(values) => Ok(&values[interval.clone()]),
        Samples::AdcCodes(_) => Err(AnalysisError::RawCodes {
            channel: input.channel,
        }),
    }
}

/// Called after selection has excluded empty spans, invalid bounds and known gaps.
pub(crate) fn timing(
    frame: &Frame,
    interval: &Range<usize>,
    nominal: bool,
) -> Result<(usize, u32), AnalysisError> {
    if nominal && frame.metadata().applied.is_none() {
        return Ok((interval.len() - 1, frame.metadata().requested.rate_hz));
    }
    frame
        .elapsed_seconds(interval.start, interval.end - 1)
        .ok_or(if frame.metadata().within == Continuity::Unknown {
            AnalysisError::UnknownContinuity
        } else {
            AnalysisError::UnconfirmedClock
        })
}
