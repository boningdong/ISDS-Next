use crate::{Capabilities, CaptureSettings, Error};

pub(crate) fn raw_settings() -> CaptureSettings {
    CaptureSettings {
        channels: vec![1, 2],
        rate_hz: 1_000_000,
        samples_per_channel: 16_384,
    }
}

pub(crate) const WIDE_GAIN: [u8; 2] = [5, 0x2e];
// Fixed wide input setting based on the 205X low-gain stage, not a voltage calibration.
pub(crate) const FINE_GAIN: [u8; 2] = [0, 0x77];

const MODEL: &str = "ISDS205C(1.1)";
pub(crate) const LENGTH: usize = 299;

// Called after descriptor validation, which admits only revision 0x08.
pub(crate) fn observed_rate_reply(scope: &Capabilities) -> bool {
    scope.model == MODEL
}

pub(crate) fn decode(bytes: &[u8; LENGTH]) -> Result<Capabilities, Error> {
    let model = bytes[0x11..0x21].split(|b| *b == 0).next();
    if bytes[0] != 8 || model != Some(MODEL.as_bytes()) {
        return Err(Error::Revision);
    }
    if bytes[0x29] != 5
        || bytes[0x48..0x4b] != [2, 1, 9]
        || bytes[0x4b..0x4d] != WIDE_GAIN
        || bytes[0x4f] != 4
    {
        return Err(Error::Layout);
    }
    let advertised_hz: Vec<_> = bytes[0x2a..0x3e]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|rate| u32::from_be_bytes(*rate))
        .collect();
    if advertised_hz != [1_000_000, 4_000_000, 8_000_000, 16_000_000, 48_000_000] {
        return Err(Error::Layout);
    }
    Ok(Capabilities {
        model: MODEL.into(),
        channels: 2,
        advertised_hz,
    })
}
