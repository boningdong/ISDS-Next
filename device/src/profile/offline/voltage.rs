use super::{Invalid, UnitScale};

/// Bind all coefficients to one explicitly supplied channel and stage.
#[derive(Debug, PartialEq)]
pub(super) struct Stage {
    volts_per_code: f64,
    zero_code_v: f64,
}

#[cfg(test)]
#[derive(Debug, PartialEq)]
pub(super) struct Voltage {
    pub(super) connector_v: f64,
    pub(super) tip_v: f64,
    pub(super) at_rail: bool,
}

impl UnitScale {
    pub(super) fn stage(
        &self,
        channel: usize,
        coarse: usize,
        level: usize,
    ) -> Result<Stage, Invalid> {
        let levels = self.channels.get(channel).ok_or(Invalid::Channel)?;
        let gain = self.coarse.get(coarse).ok_or(Invalid::Coarse)?;
        let row = levels.get(level).ok_or(Invalid::Level)?;
        let correction_v = f64::from(row.correction_mv[coarse]) / 1000.0;
        let (low, high) = self.endpoints_v();
        let ratio = (f64::from(*gain) / 100.0) / (f64::from(row.fine) / 100.0);
        Ok(Stage {
            volts_per_code: (high - low) / 255.0 * ratio,
            zero_code_v: low * ratio + correction_v,
        })
    }
}

impl Stage {
    pub(super) fn scale(&self) -> isds_acquisition::VoltageScale {
        isds_acquisition::VoltageScale {
            step_v: self.volts_per_code,
            at_zero_v: self.zero_code_v,
        }
    }
    #[cfg(test)]
    pub(super) fn voltage(&self, code: u8, tip_factor: i32) -> Result<Voltage, Invalid> {
        if !matches!(tip_factor, 1 | 10) {
            return Err(Invalid::TipFactor);
        }
        let connector_v = f64::from(code) * self.volts_per_code + self.zero_code_v;
        Ok(Voltage {
            connector_v,
            tip_v: connector_v * f64::from(tip_factor),
            at_rail: matches!(code, 0 | 255),
        })
    }
}

#[cfg(test)]
mod tests;
