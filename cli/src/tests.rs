use super::*;
use isds_device::protocol::{self, Transport};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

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
    let result = run(&["identify".into()], identify);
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
