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
        let mut caps = self.sim.capabilities();
        if self.case == "mono" {
            caps.channels = &[1];
        }
        caps
    }
    fn start(&mut self, settings: Settings) -> Result<(), SourceError> {
        assert_ne!(self.case, "mono", "unsupported channels reached start");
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

#[test]
fn incompatible_channels_rejected_before_start() {
    let source = Probe {
        case: "mono".into(),
        sim: Simulator::new(1),
        pulls: 0,
    };
    assert_eq!(
        live_view(&source, SETTINGS, false).err().unwrap().code,
        "unsupported_settings"
    );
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
            "cost" | "raw_cost" if (15..25).contains(&self.start.elapsed().as_secs()) => {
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
    if case.starts_with("raw_") && !matches!(case.as_str(), "raw_cost" | "raw_draw" | "raw_read") {
        return device_dispatch(&case);
    }
    let result = std::panic::catch_unwind(|| {
        let marker = match case.as_str() {
            "mouse_setup" => "\x1b[?1004h",
            "mouse_cleanup" => "\x1b[?1006l",
            _ => "",
        };
        let writer = Setup(io::stdout().lock(), case == "setup", marker);
        terminal::with_screen(writer, |terminal| {
            let mut observed = Observed {
                case: match case.as_str() {
                    "raw_draw" => "draw",
                    "raw_read" => "read",
                    _ => &case,
                },
                console: terminal,
                start: Instant::now(),
                draws: vec![],
            };
            let source = Probe {
                case: case.clone(),
                sim: Simulator::new(11),
                pulls: 0,
            };
            let stats = if case.starts_with("raw_") {
                run_device(
                    injected(case.clone()),
                    11,
                    &mut observed,
                    &AtomicBool::new(false),
                )?
            } else {
                run(
                    source,
                    11,
                    &mut observed,
                    &AtomicBool::new(false),
                    SETTINGS,
                    None,
                )?
            };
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
    if matches!(case.as_str(), "cost" | "raw_cost") {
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
        "raw_draw" | "raw_read" => assert_eq!(error.code, "terminal_failed"),
        "setup" | "read" | "draw" | "spectrum_draw" => {
            assert!(error.message.contains(&format!("test {case} failure")))
        }
        _ => panic!("unknown case"),
    }
}

struct Owner(usize);
impl Owner {
    fn pull(&mut self) {
        self.0 += 1;
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        eprintln!("released after {} pulls", self.0);
    }
}

fn injected(case: String) -> Capture {
    let mut owner = Owner(0);
    Box::new(move |settings| {
        owner.pull();
        if case != "raw_cost" {
            eprintln!("pull {}", owner.0);
        }
        if owner.0 == 50
            && matches!(
                case.as_str(),
                "raw_fail" | "raw_replay_fail" | "raw_hold_fail"
            )
        {
            return Err(Error::Cleanup(
                Box::new(Error::Disconnected),
                Box::new(Error::Phase("stop", Box::new(Error::Timeout))),
            ));
        }
        Ok(super::device::raw(settings))
    })
}

fn device_dispatch(case: &str) {
    let mut opens = 0;
    let tokens = match case {
        "raw_sim" => vec!["scope".into(), "--simulate".into()],
        "raw_file" => vec!["scope".into(), "--input".into(), "missing.isds".into()],
        _ => vec!["scope".into(), "--device".into()],
    };
    let response = crate::dispatch(
        &tokens,
        || panic!(),
        |_| panic!(),
        |_, _| panic!(),
        || {
            opens += 1;
            eprintln!("open {opens}");
            match case {
                "raw_busy" => Err(Error::Busy),
                "raw_missing" => Err(Error::Missing),
                _ => Ok(injected(case.to_owned())),
            }
        },
    );
    assert_eq!(
        opens,
        usize::from(!matches!(case, "raw_sim" | "raw_file" | "raw_redirect"))
    );
    eprintln!("args={tokens:?} opens={opens}");
    let expected = match case {
        "raw_busy" => Some("device_busy"),
        "raw_missing" => Some("device_missing"),
        "raw_abort" => Some("recording_incomplete"),
        "raw_file" => Some("recording_io"),
        "raw_redirect" => Some("terminal_failed"),
        "raw_fail" | "raw_hold_fail" | "raw_replay_fail" => Some("disconnected"),
        _ => None,
    };
    assert_eq!(response.result.as_ref().err().map(|e| e.code), expected);
    if let Err(e) = &response.result {
        eprintln!("application status {}: {}", e.status(), e.message);
    }
    let mut out = vec![];
    let status = crate::report(response, &mut out, io::stderr());
    assert_eq!(
        status,
        std::process::ExitCode::from(u8::from(expected.is_some()))
    );
    assert!(out.is_empty());
}
