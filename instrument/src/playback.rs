use crate::{failure::Failure, snapshot::Snapshot};
use isds_recording::Indexed;
use std::fs;
use std::{
    fs::File,
    path::Path,
    time::{Duration, Instant},
};

const INTERVAL: Duration = Duration::from_millis(150);

#[derive(Default)]
pub struct Transport {
    pub total: u64,
    pub shown: u64,
    target: u64,
    deadline: Option<Instant>,
}

impl Transport {
    pub fn playing(&self) -> bool {
        self.deadline.is_some()
    }

    pub fn seek(&mut self, n: u64, now: Instant) {
        if self.total == 0 {
            return;
        }
        self.target = n.clamp(1, self.total);
        if self.playing() {
            self.deadline = (self.target < self.total).then_some(now + INTERVAL);
        }
    }

    pub fn step(&mut self, delta: i64) {
        self.seek(self.target.saturating_add_signed(delta), Instant::now());
    }

    pub fn toggle(&mut self, now: Instant) {
        if self.total <= 1 || self.deadline.take().is_some() {
            return;
        }
        if self.target == self.total {
            self.target = 1;
        }
        self.deadline = Some(now + INTERVAL);
    }

    fn tick(&mut self, now: Instant) {
        if self.target == self.shown && self.deadline.is_some_and(|t| now >= t) {
            self.seek(self.shown + 1, now);
        }
    }
}

pub struct Player {
    pub name: String,
    pub transport: Transport,
    pub snapshot: Option<Snapshot>,
    pub error: Option<Failure>,
    pub file: Option<Indexed<File>>,
    unsupported: bool,
    pub live_percent: u8,
}

impl Player {
    fn supported(frame: &isds_acquisition::Frame) -> bool {
        frame.channels().len() == 2
            && [1, 2]
                .iter()
                .all(|id| frame.channels().iter().any(|c| c.id == *id))
    }

    pub fn new(path: &Path, name: String, live_percent: u8) -> Self {
        let opened = open(path).and_then(|f| Indexed::open(f).map_err(Into::into));
        let (file, error) = match opened {
            Ok(file) => (Some(file), None),
            Err(e) => (None, Some(e)),
        };
        Self {
            name,
            transport: Transport::default(),
            snapshot: None,
            error,
            file,
            unsupported: false,
            live_percent,
        }
    }

    // A bounded time slice plus at most one local record read/decode.
    pub fn advance(&mut self) -> Result<bool, Failure> {
        let Some(file) = &mut self.file else {
            return Ok(false);
        };
        let t = &mut self.transport;
        let now = Instant::now();
        t.tick(now);
        loop {
            if t.total == 0 {
                if let Some(total) = file.scan(|f| {
                    self.unsupported |= !Self::supported(f);
                })? {
                    if self.unsupported {
                        return Err(Failure::new(
                            "unsupported_settings",
                            "scope needs CH1 and CH2; use isds replay --input PATH",
                        ));
                    }
                    t.total = total;
                    t.target = 1;
                }
            } else if t.shown == t.target {
                return Ok(false);
            } else if let Some(frame) = file.advance(t.target)? {
                if !Self::supported(&frame) {
                    return Err(Failure::new(
                        "recording_invalid",
                        "recording channels changed; reopen a stable file",
                    ));
                }
                self.snapshot = Some(Snapshot::recorded(frame));
                t.shown = t.target;
                if t.playing() {
                    t.deadline = Some(Instant::now() + INTERVAL);
                }
                return Ok(false);
            }
            if now.elapsed() >= Duration::from_millis(6) {
                return Ok(true);
            }
        }
    }
}

pub fn open(path: &Path) -> Result<fs::File, Failure> {
    isds_recording::validate_filename(path)?;
    // Check before opening so a named pipe cannot block waiting for a writer.
    if !fs::metadata(path).map_err(read_error)?.is_file() {
        return Err(Failure::new(
            "recording_io",
            "select a regular recording file",
        ));
    }
    fs::File::open(path).map_err(read_error)
}

fn read_error(error: std::io::Error) -> Failure {
    isds_recording::Error::Io(error).into()
}
#[test]
fn deadlines_do_not_skip_or_loop() {
    let mut t = Transport {
        total: 3,
        shown: 1,
        target: 1,
        deadline: None,
    };
    let now = Instant::now();
    t.toggle(now);
    t.tick(now + INTERVAL - Duration::from_nanos(1));
    assert_eq!(t.target, 1);
    t.tick(now + INTERVAL);
    assert_eq!(t.target, 2);
    t.shown = 2;
    t.toggle(now);
    t.tick(now + INTERVAL * 10);
    assert_eq!(t.target, 2);
    t.toggle(now);
    t.tick(now + INTERVAL * 20);
    assert_eq!(t.target, 3);
    assert!(!t.playing());
    t.toggle(now);
    assert!(t.playing());
    assert_eq!(t.target, 1);
    t.seek(999, now);
    assert_eq!(t.target, 3);
    assert!(!t.playing());
}
