use crate::{Capabilities, CaptureSettings, Error};

mod offline;
pub(crate) use offline::wide_scales;
#[cfg(test)]
pub(crate) use offline::{Invalid, transition};

pub(crate) const RATES: [u32; 5] = [1_000_000, 4_000_000, 8_000_000, 16_000_000, 48_000_000];
pub(crate) const PAIRS: usize = 16_384;

pub(crate) fn supports(rate: u32, count: usize) -> bool {
    RATES.contains(&rate) && count == PAIRS
}

pub(crate) fn validate(settings: &CaptureSettings) -> Result<(), Error> {
    if settings.channels != [1, 2] {
        return Err(Error::Channels);
    }
    if !RATES.contains(&settings.rate_hz) {
        return Err(Error::Rate);
    }
    if settings.samples_per_channel != PAIRS {
        return Err(Error::UnsupportedCapture);
    }
    Ok(())
}

pub(crate) fn raw_settings() -> CaptureSettings {
    CaptureSettings {
        channels: vec![1, 2],
        rate_hz: RATES[0],
        samples_per_channel: PAIRS,
    }
}

pub(crate) const WIDE_GAIN: [u8; 2] = [5, 0x2e];
// The 205C wide-capture conversion step suggested this code; require descriptor corroboration.
pub(crate) const FINE_GAIN: [u8; 2] = [0, 0x6e];

const MODEL: &str = "ISDS205C(1.1)";
pub(crate) const LENGTH: usize = 299;

/// Both channels have the required unique minimum fine gain at the same descriptor level.
#[derive(Clone, Copy)]
pub(crate) struct WidePreset(());

fn wide_preset(bytes: &[u8; LENGTH]) -> Option<WidePreset> {
    // Keep the revision gate explicit if identification admits other revisions later.
    if bytes[0] != 8 {
        return None;
    }
    let mut selected = [None; 2];
    for (channel, slot) in selected.iter_mut().enumerate() {
        for level in 0..4 {
            // Each channel record begins with a big-endian code; skip calibration fields.
            let offset = 0x50 + 20 * level + 10 * channel;
            let code = [bytes[offset], bytes[offset + 1]];
            if code < FINE_GAIN {
                return None;
            }
            if code == FINE_GAIN {
                if slot.is_some() {
                    return None;
                }
                *slot = Some(level);
            }
        }
    }
    (selected[0].is_some() && selected[0] == selected[1]).then_some(WidePreset(()))
}

pub(crate) fn decode(bytes: &[u8; LENGTH]) -> Result<(Capabilities, Option<WidePreset>), Error> {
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
    if advertised_hz != RATES {
        return Err(Error::Layout);
    }
    Ok((
        Capabilities {
            model: MODEL.into(),
            channels: 2,
            advertised_hz,
        },
        wide_preset(bytes),
    ))
}
