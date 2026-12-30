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
        assemble(
            self.settings,
            self.elapsed,
            self.adc_codes,
            CaptureId {
                origin: Origin::Device,
                session,
                number,
            },
            |_| InputSettings {
                gain: self.unverified_inputs.requested_gain.into(),
                coupling: self.unverified_inputs.requested_coupling.into(),
            },
        )
        .map(|frame| bind_display_scales(frame, self.scales))
    }
}

/// Recheck the qualified request at both raw acquisition and live IPC boundaries.
pub fn bind_display_scales(
    frame: Frame,
    scales: Option<[isds_acquisition::VoltageScale; 2]>,
) -> Frame {
    let meta = frame.metadata();
    let valid =
        crate::profile::supports(meta.requested.rate_hz, meta.requested.samples_per_channel)
            && frame.channels().iter().map(|c| c.id).eq([1, 2])
            && frame.channels().iter().all(|c| {
                c.requested
                    .as_ref()
                    .is_some_and(|s| s.gain == "wide" && s.coupling == "DC")
            });
    frame.with_scales(scales.filter(|_| valid))
}

pub(crate) fn assemble(
    settings: CaptureSettings,
    elapsed: std::time::Duration,
    adc_codes: Vec<u8>,
    id: CaptureId,
    requested: impl Fn(usize) -> InputSettings,
) -> Result<Frame, ConversionError> {
    let width = settings.channels.len();
    let count = settings.samples_per_channel;
    let expected = count.checked_mul(width).ok_or(ConversionError::Overflow)?;
    if crate::profile::validate(&settings).is_err() {
        return Err(ConversionError::UnsupportedSettings);
    }
    if adc_codes.len() != expected {
        return Err(ConversionError::LengthMismatch {
            expected,
            received: adc_codes.len(),
        });
    }

    let metadata = Metadata {
        id,
        requested: Settings {
            rate_hz: settings.rate_hz,
            samples_per_channel: count,
        },
        applied: None,
        first_index: None,
        host_elapsed: Some(elapsed),
        preceding: Boundary::Unknown,
        within: Continuity::Unknown,
    };
    let channels = settings
        .channels
        .into_iter()
        .enumerate()
        .map(|(offset, id)| {
            let codes = adc_codes
                .iter()
                .skip(offset)
                .step_by(width)
                .copied()
                .collect();
            Channel {
                id,
                label: format!("CH{id}"),
                requested: Some(requested(offset)),
                applied: None,
                samples: Samples::AdcCodes(codes),
            }
        })
        .collect();
    Frame::new(metadata, channels).map_err(ConversionError::InvalidFrame)
}
