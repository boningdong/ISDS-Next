use super::*;
use crate::arguments::{Backend, Command};
use isds_device::{CaptureOwner, Error, UnverifiedInputs};
use std::io::{self, Write};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

fn dispatch(
    args: &str,
    operation: impl FnOnce(Request, Option<Backend>) -> Result<Output, Failure>,
) -> crate::Response {
    let args = args
        .split_whitespace()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    assert_eq!(args[0], "repeat");
    crate::dispatch(&args, operation, |_, _| panic!(), |_, _| panic!())
}

#[test]
fn only_explicit_bounded_device_batches_reach_the_operation() {
    for suffix in [
        "",
        "--device",
        "--frames 1",
        "--frames 1 --device",
        "--device --frames",
        "--device --frames 1 --frames 1",
        "--device --device --frames 1",
        "--device --frames 1 --json",
        "--simulate --frames 2",
        "--device --frames 1 --simulate",
        "--device --frames 0",
        "--device --frames 101",
        "--device --frames +1",
        "--device --frames -1",
        "--device --frames 18446744073709551616",
        "--device --frames 1 --samples 1",
    ] {
        let response = dispatch(&format!("repeat {suffix}"), |_, _| {
            panic!("opened: {suffix}")
        });
        assert!(!response.context.json);
        assert_eq!(response.result.err().unwrap().status(), 2);
    }
    for count in [1, 100] {
        assert!(
            dispatch(&format!("repeat --device --frames {count}"), |r, source| {
                assert!(r.command == Command::Repeat && matches!(source, Some(Backend::Device)));
                assert_eq!(r.frames, Some(count));
                Ok(Output::Interactive)
            })
            .result
            .is_ok()
        );
    }
}

fn raw(index: u8) -> RawCapture {
    let mut adc_codes = Vec::with_capacity(32768);
    for i in 0..16384 {
        adc_codes.extend([index, if i % 1000 < 500 { 20 } else { 220 }]);
    }
    RawCapture {
        scales: None,
        settings: Default::default(),
        unverified_inputs: UnverifiedInputs {
            requested_gain: "wide",
            requested_coupling: "DC",
        },
        elapsed: Duration::from_micros(24000),
        adc_codes,
    }
}

struct Broken(bool);

impl Write for Broken {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.0 {
            Ok(data.len())
        } else {
            Err(io::ErrorKind::BrokenPipe.into())
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        Err(io::ErrorKind::BrokenPipe.into())
    }
}

#[test]
fn late_failure_and_output_errors_are_distinct() {
    for flush in [false, true] {
        let response = dispatch("repeat --device --frames 1", |_, _| {
            Ok(Output::Batch(vec![raw(1)]))
        });
        let mut err = Vec::new();
        assert_eq!(
            crate::report(response, Broken(flush), &mut err),
            std::process::ExitCode::from(4)
        );
        assert!(
            String::from_utf8(err)
                .unwrap()
                .contains("incomplete output")
        );
    }
    let error = failure(BatchFailure {
        attempted: 2,
        completed: 1,
        cancelled: true,
        cause: Some(Error::Cleanup(
            Box::new(Error::Interrupted),
            Box::new(Error::Timeout),
        )),
    });
    assert_eq!(error.code, "interrupted");
    assert!(
        error
            .message
            .contains("cancelled=true: USB transfer interrupted")
    );
    assert!(error.message.contains("cleanup: transfer timed out"));
}

// A separate process owns the signal handler. The parent supplies a fresh private
// working directory as HOME and observes stderr while stdout goes to a new file.
#[test]
#[ignore = "isolated subprocess only; see README"]
fn child() {
    use std::fs::File;
    let case = std::env::var("ISDS_REPEAT_CASE").unwrap();
    let home = std::env::current_dir().unwrap();
    assert_eq!(std::env::home_dir().unwrap(), home);
    assert!(home.join("fixture-home").is_file());
    let args = match case.as_str() {
        "signal" | "full" => "repeat --device --frames 100",
        "late" => "repeat --device --frames 2",
        "fresh" | "busy" | "attached" | "slow" => "repeat --device --frames 1",
        _ => panic!("unknown fixture"),
    };
    let shared = (case == "attached").then(|| {
        isds_session::fixture::raw(
            isds_acquisition::Settings {
                rate_hz: 1_000_000,
                samples_per_channel: 16384,
            },
            |_| Ok(raw(1)),
        )
        .unwrap()
    });
    let response = dispatch(args, |request, _| {
        execute(request, |_, count, stop| {
            assert!(!matches!(case.as_str(), "busy" | "attached"));
            assert!(matches!(CaptureOwner::acquire(), Err(Error::Busy)));
            let mut frames = Vec::new();
            for index in 1..=count as usize {
                eprintln!("batch frame={index} start");
                if case == "signal" && index == 2 {
                    let deadline = Instant::now() + Duration::from_secs(10);
                    while !stop.load(Ordering::Relaxed) {
                        assert!(Instant::now() < deadline);
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
                if case == "late" && index == 2 {
                    return Err(BatchFailure {
                        attempted: index,
                        completed: frames.len(),
                        cancelled: false,
                        cause: Some(Error::Phase("CH2 off", Box::new(Error::Timeout))),
                    });
                }
                frames.push(raw(index as u8));
                eprintln!("batch frame={index} complete");
                if stop.load(Ordering::Relaxed) {
                    return Err(BatchFailure {
                        attempted: index,
                        completed: frames.len(),
                        cancelled: true,
                        cause: None,
                    });
                }
            }
            Ok(frames)
        })
    });
    if let Some((host, client)) = shared {
        drop(client);
        host.unwrap().shutdown().unwrap();
    }
    let out = File::create_new(format!("{case}.csv")).unwrap();
    let status = if case == "slow" {
        crate::report(response, Stalled(out), io::stderr())
    } else {
        crate::report(response, out, io::stderr())
    };
    let expected = u8::from(matches!(
        case.as_str(),
        "signal" | "late" | "busy" | "attached"
    ));
    assert_eq!(status, std::process::ExitCode::from(expected));
    eprintln!("application exit={expected}");
    std::process::exit(expected.into());
}

struct Stalled(std::fs::File);

impl Write for Stalled {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.0.metadata()?.len() == 0 {
            let _owner = CaptureOwner::acquire().unwrap();
            eprintln!("reservation free at first write");
            std::thread::sleep(Duration::from_millis(100));
        }
        self.0.write(data)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}
