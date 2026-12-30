use super::*;
use crate::{Response, arguments::Context, report};
use isds_acquisition::{Source, SourceError};
use isds_device::{CaptureFailure, Error as Device};
use isds_session::{Error, Report, ShutdownError};
use serde_json::{Value, json};
use std::{fs, io, path::PathBuf, process::ExitCode};

fn path() -> PathBuf {
    std::env::temp_dir().join(format!("isds-save-{:x}", getrandom::u64().unwrap()))
}

fn request(path: &std::path::Path) -> Request {
    let args = [
        "record".into(),
        "--output".into(),
        path.to_str().unwrap().into(),
        "--frames".into(),
        "2".into(),
    ];
    Context::inspect(&args).parse(&args).unwrap()
}

fn simulate(r: &Request, settings: Settings, d: &mut Destination) -> Result<Interval, Failure> {
    let mut sim = Simulator::new(1);
    sim.start(settings).unwrap();
    collect(
        r,
        0,
        &AtomicBool::new(false),
        |_| Ok(sim.pull().unwrap()),
        |f| Ok(d.append(f)?),
        Duration::from_secs(1),
    )
}

#[test]
fn preflight_and_bad_names_never_start_acquisition() {
    let dir = path();
    fs::create_dir(&dir).unwrap();
    for (name, rate, expected) in [
        ("x", Some(3), "unsupported_settings"),
        ("plain/.", None, "invalid_arguments"),
        ("slash/", None, "invalid_arguments"),
        (".isds-0123456789abcdef.partial", None, "invalid_arguments"),
    ] {
        let mut r = request(&dir.join(name));
        r.rate = rate;
        let e = save(r, Backend::Device, |_, _, _| panic!("unexpected owner"))
            .err()
            .unwrap();
        assert_eq!(e.code, expected);
        assert_eq!(dir.read_dir().unwrap().count(), 0);
    }
    fs::remove_dir(dir).unwrap();
}

#[test]
fn stop_before_during_and_at_limit() {
    let mut r = request(&path());
    let stop = AtomicBool::new(true);
    let mut sim = Simulator::new(1);
    sim.start(r.simulator_settings()).unwrap();
    for (limit, expected) in [(None, "interrupted"), (None, "user"), (Some(1), "limit")] {
        r.frames = limit;
        let result = collect(
            &r,
            0,
            &stop,
            |n| {
                assert_eq!(n, 1);
                stop.store(true, Ordering::Relaxed);
                Ok(sim.pull().unwrap())
            },
            |_| Ok(()),
            Duration::from_secs(1),
        );
        assert_eq!(
            result.map(|i| i.reason).unwrap_or_else(|e| e.code),
            expected
        );
        stop.store(false, Ordering::Relaxed);
    }
}

#[test]
fn future_wait_repeats_only_the_expected_number_and_stops_on_fault() {
    for (error, code) in [
        (
            SharedError::Rejected(Rejection::Unavailable),
            "session_timeout",
        ),
        (SharedError::Rejected(Rejection::Expired), "capture_expired"),
        (SharedError::Rejected(Rejection::Failed), "session_failed"),
        (
            SharedError::Transport(Error::Malformed),
            "session_malformed",
        ),
        (SharedError::Transport(Error::Lost), "session_lost"),
    ] {
        let mut calls = 0;
        let mut error = Some(error);
        let start = Instant::now();
        let result = collect(
            &request(&path()),
            41,
            &AtomicBool::new(false),
            |n| {
                calls += 1;
                assert_eq!(n, 42);
                Err(error
                    .take()
                    .unwrap_or(SharedError::Rejected(Rejection::Unavailable)))
            },
            |_| panic!(),
            Duration::from_millis(20),
        );
        let e = result.err().unwrap();
        assert_eq!(e.code, code);
        if code != "session_timeout" {
            assert_eq!(calls, 1);
        }
        assert!(start.elapsed() < Duration::from_secs(1));
        println!("next=42 calls={calls} {code} elapsed={:?}", start.elapsed());
    }
}

fn compound(disconnect: bool) -> ShutdownError {
    let error = if disconnect {
        Device::Cleanup(
            Box::new(Device::Disconnected),
            Box::new(Device::Phase("channel off", Box::new(Device::Timeout))),
        )
    } else {
        Device::Timeout
    };
    ShutdownError {
        transport: disconnect.then_some(Error::Io),
        endpoint: Some(Error::Conflict),
        worker: Ok(Report {
            failure: Some(if disconnect {
                SourceError::CaptureFailed
            } else {
                SourceError::Timeout
            }),
            detail: Some(CaptureFailure::Device(Device::Phase(
                "pull",
                Box::new(error),
            ))),
            ..Report::default()
        }),
    }
}

#[test]
fn compound_shutdown_survives_cli_finalization_and_reporting() {
    for disconnect in [false, true] {
        for json_mode in [true, false] {
            let path = path();
            let result = save(request(&path), Backend::Device, |_, _, _| {
                shutdown::combine(
                    Err(SharedError::Rejected(Rejection::Failed).into()),
                    Err(compound(disconnect)),
                )
            });
            assert!(!path.exists());
            let mut context = Context::inspect(&["record".into()]);
            context.json = json_mode;
            let mut out = vec![];
            let mut err = vec![];
            assert_eq!(
                report(Response { context, result }, &mut out, &mut err),
                ExitCode::FAILURE
            );
            println!(
                "exit=1 stdout={} stderr={}",
                String::from_utf8_lossy(&out),
                String::from_utf8_lossy(&err)
            );
            if json_mode {
                assert!(err.is_empty());
                assert_eq!(out.iter().filter(|&&b| b == b'\n').count(), 1);
                let v: Value = serde_json::from_slice(&out).unwrap();
                let e = &v["error"];
                assert_eq!(
                    e["code"],
                    if disconnect {
                        "disconnected"
                    } else {
                        "timeout"
                    }
                );
                assert_eq!(e["phases"], json!(["pull"]));
                let cleanup = e["cleanup"].as_array().unwrap();
                assert_eq!(cleanup.len(), if disconnect { 3 } else { 1 });
                if disconnect {
                    assert_eq!(cleanup[0]["code"], "timeout");
                    assert_eq!(cleanup[0]["phases"], json!(["channel off"]));
                    assert_eq!(cleanup[1]["code"], "session_io");
                    assert_eq!(cleanup[1]["phases"], json!(["transport"]));
                }
                let endpoint = cleanup.last().unwrap();
                assert_eq!(endpoint["code"], "session_conflict");
                assert_eq!(endpoint["phases"], json!(["endpoint"]));
            } else {
                assert!(out.is_empty());
                let text = String::from_utf8(err).unwrap();
                assert!(
                    text.contains("pull:")
                        && text.contains("timed out")
                        && text.contains("endpoint: session_conflict")
                );
                if disconnect {
                    assert!(
                        text.contains("disconnected")
                            && text.contains("channel off:")
                            && text.contains("transport: session_io")
                    );
                }
            }
        }
    }
}

#[test]
fn write_failure_precedes_shutdown_and_abort_and_cannot_publish() {
    let dir = path();
    fs::create_dir(&dir).unwrap();
    let path = dir.join("trace");
    let result = save(request(&path), Backend::Simulated, |r, s, d| {
        simulate(r, s, d)?;
        let partial = dir.read_dir().unwrap().next().unwrap().unwrap().path();
        fs::remove_file(&partial).unwrap();
        fs::create_dir(&partial).unwrap();
        let full = isds_recording::Error::Io(io::ErrorKind::StorageFull.into());
        shutdown::combine(Err(full.into()), Err(compound(true)))
    });
    let error = serde_json::to_value(result.err().unwrap()).unwrap();
    println!("write and abort {error}");
    assert_eq!(error["code"], "recording_io");
    for (i, phase) in ["acquisition", "transport", "endpoint", "abort"]
        .iter()
        .enumerate()
    {
        assert_eq!(error["cleanup"][i]["phases"][0], *phase);
    }
    assert!(!path.exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failed_shutdown_after_last_append_never_publishes() {
    let path = path();
    let join = ShutdownError {
        transport: Some(Error::Io),
        worker: Err(Error::Lost),
        endpoint: Some(Error::Conflict),
    };
    for (shutdown, code) in [
        (Err(join), "session_io"),
        (
            Ok(Report {
                panicked: true,
                ..Report::default()
            }),
            "source_failed",
        ),
        (
            Ok(Report {
                cleanup: Some(SourceError::Disconnected),
                ..Report::default()
            }),
            "disconnected",
        ),
        (
            Ok(Report {
                detail: Some(CaptureFailure::Device(Device::ShortTransfer)),
                ..Report::default()
            }),
            "short_transfer",
        ),
    ] {
        let result = save(request(&path), Backend::Simulated, |r, s, d| {
            shutdown::combine(simulate(r, s, d), shutdown)
        });
        let error = serde_json::to_value(result.err().unwrap()).unwrap();
        println!("finalization {error}");
        assert_eq!(error["code"], code);
        if code == "session_io" {
            assert_eq!(error["phases"], json!(["transport"]));
            assert_eq!(error["cleanup"][0]["phases"], json!(["worker join"]));
            assert_eq!(error["cleanup"][0]["code"], "session_lost");
            assert_eq!(error["cleanup"][1]["code"], "session_conflict");
        }
        assert!(!path.exists());
    }
}

#[test]
fn report_failure_leaves_committed_destination() {
    struct Fail(bool);
    impl io::Write for Fail {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            if self.0 {
                Ok(b.len())
            } else {
                Err(io::Error::other("write"))
            }
        }
        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::other("flush"))
        }
    }
    for flush in [false, true] {
        let path = path();
        let result = save(request(&path), Backend::Simulated, simulate);
        let context = Context::inspect(&["record".into(), "--simulate".into(), "--json".into()]);
        let mut err = vec![];
        assert_eq!(
            report(Response { context, result }, Fail(flush), &mut err),
            ExitCode::from(4)
        );
        assert!(String::from_utf8(err).unwrap().contains("output_failed"));
        assert_eq!(
            isds_recording::Reader::open(fs::File::open(&path).unwrap())
                .unwrap()
                .validate()
                .unwrap(),
            2
        );
        fs::remove_file(path).unwrap();
    }
}
