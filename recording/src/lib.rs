//! Sequential full-resolution recordings. See docs/recording.md for the v1 layout.
mod decode;
mod destination;
mod encode;
mod indexed;
mod record;

pub use destination::{Destination, FileError, validate_filename};
#[cfg(isds_qualification)]
pub use destination::{FIXTURE, Publication};
pub use indexed::Indexed;

use isds_acquisition::{CaptureId, Frame};
use std::io::{self, Read, Write};
use std::num::NonZeroU64;

pub const VERSION: u16 = 1;
const MAGIC: &[u8; 8] = b"ISDSREC\n";
const FRAME: u8 = 1;
const END: u8 = 2;
const MAX_PAYLOAD: usize = 16 * 1024 * 1024;
const MAX_TEXT: usize = 4096;
const MAX_SAMPLES: usize = 65536;

/// Decode exactly one frame from a bounded, complete v1 envelope.
/// Check both nested lengths before the streaming reader allocates its scratch buffer.
pub fn single_frame(bytes: &[u8]) -> Result<Frame> {
    let records = bytes.get(MAGIC.len() + 2..).ok_or(Error::Incomplete)?;
    let end = record::after(records, FRAME)?;
    if !record::after(end, END)?.is_empty() {
        return Err(Error::Invalid);
    }
    let mut reader = Reader::open(bytes)?;
    let frame = reader.next_frame()?.ok_or(Error::Invalid)?;
    reader.validate()?;
    Ok(frame)
}

#[derive(Debug)]
pub enum Error {
    UnsupportedVersion(u16),
    Incomplete,
    Invalid,
    Limit,
    Io(io::Error),
    Failed,
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

type Result<T> = std::result::Result<T, Error>;

#[derive(Default)]
struct Sequence {
    last: Option<CaptureId>,
    count: u64,
}

impl Sequence {
    fn accept(&mut self, id: CaptureId) -> Result<()> {
        if let Some(last) = self.last
            && (id.session != last.session
                || id.origin != last.origin
                || Some(id.number) != last.number.checked_add(1))
        {
            return Err(Error::Invalid);
        }
        self.count = self.count.checked_add(1).ok_or(Error::Limit)?;
        self.last = Some(id);
        Ok(())
    }
}

/// Stream encoder. Only `finish` writes a completion marker.
pub struct Writer<W> {
    out: W,
    sequence: Sequence,
    payload: Vec<u8>,
    failed: bool,
}

impl<W: Write> Writer<W> {
    pub fn begin(mut out: W) -> Result<Self> {
        out.write_all(MAGIC)?;
        out.write_all(&VERSION.to_le_bytes())?;
        Ok(Self {
            out,
            sequence: Sequence::default(),
            payload: Vec::new(),
            failed: false,
        })
    }

    pub fn append(&mut self, frame: &Frame) -> Result<()> {
        if self.failed {
            return Err(Error::Failed);
        }
        self.failed = true;
        self.sequence.accept(frame.metadata().id)?;
        self.payload.clear();
        encode::frame(&mut self.payload, frame)?;
        record::write(&mut self.out, FRAME, &self.payload)?;
        self.failed = false;
        Ok(())
    }

    pub fn finish(mut self) -> Result<(W, u64)> {
        if self.failed {
            return Err(Error::Failed);
        }
        let count = self.sequence.count;
        if count == 0 {
            return Err(Error::Invalid);
        }
        record::write(&mut self.out, END, &count.to_le_bytes())?;
        self.out.flush()?;
        Ok((self.out, count))
    }
}

pub struct Reader<R> {
    input: R,
    sequence: Sequence,
    payload: Vec<u8>,
    failed: bool,
    done: bool,
}

/// A one-based position in a fully validated recording.
/// `frame` is absent only when `ordinal` exceeds `total`.
#[derive(Debug)]
pub struct Selection {
    pub ordinal: NonZeroU64,
    pub total: u64,
    pub frame: Option<Frame>,
}

/// Scan from the header to exact EOF, retaining only the requested frame.
/// Rewind or supply a fresh stream for another selection.
pub fn select(input: impl Read, ordinal: NonZeroU64) -> Result<Selection> {
    let mut reader = Reader::open(input)?;
    let mut selected = None;
    while let Some(frame) = reader.next_frame()? {
        if reader.sequence.count == ordinal.get() {
            selected = Some(frame);
            break;
        }
    }
    Ok(Selection {
        ordinal,
        total: reader.validate()?,
        frame: selected,
    })
}

impl<R: Read> Reader<R> {
    pub fn open(mut input: R) -> Result<Self> {
        let mut magic = [0; 8];
        record::exact(&mut input, &mut magic)?;
        if &magic != MAGIC {
            return Err(Error::Invalid);
        }
        let mut bytes = [0; 2];
        record::exact(&mut input, &mut bytes)?;
        let version = u16::from_le_bytes(bytes);
        if version != VERSION {
            return Err(Error::UnsupportedVersion(version));
        }
        Ok(Self {
            input,
            sequence: Sequence::default(),
            payload: Vec::new(),
            failed: false,
            done: false,
        })
    }

    /// Frames are provisional until `Ok(None)` verifies the end count and exact EOF.
    pub fn next_frame(&mut self) -> Result<Option<Frame>> {
        if self.done {
            return Ok(None);
        }
        if self.failed {
            return Err(Error::Failed);
        }
        self.failed = true;
        let frame = match record::read(&mut self.input, &mut self.payload)? {
            FRAME => {
                let frame = decode::frame(&self.payload)?;
                self.sequence.accept(frame.metadata().id)?;
                Some(frame)
            }
            END => {
                if self.sequence.count == 0
                    || self.payload != self.sequence.count.to_le_bytes()
                    || self.input.by_ref().take(1).read_to_end(&mut self.payload)? != 0
                {
                    return Err(Error::Invalid);
                }
                self.done = true;
                None
            }
            _ => return Err(Error::Invalid),
        };
        self.failed = false;
        Ok(frame)
    }

    /// Drain the remaining frames and verify the entire stream, returning its total count.
    pub fn validate(mut self) -> Result<u64> {
        while self.next_frame()?.is_some() {}
        Ok(self.sequence.count)
    }
}
