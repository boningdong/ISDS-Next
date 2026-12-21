use super::*;
use crate::{arguments::Context, dispatch, report};
use isds_acquisition::{Capabilities, SourceError};
use isds_recording::Reader;
use std::{fs, io, path::PathBuf, process::ExitCode};

fn path() -> PathBuf {
    std::env::temp_dir().join(format!("isds-test-{:x}", getrandom::u64().unwrap()))
}

fn request(path: &std::path::Path) -> Request {
    Request {
        capture_id: None,
        command: crate::arguments::Command::Record,
        rate: None,
        samples: None,
        channel: None,
        output: Some(path.to_str().unwrap().into()),
        frames: Some(2),
        input: None,
        frame: None,
        measure: false,
    }
}

#[test]
fn stop_before_during_and_at_limit() {
    let mut sim = Simulator::new(1);
    sim.start(Settings {
        rate_hz: 1_000_000,
        samples_per_channel: 1,
    })
    .unwrap();
    let stop = AtomicBool::new(true);
    assert_eq!(
        collect(None, &stop, |_| panic!(), |_| panic!())
            .unwrap_err()
            .code,
        "interrupted"
    );
    for (during_pull, limit, reason) in [
        (true, None, "user"),
        (false, None, "user"),
        (true, Some(1), "limit"),
        (false, Some(1), "limit"),
    ] {
        stop.store(false, Ordering::Relaxed);
        let mut written = 0;
        let observed = collect(
            limit,
            &stop,
            |number| {
                assert_eq!(number, 1);
                stop.store(during_pull, Ordering::Relaxed);
                Ok(sim.pull().unwrap())
            },
            |_| {
                written += 1;
                stop.store(true, Ordering::Relaxed);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!((written, observed), (1, reason));
        println!("during_pull={during_pull} limit={limit:?} written={written} reason={observed}");
    }
}

#[test]
fn slow_sink_and_frozen_preview_keep_all_source_ids() {
    for frozen in [true, false] {
        let mut sim = Simulator::new(1);
        sim.start(Settings {
            rate_hz: 1_000_000,
            samples_per_channel: 20,
        })
        .unwrap();
        let mut source = vec![];
        let mut preview = vec![];
        let mut w = isds_recording::Writer::begin(vec![]).unwrap();
        collect(
            Some(30),
            &AtomicBool::new(false),
            |_| {
                let frame = sim.pull().unwrap();
                source.push(frame.metadata().id);
                Ok(frame)
            },
            |frame| {
                std::thread::sleep(std::time::Duration::from_millis(1));
                w.append(frame).unwrap();
                if !frozen && frame.metadata().id.number.is_multiple_of(10) {
                    preview.push(frame.metadata().id.number);
                }
                Ok(())
            },
        )
        .unwrap();
        let (bytes, count) = w.finish().unwrap();
        assert_eq!(count, 30);
        let mut reader = Reader::open(bytes.as_slice()).unwrap();
        let mut ids = vec![];
        while let Some(frame) = reader.next_frame().unwrap() {
            ids.push(frame.metadata().id);
        }
        assert_eq!(source, ids);
        assert_eq!(preview, if frozen { vec![] } else { vec![10, 20, 30] });
        println!("source=1..30 decoded=1..30 preview={preview:?}");
    }
}

#[test]
fn unusable_destinations_never_acquire_device() {
    type Capture = fn(CaptureSettings) -> Result<RawCapture, Error>;
    let dir = path();
    fs::create_dir(&dir).unwrap();
    for name in ["plain/.", "slash/", ".isds-0123456789abcdef.partial"] {
        let result = record(
            request(&dir.join(name)),
            Backend::Device,
            &AtomicBool::new(false),
            || -> Result<Capture, Error> { panic!("unexpected owner request") },
        );
        assert_eq!(result.err().unwrap().code, "invalid_arguments");
        assert_eq!(dir.read_dir().unwrap().count(), 0);
    }
    fs::remove_dir(dir).unwrap();
}

#[test]
fn device_preflight_ownership_and_failure_cleanup() {
    let path = path();
    let stop = AtomicBool::new(false);
    for (args, expected, code) in [
        ("--samples 1", 0, "unsupported_settings"),
        ("--rate 3", 0, "unsupported_settings"),
        ("", 1, "device_busy"),
        ("--frames 2", 1, "device_missing"),
    ] {
        let mut calls = 0;
        let mut tokens = vec![
            "record".to_string(),
            "--output".into(),
            path.to_str().unwrap().into(),
            "--json".into(),
        ];
        tokens.extend(args.split_whitespace().map(String::from));
        let response = dispatch(
            &tokens,
            |_, _| panic!(),
            |r, b| {
                record(r, b, &stop, || {
                    calls += 1;
                    Err::<fn(CaptureSettings) -> Result<RawCapture, Error>, _>(if args.is_empty() {
                        Error::Busy
                    } else {
                        Error::Missing
                    })
                })
            },
            || panic!("unexpected scope owner"),
        );
        let mut out = vec![];
        let mut err = vec![];
        assert_eq!(
            report(response, &mut out, &mut err),
            ExitCode::from(if expected == 0 { 3 } else { 1 })
        );
        assert!(err.is_empty());
        let json: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(json["error"]["code"], code);
        assert_eq!(calls, expected);
        assert!(!path.exists());
        println!("owner calls={calls} {json}");
    }
    for (error, code, cleanup) in [
        (Error::Timeout, "timeout", false),
        (Error::ShortTransfer, "short_transfer", false),
        (Error::Disconnected, "disconnected", false),
        (
            Error::Cleanup(Box::new(Error::Timeout), Box::new(Error::Usb)),
            "timeout",
            true,
        ),
    ] {
        let mut failure = Some(error);
        let mut pulls = 0;
        let result = record(request(&path), Backend::Device, &stop, || {
            Ok(|settings| {
                pulls += 1;
                if pulls == 2 {
                    return Err(failure.take().unwrap());
                }
                Ok(raw(settings))
            })
        });
        let e = result.err().unwrap();
        assert_eq!(e.code, code);
        if cleanup {
            assert_eq!(
                serde_json::to_value(&e).unwrap()["cleanup"][0]["code"],
                "usb_failed"
            );
        }
        println!("pulls={pulls} {}", serde_json::to_string(&e).unwrap());
        assert_eq!(pulls, 2);
        assert!(!path.exists());
    }
    record(request(&path), Backend::Device, &stop, || {
        Ok(|s| Ok(raw(s)))
    })
    .unwrap();
    let mut reader = Reader::open(fs::File::open(&path).unwrap()).unwrap();
    for i in 1..=2 {
        let frame = reader.next_frame().unwrap().unwrap();
        assert_eq!(frame.metadata().id.number, i);
        assert_eq!(frame.metadata().id.origin, isds_acquisition::Origin::Device);
    }
    assert_eq!(reader.validate().unwrap(), 2);
    fs::remove_file(path).unwrap();
}

#[test]
fn failed_append_releases_staging_and_reports_primary_and_cleanup() {
    let path = path();
    let settings = request(&path).simulator_settings();
    let mut source = Simulator::new(1);
    source.start(settings).unwrap();
    let mut pulls = 0;
    let result = save(request(&path), settings, vec![1, 2], |run| {
        collect(
            run.limit,
            &AtomicBool::new(false),
            |_| {
                pulls += 1;
                Ok(source.pull().unwrap())
            },
            |frame| {
                run.destination.append(frame)?;
                Err(isds_recording::Error::Io(io::ErrorKind::StorageFull.into()).into())
            },
        )
    });
    source.stop().unwrap();
    let error = result.err().unwrap();
    assert_eq!(error.code, "recording_io");
    assert_eq!(pulls, 1);
    assert!(!path.exists());
    let cleanup = Failure::from(isds_recording::FileError::Cleanup {
        primary: Some(Box::new(isds_recording::FileError::Exists)),
        staging: path.with_extension("partial"),
        committed: None,
        error: io::Error::other("injected"),
    });
    assert_eq!(cleanup.code, "recording_exists");
    assert_eq!(
        serde_json::to_value(&cleanup).unwrap()["cleanup"][0]["code"],
        "recording_io"
    );
    let committed = Failure::from(isds_recording::FileError::Cleanup {
        primary: None,
        staging: path.with_extension("partial"),
        committed: Some(path),
        error: io::Error::other("injected"),
    });
    assert!(committed.message.contains("already committed"));
    assert_eq!(
        Failure::from(isds_recording::Error::Invalid).code,
        "recording_invalid"
    );
}

fn raw(settings: CaptureSettings) -> RawCapture {
    RawCapture {
        settings,
        unverified_inputs: isds_device::UnverifiedInputs {
            requested_gain: "wide",
            requested_coupling: "DC",
        },
        elapsed: std::time::Duration::from_nanos(1),
        adc_codes: vec![42; 32768],
    }
}

struct Fake {
    sim: Simulator,
    fault: &'static str,
    events: Vec<&'static str>,
}

impl Source for Fake {
    fn capabilities(&self) -> Capabilities<'_> {
        Capabilities {
            channels: &[1, 2],
            rates_hz: &[1_000_000],
            max_samples_per_channel: 16384,
        }
    }
    fn start(&mut self, s: Settings) -> Result<(), SourceError> {
        self.events.push("start");
        if self.fault == "start" {
            return Err(SourceError::Disconnected);
        }
        self.sim.start(s)
    }
    fn configure(&mut self, _: Settings) -> Result<(), SourceError> {
        panic!()
    }
    fn pull(&mut self) -> Result<Frame, SourceError> {
        self.events.push("pull");
        if self.fault == "both" {
            return Err(SourceError::Timeout);
        }
        let frame = self.sim.pull()?;
        if self.fault == "sink" {
            let mut channels = frame.channels().to_vec();
            channels[0].label = "X".repeat(4097);
            return Frame::new(frame.metadata().clone(), channels)
                .map_err(SourceError::InvalidFrame);
        }
        Ok(frame)
    }
    fn stop(&mut self) -> Result<(), SourceError> {
        self.events.push("stop");
        self.sim.stop()?;
        if self.fault.is_empty() {
            Ok(())
        } else {
            Err(SourceError::Disconnected)
        }
    }
}

#[test]
fn start_sink_pull_stop_failures_and_early_cancel() {
    let path = path();
    for (fault, code, events) in [
        ("start", "disconnected", "start"),
        ("both", "timeout", "start pull stop"),
        ("sink", "recording_limit", "start pull stop"),
        ("stop", "disconnected", "start pull pull stop"),
        ("", "interrupted", "start stop"),
    ] {
        let mut source = Fake {
            sim: Simulator::new(5),
            fault,
            events: vec![],
        };
        let e = simulated(
            request(&path),
            &AtomicBool::new(fault.is_empty()),
            &mut source,
        )
        .err()
        .unwrap();
        assert_eq!(source.events.join(" "), events);
        assert_eq!(e.code, code);
        let json = serde_json::to_value(e).unwrap();
        if matches!(fault, "both" | "sink") {
            assert_eq!(json["cleanup"][0]["code"], "disconnected");
        }
        println!("{events} {json}");
        assert!(!path.exists());
        source.fault = "";
        simulated(request(&path), &AtomicBool::new(false), &mut source).unwrap();
        fs::remove_file(&path).unwrap();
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
        let result = record(
            request(&path),
            Backend::Simulated,
            &AtomicBool::new(false),
            || Ok(|_| panic!()),
        );
        let context = Context::inspect(&["record".into(), "--simulate".into(), "--json".into()]);
        let mut err = vec![];
        assert_eq!(
            report(crate::Response { context, result }, Fail(flush), &mut err),
            ExitCode::from(4)
        );
        assert!(String::from_utf8(err).unwrap().contains("output_failed"));
        assert_eq!(
            Reader::open(fs::File::open(&path).unwrap())
                .unwrap()
                .validate()
                .unwrap(),
            2
        );
        fs::remove_file(path).unwrap();
    }
}
