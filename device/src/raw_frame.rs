use crate::{CaptureSettings, RawCapture};
use isds_acquisition::{
    Boundary, CaptureId, Channel, Continuity, Frame, FrameError, InputSettings, Metadata, Origin,
    Samples, Settings,
};

#[derive(Debug, PartialEq, Eq)]
pub enum ConversionError {
    Overflow,
    UnsupportedSettings,
    LengthMismatch { expected: usize, received: usize },
    InvalidFrame(FrameError),
}

impl RawCapture {
    /// Convert an existing raw capture without accessing the device.
    /// Supply a unique source session and increasing capture number within it.
    pub fn into_frame(self, session: u64, number: u64) -> Result<Frame, ConversionError> {
        let width = self.settings.channels.len();
        let count = self.settings.samples_per_channel;
        let expected = count.checked_mul(width).ok_or(ConversionError::Overflow)?;
        if self.settings != CaptureSettings::default() {
            return Err(ConversionError::UnsupportedSettings);
        }
        if self.adc_codes.len() != expected {
            return Err(ConversionError::LengthMismatch {
                expected,
                received: self.adc_codes.len(),
            });
        }

        let metadata = Metadata {
            id: CaptureId {
                origin: Origin::Device,
                session,
                number,
            },
            requested: Settings {
                rate_hz: self.settings.rate_hz,
                samples_per_channel: count,
            },
            applied: None,
            first_index: None,
            host_elapsed: Some(self.elapsed),
            preceding: Boundary::Unknown,
            within: Continuity::Unknown,
        };
        let channels = self
            .settings
            .channels
            .into_iter()
            .enumerate()
            .map(|(offset, id)| {
                let codes = self
                    .adc_codes
                    .iter()
                    .skip(offset)
                    .step_by(width)
                    .copied()
                    .collect();
                Channel {
                    id,
                    label: format!("CH{id}"),
                    requested: Some(InputSettings {
                        gain: self.unverified_inputs.requested_gain.into(),
                        coupling: self.unverified_inputs.requested_coupling.into(),
                    }),
                    applied: None,
                    samples: Samples::AdcCodes(codes),
                }
            })
            .collect();
        Frame::new(metadata, channels).map_err(ConversionError::InvalidFrame)
    }
}
