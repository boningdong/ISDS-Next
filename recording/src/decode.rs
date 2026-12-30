use super::{Error, MAX_SAMPLES, MAX_TEXT, Result};
use isds_acquisition::{
    Boundary, CaptureId, Channel, Continuity, Frame, InputSettings, Metadata, Origin, Samples,
    Settings,
};
use std::time::Duration;

struct Payload<'a>(&'a [u8]);

impl<'a> Payload<'a> {
    fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        let (value, rest) = self.0.split_at_checked(n).ok_or(Error::Invalid)?;
        self.0 = rest;
        Ok(value)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        self.bytes(N)?.try_into().map_err(|_| Error::Invalid)
    }

    fn tag(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.array()?))
    }
    fn count(&mut self, limit: usize) -> Result<usize> {
        let n = self.u32()? as usize;
        if n > limit {
            return Err(Error::Limit);
        }
        Ok(n)
    }

    fn optional<T>(&mut self, read: impl FnOnce(&mut Self) -> Result<T>) -> Result<Option<T>> {
        match self.tag()? {
            0 => Ok(None),
            1 => read(self).map(Some),
            _ => Err(Error::Invalid),
        }
    }

    fn settings(&mut self) -> Result<Settings> {
        Ok(Settings {
            rate_hz: self.u32()?,
            samples_per_channel: self.count(MAX_SAMPLES)?,
        })
    }

    fn metadata(&mut self) -> Result<Metadata> {
        let origin = match self.tag()? {
            0 => Origin::Simulated,
            1 => Origin::Device,
            _ => return Err(Error::Invalid),
        };
        let id = CaptureId {
            origin,
            session: self.u64()?,
            number: self.u64()?,
        };
        let requested = self.settings()?;
        let applied = self.optional(Self::settings)?;
        let first_index = self.optional(Self::u64)?;
        let host_elapsed = self.optional(|p| {
            let seconds = p.u64()?;
            let nanos = p.u32()?;
            if nanos >= 1_000_000_000 {
                return Err(Error::Invalid);
            }
            Ok(Duration::new(seconds, nanos))
        })?;
        let preceding = match self.tag()? {
            0 => Boundary::First,
            1 => Boundary::Continuous,
            2 => Boundary::Discontinuity,
            3 => Boundary::Unknown,
            _ => return Err(Error::Invalid),
        };
        let within = match self.tag()? {
            0 => Continuity::Continuous,
            1 => Continuity::Unknown,
            2 => {
                let n = self.count(MAX_SAMPLES - 1)?;
                if n > self.0.len() / 4 {
                    return Err(Error::Invalid);
                }
                Continuity::Breaks(
                    (0..n)
                        .map(|_| self.u32().map(|i| i as usize))
                        .collect::<Result<_>>()?,
                )
            }
            _ => return Err(Error::Invalid),
        };
        Ok(Metadata {
            id,
            requested,
            applied,
            first_index,
            host_elapsed,
            preceding,
            within,
        })
    }

    fn text(&mut self) -> Result<String> {
        let len = self.count(MAX_TEXT)?;
        Ok(std::str::from_utf8(self.bytes(len)?)
            .map_err(|_| Error::Invalid)?
            .to_owned())
    }

    fn inputs(&mut self) -> Result<InputSettings> {
        Ok(InputSettings {
            gain: self.text()?,
            coupling: self.text()?,
        })
    }

    fn channel(&mut self, count: usize) -> Result<Channel> {
        let id = self.tag()?;
        let label = self.text()?;
        let requested = self.optional(Self::inputs)?;
        let applied = self.optional(Self::inputs)?;
        let samples = match self.tag()? {
            0 => Samples::AdcCodes(self.bytes(count)?.to_vec()),
            1 => {
                let bytes = self.bytes(count.checked_mul(8).ok_or(Error::Limit)?)?;
                // Payloads can start unaligned. Copy into aligned storage and
                // retain Frame::new's finite-value checks on both paths.
                #[cfg(target_endian = "little")]
                let values = {
                    let mut values = vec![0.0_f64; count];
                    bytemuck::cast_slice_mut(&mut values).copy_from_slice(bytes);
                    values
                };
                #[cfg(target_endian = "big")]
                let values = bytes
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|v| f64::from_le_bytes(*v))
                    .collect();
                Samples::Volts(values)
            }
            _ => return Err(Error::Invalid),
        };
        Ok(Channel {
            id,
            label,
            requested,
            applied,
            samples,
        })
    }
}

pub fn frame(bytes: &[u8]) -> Result<Frame> {
    let mut p = Payload(bytes);
    let metadata = p.metadata()?;
    let count = metadata
        .applied
        .unwrap_or(metadata.requested)
        .samples_per_channel;
    let channels = (0..p.count(255)?)
        .map(|_| p.channel(count))
        .collect::<Result<_>>()?;
    if !p.0.is_empty() {
        return Err(Error::Invalid);
    }
    Frame::new(metadata, channels).map_err(|_| Error::Invalid)
}
