use crate::{AnalysisError, Input, selection};
use isds_acquisition::{CaptureId, Frame};
use rustfft::{FftPlanner, num_complex::Complex};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpectrumError {
    Input(AnalysisError),
    TooShort,
    NumericOverflow,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Spectrum {
    pub capture: CaptureId,
    pub input: Input,
    pub interval: Range<usize>,
    pub rate_hz: u32,
    /// Ordered from DC through index floor(N/2), including Nyquist for even N.
    pub bins: Vec<SpectrumBin>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpectrumBin {
    pub index: usize,
    pub frequency_hz: f64,
    /// One-sided magnitude. DC has no sign.
    pub peak_volts: f64,
    /// 20 log10(peak_volts / 1 V), absent for zero magnitude.
    pub peak_dbv: Option<f64>,
}

/// Analyze all N voltage samples in a half-open frame-local interval.
/// Requires at least two samples with known continuity and applied clock.
/// Known clipping rejects the interval; unknown clipping stays in `input`.
/// The rectangular window retains DC and gives spacing `rate_hz / N` Hz.
/// Off-bin tones spread across bins, so their largest bin can understate peak voltage.
pub fn spectrum(
    frame: &Frame,
    input: Input,
    interval: Range<usize>,
) -> Result<Spectrum, SpectrumError> {
    analyze(frame, input, interval, false)
}

/// As `spectrum`, allowing the requested clock and unknown continuity within this frame.
pub fn nominal_spectrum(
    frame: &Frame,
    input: Input,
    interval: Range<usize>,
) -> Result<Spectrum, SpectrumError> {
    analyze(frame, input, interval, true)
}

fn analyze(
    frame: &Frame,
    input: Input,
    interval: Range<usize>,
    nominal: bool,
) -> Result<Spectrum, SpectrumError> {
    let values = selection::volts(frame, input, &interval).map_err(SpectrumError::Input)?;
    let (_, rate_hz) =
        selection::timing(frame, &interval, nominal).map_err(SpectrumError::Input)?;
    if values.len() < 2 {
        return Err(SpectrumError::TooShort);
    }
    Ok(Spectrum {
        capture: frame.metadata().id,
        input,
        interval,
        rate_hz,
        bins: transform(values, rate_hz)?,
    })
}

fn transform(values: &[f64], rate_hz: u32) -> Result<Vec<SpectrumBin>, SpectrumError> {
    let n = values.len();
    // Keep the unnormalized FFT sums in range even for voltages near f64::MAX.
    let scale = values.iter().fold(0_f64, |max, v| max.max(v.abs()));
    let mut coefficients: Vec<Complex<f64>> = if values.iter().all(|&v| v == values[0]) {
        // Exact DC avoids dividing silence by zero and amplifying roundoff on flat traces.
        let mut flat = vec![Complex::default(); n / 2 + 1];
        flat[0].re = n as f64;
        flat
    } else {
        let mut buffer: Vec<_> = values
            .iter()
            .map(|v| Complex::new(v / scale, 0.0))
            .collect();
        FftPlanner::new().plan_fft_forward(n).process(&mut buffer);
        buffer
    };
    coefficients.truncate(n / 2 + 1);
    coefficients
        .into_iter()
        .enumerate()
        .map(|(index, coefficient)| {
            // Only conjugate pairs contribute twice. Odd N has no Nyquist bin.
            let weight = if index == 0 || 2 * index == n {
                1.0
            } else {
                2.0
            };
            let peak_volts = coefficient.norm() * weight / n as f64 * scale;
            if !peak_volts.is_finite() {
                return Err(SpectrumError::NumericOverflow);
            }
            Ok(SpectrumBin {
                index,
                frequency_hz: index as f64 * f64::from(rate_hz) / n as f64,
                peak_volts,
                peak_dbv: (peak_volts > 0.0).then(|| 20.0 * peak_volts.log10()),
            })
        })
        .collect()
}
