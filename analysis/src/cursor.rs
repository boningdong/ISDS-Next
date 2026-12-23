use crate::{AnalysisError, Input, MeasurementError, selection};
use isds_acquisition::{CaptureId, Frame};

/// Reciprocal of the separation, independent of waveform periodicity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reciprocal {
    Hertz(f64),
    Coincident,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CursorDifference {
    pub capture: CaptureId,
    pub input: Input,
    pub a: usize,
    pub b: usize,
    pub rate_hz: u32,
    pub separation_seconds: f64,
    pub reciprocal: Reciprocal,
    /// Voltage at B minus voltage at A.
    pub delta_volts: f64,
}

/// Compare two frame-local sample indices in either order.
/// Requires a continuous, confirmed voltage span including both endpoints.
pub fn cursor_difference(
    frame: &Frame,
    input: Input,
    a: usize,
    b: usize,
) -> Result<CursorDifference, AnalysisError> {
    difference(frame, input, a, b, false)
}

/// As `cursor_difference`, allowing the requested clock and unknown continuity within this frame.
pub fn nominal_cursor_difference(
    frame: &Frame,
    input: Input,
    a: usize,
    b: usize,
) -> Result<CursorDifference, AnalysisError> {
    difference(frame, input, a, b, true)
}

fn difference(
    frame: &Frame,
    input: Input,
    a: usize,
    b: usize,
    nominal: bool,
) -> Result<CursorDifference, AnalysisError> {
    let start = a.min(b);
    let end = a
        .max(b)
        .checked_add(1)
        .ok_or(AnalysisError::Selection(MeasurementError::OutOfBounds))?;
    let interval = start..end;
    let values = selection::volts(frame, input, &interval)?;
    let (steps, rate_hz) = selection::timing(frame, &interval, nominal)?;
    let delta_volts = values[b - start] - values[a - start];
    if !delta_volts.is_finite() {
        return Err(AnalysisError::Selection(MeasurementError::NumericOverflow));
    }
    Ok(CursorDifference {
        capture: frame.metadata().id,
        input,
        a,
        b,
        rate_hz,
        separation_seconds: steps as f64 / f64::from(rate_hz),
        reciprocal: if steps == 0 {
            Reciprocal::Coincident
        } else {
            Reciprocal::Hertz(f64::from(rate_hz) / steps as f64)
        },
        delta_volts,
    })
}
