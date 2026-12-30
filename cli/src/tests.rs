use super::*;
use isds_device::protocol::{self, Transport};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

mod recovery;
mod replay;
mod structured;

// Synthetic 205C(1.1) layout from the Apple Silicon experiment. Unused bytes
// contain no unit data. The tail marker catches accidental raw output.
fn descriptor() -> Vec<u8> {
    let mut data = vec![0; 299];
    data[0] = 8;
    data[17..30].copy_from_slice(b"ISDS205C(1.1)");
    data[41] = 5;
    for (i, hz) in [1_000_000_u32, 4_000_000, 8_000_000, 16_000_000, 48_000_000]
        .iter()
        .enumerate()
    {
        data[42 + i * 4..46 + i * 4].copy_from_slice(&hz.to_be_bytes());
    }
    data[72..77].copy_from_slice(&[2, 1, 9, 5, 46]);
    data[79] = 4;
    data[291..].copy_from_slice(b"PRIVATE!");
    data
}

enum Step {
    Write(Vec<u8>),
    Read(Vec<u8>),
    ShortWrite,
    Fail(Error),
}

struct Script(VecDeque<Step>);

impl Script {
    fn new(parts: impl IntoIterator<Item = Vec<u8>>) -> Self {
        use Step::*;
        let sync = vec![255, 255, 255, 255, 255, 17, 34, 51, 68, 85];
        let mut steps = VecDeque::from([
            Write(sync.clone()),
            Read(sync),
            Write(vec![35, 81, 54, 26, 113]),
            Read(vec![1, 2, 3, 4, 5]),
            Write(vec![35, 81, 54, 26, 113, 1, 2, 3, 4, 5]),
        ]);
        steps.extend(parts.into_iter().map(Read));
        steps.extend([Write(vec![170]), Read(vec![170])]);
        Self(steps)
    }

    fn execute(&mut self) -> Result<Capabilities, Error> {
        let result = protocol::identify(self, Instant::now() + Duration::from_secs(5));
        assert!(self.0.is_empty(), "exchange ended early");
        result
    }

    fn next(&mut self, timeout: Duration) -> Step {
        assert!((1..=5000).contains(&timeout.as_millis()));
        self.0.pop_front().expect("unexpected transfer")
    }
}

impl Transport for Script {
    fn write(&mut self, bytes: &[u8], timeout: Duration) -> Result<usize, Error> {
        match self.next(timeout) {
            Step::Write(expected) => {
                assert_eq!(bytes, expected);
                Ok(bytes.len())
            }
            Step::ShortWrite => Ok(bytes.len() - 1),
            _ => panic!("unexpected write"),
        }
    }
    fn read(&mut self, bytes: &mut [u8], timeout: Duration) -> Result<usize, Error> {
        match self.next(timeout) {
            Step::Read(data) => {
                bytes[..data.len()].copy_from_slice(&data);
                Ok(data.len())
            }
            Step::Fail(error) => Err(error),
            _ => panic!("unexpected read"),
        }
    }
}

fn invoke(identify: impl FnOnce() -> Result<Capabilities, Error>, status: ExitCode) -> String {
    let mut out = Vec::new();
    let mut err = Vec::new();
    let result = run(&["identify".into()], identify, |_| {
        panic!("unexpected capture")
    });
    assert_eq!(report(result, &mut out, &mut err), status);
    if status == ExitCode::SUCCESS {
        assert!(err.is_empty());
        String::from_utf8(out).unwrap()
    } else {
        assert!(out.is_empty());
        let message = String::from_utf8(err).unwrap();
        assert!(message.starts_with("isds: ") && !message.contains("PRIVATE"));
        message
    }
}

fn invoke_capture(result: Result<RawCapture, Error>) -> Response {
    run(
        &["capture".into()],
        || panic!("unexpected identify"),
        |settings| {
            assert_eq!(settings.channels, [1, 2]);
            assert_eq!(settings.rate_hz, 1_000_000);
            assert_eq!(settings.samples_per_channel, 16384);
            result
        },
    )
}

#[test]
fn raw_csv_reports_every_pair_and_unknown_continuity() {
    let mut out = Vec::new();
    let mut err = Vec::new();
    let frame = RawCapture {
        scales: None,
        settings: CaptureSettings::default(),
        unverified_inputs: isds_device::UnverifiedInputs {
            requested_gain: "wide",
            requested_coupling: "DC",
        },
        elapsed: Duration::from_micros(17230),
        adc_codes: (0..16384).flat_map(|i| [i as u8, 255 - i as u8]).collect(),
    };
    assert_eq!(
        report(invoke_capture(Ok(frame)), &mut out, &mut err),
        ExitCode::SUCCESS
    );
    assert!(err.is_empty());
    let text = String::from_utf8(out).unwrap();
    let mut rows = text.lines();
    assert_eq!(
        rows.next(),
        Some(
            "# requested_rate_sa_s=1000000 samples_per_channel=16384 host_elapsed_us=17230 continuity=unknown requested_gain=wide gain=unverified requested_coupling=DC coupling=unverified"
        )
    );
    assert_eq!(rows.next(), Some("index,CH1_adc,CH2_adc"));
    for i in 0..16384 {
        assert_eq!(
            rows.next().unwrap(),
            format!("{i},{},{}", i % 256, 255 - i % 256)
        );
    }
    assert_eq!(rows.next(), None);
}

#[test]
fn alternate_capture_channels_drive_columns_and_broken_output_fails() {
    let frame = || RawCapture {
        scales: None,
        unverified_inputs: isds_device::UnverifiedInputs {
            requested_gain: "fixture",
            requested_coupling: "AC",
        },
        settings: CaptureSettings {
            channels: vec![3],
            rate_hz: 250000,
            samples_per_channel: 2,
        },
        elapsed: Duration::from_micros(12),
        adc_codes: vec![80, 81],
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    assert_eq!(
        report(invoke_capture(Ok(frame())), &mut out, &mut err),
        ExitCode::SUCCESS
    );
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "# requested_rate_sa_s=250000 samples_per_channel=2 host_elapsed_us=12 continuity=unknown requested_gain=fixture gain=unverified requested_coupling=AC coupling=unverified\nindex,CH3_adc\n0,80\n1,81\n"
    );
    assert_eq!(
        report(invoke_capture(Ok(frame())), &mut [0u8; 4][..], &mut err),
        ExitCode::from(4)
    );
    assert!(
        String::from_utf8(err)
            .unwrap()
            .contains("incomplete output")
    );
}

#[test]
fn failed_stops_emit_both_errors_without_csv() {
    let failure = Error::Cleanup(
        Box::new(Error::Phase("CH2 off", Box::new(Error::Timeout))),
        Box::new(Error::Phase("CH1 off", Box::new(Error::Timeout))),
    );
    let mut out = Vec::new();
    let mut err = Vec::new();
    assert_eq!(
        report(invoke_capture(Err(failure)), &mut out, &mut err),
        ExitCode::FAILURE
    );
    assert!(out.is_empty());
    let message = String::from_utf8(err).unwrap();
    assert!(message.starts_with("isds: CH2 off: transfer timed out"));
    assert!(message.contains("; cleanup: CH1 off: transfer timed out"));
}

#[test]
fn capture_errors_only_reach_stderr() {
    let invalid = run(
        &["capture".into(), "extra".into()],
        || panic!(),
        |_| panic!(),
    );
    assert_eq!(report(invalid, Vec::new(), Vec::new()), ExitCode::from(2));
    for result in [
        invoke_capture(Err(Error::Busy)),
        invoke_capture(Err(Error::Missing)),
        invoke_capture(Err(Error::WrongMode)),
        invoke_capture(Err(Error::Multiple)),
        invoke_capture(Err(Error::Interrupted)),
        invoke_capture(Err(Error::Phase("sample rate", Box::new(Error::Ack)))),
        invoke_capture(Err(Error::Phase("sample read", Box::new(Error::Timeout)))),
        invoke_capture(Err(Error::Phase("release interface", Box::new(Error::Usb)))),
    ] {
        let mut out = Vec::new();
        let mut err = Vec::new();
        assert_eq!(report(result, &mut out, &mut err), ExitCode::FAILURE);
        assert!(out.is_empty());
        assert!(String::from_utf8(err).unwrap().starts_with("isds: "));
    }
}

fn success(mut script: Script) {
    let output = invoke(|| script.execute(), ExitCode::SUCCESS);
    assert_eq!(
        output,
        "Model: ISDS205C(1.1)\nChannels: CH1, CH2\nAdvertised sample rates (Sa/s): 1000000, 4000000, 8000000, 16000000, 48000000\n"
    );
}

#[test]
fn every_split_completes_before_confirmation() {
    let data = descriptor();
    success(Script::new([
        data[..192].to_vec(),
        data[192..256].to_vec(),
        data[256..].to_vec(),
    ]));
    success(Script::new(data.iter().map(|&b| vec![b])));
    for i in 1..299 {
        success(Script::new([data[..i].to_vec(), data[i..].to_vec()]));
    }
}

fn failure(mut script: Script, expected: Error, hint: &str) {
    let message = invoke(
        || {
            let result = script.execute();
            assert_eq!(result.as_ref().unwrap_err(), &expected);
            result
        },
        ExitCode::FAILURE,
    );
    assert!(message.contains(hint), "{message}");
    success(Script::new([descriptor()]));
}

#[test]
fn unsupported_layout_never_receives_confirmation() {
    for offset in [0, 17, 28, 41, 42, 72, 79, 299] {
        let mut data = descriptor();
        if offset == 299 {
            data.push(0);
        } else {
            data[offset] ^= 1;
        }
        let mut script = Script::new([data]);
        script.0.truncate(6);
        if offset < 41 {
            failure(script, Error::Revision, "unsupported");
        } else {
            failure(script, Error::Layout, "layout");
        }
    }
}

#[test]
fn transfer_failures_stop_immediately_and_reach_stderr() {
    use Step::*;
    for (index, step, expected, hint) in [
        (0, ShortWrite, Error::ShortTransfer, "incomplete"),
        (1, Read(vec![0; 10]), Error::Echo, "echo"),
        (3, Read(vec![0; 4]), Error::Echo, "echo"),
        (6, Read(vec![]), Error::ShortTransfer, "incomplete"),
        (6, Fail(Error::Timeout), Error::Timeout, "timed out"),
        (6, Fail(Error::Usb), Error::Usb, "connection"),
        (8, Read(vec![171]), Error::Echo, "echo"),
    ] {
        let data = descriptor();
        let mut script = Script::new([data[..192].to_vec(), data[192..].to_vec()]);
        script.0.truncate(index);
        script.0.push_back(step);
        failure(script, expected, hint);
    }
    let mut empty = Script(VecDeque::new());
    assert_eq!(
        protocol::identify(&mut empty, Instant::now()),
        Err(Error::Timeout)
    );
}

#[test]
fn discovery_errors_suggest_recovery() {
    for (error, hint) in [
        (Error::Missing, "connection"),
        (Error::WrongMode, "Logic"),
        (Error::Multiple, "only one"),
        (Error::Busy, "close"),
    ] {
        assert!(invoke(|| Err(error), ExitCode::FAILURE).contains(hint));
    }
}

#[test]
fn settings_and_display_follow_capabilities_without_writes() {
    let mut script = Script::new([descriptor()]);
    let scope = script.execute().unwrap();
    assert_eq!(scope.validate(&[1, 2], 1_000_000), Ok(()));
    for channels in [&[][..], &[0], &[1, 1], &[3]] {
        assert_eq!(scope.validate(channels, 1_000_000), Err(Error::Channels));
    }
    assert_eq!(scope.validate(&[1], 2_000_000), Err(Error::Rate));
    let simulated = Capabilities {
        model: "Fixture".into(),
        channels: 1,
        advertised_hz: vec![250_000],
    };
    assert_eq!(simulated.validate(&[1], 250_000), Ok(()));
    assert_eq!(simulated.validate(&[2], 250_000), Err(Error::Channels));
    assert_eq!(simulated.validate(&[1], 1_000_000), Err(Error::Rate));
    assert_eq!(
        invoke(|| Ok(simulated), ExitCode::SUCCESS),
        "Model: Fixture\nChannels: CH1\nAdvertised sample rates (Sa/s): 250000\n"
    );
    assert!(script.0.is_empty());
}
