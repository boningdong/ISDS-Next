//! Opt-in fault injection and timing on a disposable pseudo-terminal.
use super::super::*;
use crossterm::event::Event;
use isds_acquisition::{Capabilities, Frame, SourceError};
use std::io::Write;

struct Probe {
    case: String,
    sim: Simulator,
    pulls: usize,
}

impl Source for Probe {
    fn capabilities(&self) -> Capabilities<'_> {
        self.sim.capabilities()
    }
    fn start(&mut self, settings: Settings) -> Result<(), SourceError> {
        if self.case == "start" {
            return Err(SourceError::Timeout);
        }
        self.sim.start(settings)
    }
    fn configure(&mut self, settings: Settings) -> Result<(), SourceError> {
        if self.case == "configure" {
            return Err(SourceError::UnsupportedRate);
        }
        self.sim.configure(settings)
    }
    fn pull(&mut self) -> Result<Frame, SourceError> {
        self.pulls += 1;
        if self.pulls == 40 && matches!(self.case.as_str(), "disconnect" | "held") {
            return Err(SourceError::Disconnected);
        }
        self.sim.pull()
    }
    fn stop(&mut self) -> Result<(), SourceError> {
        self.sim.stop()?;
        if matches!(self.case.as_str(), "stop" | "held") {
            return Err(SourceError::Timeout);
        }
        Ok(())
    }
}

struct Observed<'a, C> {
    console: &'a mut C,
    case: &'a str,
    start: Instant,
    draws: Vec<u128>,
}

impl<C: Console> Console for Observed<'_, C> {
    fn size(&self) -> io::Result<(u16, u16)> {
        self.console.size()
    }
    fn wait(&mut self, d: Duration) -> io::Result<Option<Event>> {
        if self.case == "read"
            || (self.case == "record_read" && self.start.elapsed() > Duration::from_millis(600))
        {
            return Err(io::Error::other("test read failure"));
        }
        self.console.wait(d)
    }
    fn draw(&mut self, screen: cells::Screen) -> io::Result<()> {
        match self.case {
            "spectrum_draw"
                if screen.cells[..screen.w]
                    .iter()
                    .map(|c| c.ch)
                    .collect::<String>()
                    .contains("▸ Spectrum") =>
            {
                return Err(io::Error::other("test spectrum_draw failure"));
            }
            "draw" => return Err(io::Error::other("test draw failure")),
            "unwind" => panic!("test unwind"),
            "cost" if (15..25).contains(&self.start.elapsed().as_secs()) => {
                std::thread::sleep(Duration::from_millis(100))
            }
            _ => {}
        }
        self.console.draw(screen)?;
        self.draws.push(self.start.elapsed().as_micros());
        Ok(())
    }
}

struct Setup<W>(W, bool, &'static str);
impl<W: Write> Write for Setup<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if !self.2.is_empty() && bytes.windows(self.2.len()).any(|s| s == self.2.as_bytes()) {
            self.2 = "";
            return Err(io::Error::other("test mouse failure"));
        }
        self.0.write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()?;
        if std::mem::take(&mut self.1) {
            return Err(io::Error::other("test setup failure"));
        }
        Ok(())
    }
}

#[test]
#[ignore = "requires disposable PTY, ISDS_PTY_CASE and external input; see README"]
fn exercise() {
    let case = std::env::var("ISDS_PTY_CASE").unwrap();
    let result = std::panic::catch_unwind(|| {
        let marker = match case.as_str() {
            "mouse_setup" => "\x1b[?1004h",
            "mouse_cleanup" => "\x1b[?1006l",
            _ => "",
        };
        let writer = Setup(io::stdout().lock(), case == "setup", marker);
        terminal::with_screen(writer, |terminal| {
            let mut observed = Observed {
                case: &case,
                console: terminal,
                start: Instant::now(),
                draws: vec![],
            };
            let source = Probe {
                case: case.clone(),
                sim: Simulator::new(11),
                pulls: 0,
            };
            let stats = run(source, 11, &mut observed, &AtomicBool::new(false))?;
            assert!(
                observed
                    .draws
                    .windows(2)
                    .all(|pair| pair[1] - pair[0] >= 33_333)
            );
            eprintln!("{stats:?}\npaint_us={:?}", observed.draws);
            assert_eq!(
                stats.produced,
                stats.taken + stats.overwritten + stats.cleared + u64::from(stats.pending)
            );
            assert!(!stats.running);
            Ok(())
        })
    });
    if case == "unwind" {
        assert!(result.is_err());
        return;
    }
    let result = result.unwrap();
    if case == "cost" {
        result.unwrap();
        return;
    }
    let error = result.unwrap_err();
    eprintln!("application status {}: {}", error.status(), error.message);
    assert_eq!(error.status(), if case == "configure" { 3 } else { 1 });
    match case.as_str() {
        "mouse_setup" | "mouse_cleanup" => assert!(error.message.contains("test mouse failure")),
        "configure" => assert!(error.message.contains("rate")),
        "start" | "stop" => assert_eq!(error.code, "timeout"),
        "disconnect" | "held" => {
            assert_eq!(error.code, "disconnected");
            assert_eq!(
                error.message.contains("cleanup: source timed out"),
                case == "held"
            );
        }
        "record_read" => assert!(error.message.contains("test read failure")),
        "setup" | "read" | "draw" | "spectrum_draw" => {
            assert!(error.message.contains(&format!("test {case} failure")))
        }
        _ => panic!("unknown case"),
    }
}
