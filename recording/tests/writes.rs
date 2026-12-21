use isds_acquisition::{Settings, Simulator, Source};
use isds_recording::{Error, Reader, Writer};
use std::io::{self, Write};

struct Sink {
    remaining: usize,
    zero: bool,
    fail_flush: bool,
    bytes: Vec<u8>,
}

impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.remaining == 0 && !self.zero {
            return Err(io::Error::from(io::ErrorKind::StorageFull));
        }
        let n = bytes.len().min(self.remaining).min(3);
        self.remaining -= n;
        self.bytes.extend_from_slice(&bytes[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        if self.fail_flush {
            Err(io::Error::other("flush"))
        } else {
            Ok(())
        }
    }
}

#[test]
fn partial_writes_zero_progress_disk_full_and_flush() {
    let mut sim = Simulator::new(1);
    sim.start(Settings {
        rate_hz: 1_000_000,
        samples_per_channel: 4,
    })
    .unwrap();
    let frame = sim.pull().unwrap();
    let run = |remaining, zero, fail_flush| {
        let mut sink = Sink {
            remaining,
            zero,
            fail_flush,
            bytes: vec![],
        };
        let mut w = Writer::begin(&mut sink)?;
        w.append(&frame)?;
        w.finish()?;
        Ok::<_, Error>(sink.bytes)
    };
    let full = run(usize::MAX, false, false).unwrap();
    assert_eq!(
        Reader::open(full.as_slice()).unwrap().validate().unwrap(),
        1
    );
    for offset in 0..full.len() {
        for zero in [true, false] {
            let Error::Io(e) = run(offset, zero, false).unwrap_err() else {
                panic!()
            };
            assert_eq!(
                e.kind(),
                if zero {
                    io::ErrorKind::WriteZero
                } else {
                    io::ErrorKind::StorageFull
                }
            );
        }
    }
    assert!(matches!(run(usize::MAX, false, true), Err(Error::Io(_))));
}
