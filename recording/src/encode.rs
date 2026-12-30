use super::{Error, MAX_PAYLOAD, MAX_SAMPLES, MAX_TEXT, Result};
use isds_acquisition::{Boundary, Continuity, Frame, InputSettings, Origin, Samples, Settings};

struct Payload<'a>(&'a mut Vec<u8>);

impl Payload<'_> {
    fn bytes(&mut self, bytes: &[u8]) -> Result<()> {
        if bytes.len() > MAX_PAYLOAD - self.0.len() {
            return Err(Error::Limit);
        }
        self.0.extend_from_slice(bytes);
        Ok(())
    }

    fn count(&mut self, count: usize) -> Result<()> {
        self.bytes(
            &u32::try_from(count)
                .map_err(|_| Error::Limit)?
                .to_le_bytes(),
        )
    }

    fn text(&mut self, text: &str) -> Result<()> {
        if text.len() > MAX_TEXT {
            return Err(Error::Limit);
        }
        self.count(text.len())?;
        self.bytes(text.as_bytes())
    }

    fn settings(&mut self, s: Settings) -> Result<()> {
        if s.samples_per_channel > MAX_SAMPLES {
            return Err(Error::Limit);
        }
        self.bytes(&s.rate_hz.to_le_bytes())?;
        self.count(s.samples_per_channel)
    }

    fn inputs(&mut self, settings: Option<&InputSettings>) -> Result<()> {
        self.bytes(&[u8::from(settings.is_some())])?;
        if let Some(s) = settings {
            self.text(&s.gain)?;
            self.text(&s.coupling)?;
        }
        Ok(())
    }
}

pub fn frame(buffer: &mut Vec<u8>, frame: &Frame) -> Result<()> {
    let mut p = Payload(buffer);
    let m = frame.metadata();
    p.bytes(&[match m.id.origin {
        Origin::Simulated => 0,
        Origin::Device => 1,
    }])?;
    p.bytes(&m.id.session.to_le_bytes())?;
    p.bytes(&m.id.number.to_le_bytes())?;
    p.settings(m.requested)?;
    p.bytes(&[u8::from(m.applied.is_some())])?;
    if let Some(s) = m.applied {
        p.settings(s)?;
    }
    p.bytes(&[u8::from(m.first_index.is_some())])?;
    if let Some(i) = m.first_index {
        p.bytes(&i.to_le_bytes())?;
    }
    p.bytes(&[u8::from(m.host_elapsed.is_some())])?;
    if let Some(t) = m.host_elapsed {
        p.bytes(&t.as_secs().to_le_bytes())?;
        p.bytes(&t.subsec_nanos().to_le_bytes())?;
    }
    p.bytes(&[match m.preceding {
        Boundary::First => 0,
        Boundary::Continuous => 1,
        Boundary::Discontinuity => 2,
        Boundary::Unknown => 3,
    }])?;
    match &m.within {
        Continuity::Continuous => p.bytes(&[0])?,
        Continuity::Unknown => p.bytes(&[1])?,
        Continuity::Breaks(indices) => {
            p.bytes(&[2])?;
            p.count(indices.len())?;
            for &index in indices {
                p.count(index)?;
            }
        }
    }
    p.count(frame.channels().len())?;
    for ch in frame.channels() {
        p.bytes(&[ch.id])?;
        p.text(&ch.label)?;
        p.inputs(ch.requested.as_ref())?;
        p.inputs(ch.applied.as_ref())?;
        match &ch.samples {
            Samples::AdcCodes(codes) => {
                p.bytes(&[0])?;
                p.bytes(codes)?;
            }
            Samples::Volts(volts) => {
                p.bytes(&[1])?;
                // The v1 representation is contiguous little-endian IEEE 754.
                #[cfg(target_endian = "little")]
                p.bytes(bytemuck::cast_slice(volts))?;
                #[cfg(target_endian = "big")]
                for v in volts {
                    p.bytes(&v.to_le_bytes())?;
                }
            }
        }
    }
    Ok(())
}
