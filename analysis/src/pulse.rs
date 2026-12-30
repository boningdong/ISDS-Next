#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pulse {
    pub frequency_hz: f64,
    pub period_seconds: f64,
    /// Fraction of complete-cycle sample intervals spent high.
    pub duty: f64,
    pub high_seconds: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PulseUnavailable {
    RawCodes,
    UnknownContinuity,
    UnconfirmedClock,
    InsufficientSamples,
    Flat,
    InsufficientEdges,
}

pub(super) fn measure(
    values: &[f64],
    midpoint: Option<f64>,
    rate_hz: u32,
) -> Result<Pulse, PulseUnavailable> {
    if values.len() < 2 {
        return Err(PulseUnavailable::InsufficientSamples);
    }
    let threshold = midpoint.ok_or(PulseUnavailable::Flat)?;
    let mut previous_high = values[0] >= threshold;
    let mut rising = None;
    let mut falling = None;
    let mut cycles = 0usize;
    let mut duration = 0usize;
    let mut high_time = 0usize;
    for (index, &value) in values.iter().enumerate().skip(1) {
        let high = value >= threshold;
        if high && !previous_high {
            // Commit a high width only when the next rise closes the cycle.
            if let (Some(start), Some(end)) = (rising, falling.take()) {
                duration += index - start;
                high_time += end - start;
                cycles += 1;
            }
            rising = Some(index);
        } else if !high && previous_high {
            falling = Some(index);
        }
        previous_high = high;
    }
    if cycles == 0 {
        return Err(PulseUnavailable::InsufficientEdges);
    }
    let divisor = cycles as f64 * f64::from(rate_hz);
    let period_seconds = duration as f64 / divisor;
    Ok(Pulse {
        frequency_hz: period_seconds.recip(),
        period_seconds,
        duty: high_time as f64 / duration as f64,
        high_seconds: high_time as f64 / divisor,
    })
}
