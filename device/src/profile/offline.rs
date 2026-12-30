//! Revision 08 factory estimates. Alternate range selection stays test-only.

#[cfg(test)]
mod range;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) mod transition;
mod voltage;

#[cfg_attr(not(test), allow(dead_code))] // Additional validation errors for scripted ranges.
#[derive(Debug, PartialEq)]
pub(crate) enum Invalid {
    Length,
    Profile,
    Section,
    Width,
    Scale,
    WidePreset,
    DuplicateFine,
    Channel,
    Bounds,
    Divisor,
    ConnectorPeak,
    Coarse,
    Level,
    TipFactor,
    #[cfg(test)]
    CoarseFallback,
    #[cfg(test)]
    FineFallback,
}

pub(crate) fn wide_scales(bytes: &[u8]) -> Option<[isds_acquisition::VoltageScale; 2]> {
    let unit = UnitScale::decode(bytes).ok()?;
    let coarse = unit
        .coarse
        .iter()
        .position(|g| g.to_be_bytes() == super::WIDE_GAIN)?;
    let scale = |channel: usize| {
        let level = unit.channels[channel]
            .iter()
            .position(|r| r.fine.to_be_bytes() == super::FINE_GAIN)?;
        let stage = unit.stage(channel, coarse, level).ok()?;
        Some(stage.scale())
    };
    Some([scale(0)?, scale(1)?])
}

#[derive(Debug, PartialEq)]
struct Level {
    fine: u16,
    correction_mv: [i32; 2],
}

#[derive(Debug, PartialEq)]
struct UnitScale {
    low_mv: i32,
    high_mv: i32,
    coarse: [u16; 2],
    channels: [[Level; 4]; 2],
}

impl UnitScale {
    fn endpoints_v(&self) -> (f64, f64) {
        (
            f64::from(self.low_mv) / 1000.0,
            f64::from(self.high_mv) / 1000.0,
        )
    }

    fn decode(input: &[u8]) -> Result<Self, Invalid> {
        let bytes: &[u8; super::LENGTH] = input.try_into().map_err(|_| Invalid::Length)?;
        let (_, wide) = super::decode(bytes).map_err(|_| Invalid::Profile)?;
        // The fixed offsets require an enabled, first, two-channel oscilloscope section.
        if bytes[0x24] & 2 == 0 || bytes[0x25..0x27] != [2, 2] {
            return Err(Invalid::Section);
        }
        if bytes[0x3e] != 8 {
            return Err(Invalid::Width);
        }
        let mv = |i: usize| i32::from_be_bytes(std::array::from_fn(|n| bytes[i + n]));
        let word = |i: usize| u16::from_be_bytes([bytes[i], bytes[i + 1]]);
        let low_mv = mv(0x40);
        let high_mv = mv(0x44);
        if low_mv >= 0 || high_mv <= 0 {
            return Err(Invalid::Scale);
        }
        // This also excludes zero and sub-minimum fine words.
        wide.ok_or(Invalid::WidePreset)?;
        let channels: [[Level; 4]; 2] = std::array::from_fn(|channel| {
            std::array::from_fn(|level| {
                let base = 0x50 + 20 * level + 10 * channel;
                Level {
                    fine: word(base),
                    correction_mv: [mv(base + 2), mv(base + 6)],
                }
            })
        });
        for levels in &channels {
            for (i, level) in levels.iter().enumerate() {
                if levels[..i].iter().any(|other| other.fine == level.fine) {
                    return Err(Invalid::DuplicateFine);
                }
            }
        }
        Ok(Self {
            low_mv,
            high_mv,
            coarse: [word(0x49), word(0x4b)],
            channels,
        })
    }
}
