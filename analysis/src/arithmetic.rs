use crate::{AnalysisError, Input, selection};
use isds_acquisition::{CaptureId, Frame};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Add,
    Subtract,
    Multiply,
    Divide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DerivedUnit {
    Volts,
    VoltsSquared,
    Dimensionless,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DerivedTrace {
    pub capture: CaptureId,
    pub left: Input,
    pub right: Input,
    pub operation: Operation,
    pub interval: Range<usize>,
    pub rate_hz: u32,
    /// One value per original sample, starting at `interval.start`.
    pub values: Vec<f64>,
}

impl DerivedTrace {
    pub fn unit(&self) -> DerivedUnit {
        match self.operation {
            Operation::Add | Operation::Subtract => DerivedUnit::Volts,
            Operation::Multiply => DerivedUnit::VoltsSquared,
            Operation::Divide => DerivedUnit::Dimensionless,
        }
    }
}

/// Apply `left operation right` over one half-open, continuous voltage interval.
/// Both inputs share the frame's confirmed clock and sample grid.
/// Zero divisors and nonfinite results fail the entire request at the first
/// offending frame-local index.
pub fn channel_math(
    frame: &Frame,
    left: Input,
    right: Input,
    interval: Range<usize>,
    operation: Operation,
) -> Result<DerivedTrace, AnalysisError> {
    let lhs = selection::volts(frame, left, &interval)?;
    let rhs = selection::volts(frame, right, &interval)?;
    let (_, rate_hz) = selection::timing(frame, &interval, false)?;
    let mut values = Vec::with_capacity(interval.len());
    for (index, (&a, &b)) in interval.clone().zip(lhs.iter().zip(rhs)) {
        let value = match operation {
            Operation::Add => a + b,
            Operation::Subtract => a - b,
            Operation::Multiply => a * b,
            Operation::Divide if b == 0. => return Err(AnalysisError::DivisionByZero { index }),
            Operation::Divide => a / b,
        };
        if !value.is_finite() {
            return Err(AnalysisError::ArithmeticOverflow { index });
        }
        values.push(value);
    }
    Ok(DerivedTrace {
        capture: frame.metadata().id,
        left,
        right,
        operation,
        interval,
        rate_hz,
        values,
    })
}
