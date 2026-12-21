use super::{CaptureId, Error, FRAME, Frame, Reader, Result, decode, record};
use std::io::{Read, Seek, SeekFrom};

const CAPACITY: usize = 65536;

/// Incremental validation and bounded seeking on a stable, unchanged input.
/// Discard the index on any error.
pub struct Indexed<R> {
    reader: Reader<R>,
    offsets: Vec<u64>,
    stride: u64,
    first: Option<CaptureId>,
    next: Option<u64>,
}

impl<R: Read + Seek> Indexed<R> {
    pub fn open(input: R) -> Result<Self> {
        Ok(Self {
            reader: Reader::open(input)?,
            offsets: Vec::with_capacity(CAPACITY),
            stride: 1,
            first: None,
            next: None,
        })
    }

    /// Inspect one provisional frame per call. Only Some(total) verifies EOF.
    pub fn scan(&mut self, inspect: impl FnOnce(&Frame)) -> Result<Option<u64>> {
        let index = self.reader.sequence.count;
        let offset = self.reader.input.stream_position()?;
        let Some(frame) = self.reader.next_frame()? else {
            return Ok(Some(index));
        };
        self.first.get_or_insert(frame.metadata().id);
        if index.is_multiple_of(self.stride) {
            if self.offsets.len() == self.offsets.capacity() {
                for i in 0..self.offsets.len() / 2 {
                    self.offsets[i] = self.offsets[2 * i];
                }
                self.offsets.truncate(self.offsets.len() / 2);
                self.stride = self.stride.checked_mul(2).ok_or(Error::Limit)?;
            }
            self.offsets.push(offset);
        }
        inspect(&frame);
        Ok(None)
    }

    /// Decode at most one record towards a one-based target. Retry on None.
    pub fn advance(&mut self, ordinal: u64) -> Result<Option<Frame>> {
        if !self.reader.done || ordinal == 0 || ordinal > self.reader.sequence.count {
            return Err(Error::Invalid);
        }
        let index = ordinal - 1;
        let block = index / self.stride;
        let start = block * self.stride;
        let current = match self.next.take() {
            Some(n) if (start..=index).contains(&n) => n,
            _ => {
                self.reader
                    .input
                    .seek(SeekFrom::Start(self.offsets[block as usize]))?;
                start
            }
        };
        let r = &mut self.reader;
        if record::read(&mut r.input, &mut r.payload)? != FRAME {
            return Err(Error::Invalid);
        }
        let frame = decode::frame(&r.payload)?;
        let mut expected = self.first.ok_or(Error::Invalid)?;
        expected.number = expected.number.checked_add(current).ok_or(Error::Limit)?;
        if frame.metadata().id != expected {
            return Err(Error::Invalid);
        }
        self.next = Some(current + 1);
        Ok((current == index).then_some(frame))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Writer;
    use isds_acquisition::{Settings, Simulator, Source};
    use std::io::Cursor;

    #[test]
    fn compacted_index_bounds_work_even_when_the_target_changes() {
        let mut source = Simulator::new(4);
        source
            .start(Settings {
                rate_hz: 1_000_000,
                samples_per_channel: 16,
            })
            .unwrap();
        let mut out = Writer::begin(Vec::new()).unwrap();
        let frames: Vec<_> = (0..33).map(|_| source.pull().unwrap()).collect();
        for frame in &frames {
            out.append(frame).unwrap();
        }
        let mut file = Indexed::open(Cursor::new(out.finish().unwrap().0)).unwrap();
        file.offsets = Vec::with_capacity(4);
        assert!(file.advance(1).is_err());
        let mut count = 0;
        while file
            .scan(|f| {
                assert_eq!(f, &frames[count]);
                count += 1;
            })
            .unwrap()
            .is_none()
        {}
        assert_eq!((count, file.stride, file.offsets.capacity()), (33, 16, 4));
        assert!(file.advance(32).unwrap().is_none());
        for ordinal in [1, 33, 32, 2, 16, 17, 31] {
            let mut calls = 1;
            loop {
                if let Some(actual) = file.advance(ordinal).unwrap() {
                    assert_eq!(actual, frames[ordinal as usize - 1]);
                    break;
                }
                calls += 1;
                assert!(calls <= file.stride);
            }
        }
        assert!(file.advance(34).is_err());
        file.reader.input.get_mut()[20] ^= 1;
        assert!(matches!(file.advance(1), Err(Error::Invalid)));
    }
}
