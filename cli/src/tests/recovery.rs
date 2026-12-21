use super::structured::{args, check, raw};
use super::*;
use isds_acquisition::{Frame, Settings, Simulator, Source, SourceError};

#[test]
fn injected_device_errors_keep_primary_code_and_allow_next_command() {
    for (error, code) in [
        (Error::Missing, "device_missing"),
        (Error::Busy, "device_busy"),
        (Error::WrongMode, "wrong_mode"),
        (Error::Timeout, "timeout"),
        (Error::ShortTransfer, "short_transfer"),
        (Error::Disconnected, "disconnected"),
    ] {
        let v = check(run(&args("measure --json"), || panic!(), |_| Err(error)), 1);
        assert_eq!(v["source"], "device");
        assert_eq!(v["error"]["code"], code);
        println!("injected measure status=1 stderr=empty {v}");
        check(run(&args("measure --json"), || panic!(), |s| Ok(raw(s))), 0);
    }
    let combined = Error::Cleanup(
        Box::new(Error::Phase("read", Box::new(Error::Timeout))),
        Box::new(Error::Disconnected),
    );
    let v = check(
        run(&args("capture --json"), || panic!(), |_| Err(combined)),
        1,
    );
    assert_eq!(v["error"]["code"], "timeout");
    assert_eq!(v["error"]["phases"][0], "read");
    assert_eq!(v["error"]["cleanup"][0]["code"], "disconnected");
    let v = check(
        run(
            &args("capture --json"),
            || panic!(),
            |s| {
                let mut frame = raw(s);
                frame.adc_codes.pop();
                Ok(frame)
            },
        ),
        1,
    );
    assert_eq!(v["error"]["code"], "invalid_frame");
}

struct ScriptedSource {
    inner: Simulator,
    pull_error: Option<SourceError>,
    stop_error: Option<SourceError>,
    events: Vec<&'static str>,
}

impl Source for ScriptedSource {
    fn capabilities(&self) -> isds_acquisition::Capabilities<'_> {
        self.inner.capabilities()
    }
    fn start(&mut self, s: Settings) -> Result<(), SourceError> {
        self.events.push("start");
        self.inner.start(s)
    }
    fn configure(&mut self, _: Settings) -> Result<(), SourceError> {
        panic!("unexpected reconfiguration")
    }
    fn pull(&mut self) -> Result<Frame, SourceError> {
        self.events.push("pull");
        self.pull_error
            .take()
            .map_or_else(|| self.inner.pull(), Err)
    }
    fn stop(&mut self) -> Result<(), SourceError> {
        self.events.push("stop");
        self.inner.stop()?;
        self.stop_error.take().map_or(Ok(()), Err)
    }
}

struct SlowWriter<'a>(&'a [&'static str], Vec<u8>);

impl Write for SlowWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        assert_eq!(self.0, ["start", "pull", "stop"]);
        std::thread::sleep(Duration::from_millis(1));
        self.1.write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn stop_after_one_pull_before_slow_output_and_recover_after_failures() {
    let settings = Settings {
        rate_hz: 1_000_000,
        samples_per_channel: 1600,
    };
    for (pull_error, stop_error, code) in [
        (Some(SourceError::Timeout), None, "timeout"),
        (
            Some(SourceError::ShortTransfer {
                expected_bytes: 2,
                actual_bytes: 1,
            }),
            None,
            "short_transfer",
        ),
        (None, Some(SourceError::Disconnected), "disconnected"),
        (
            Some(SourceError::Disconnected),
            Some(SourceError::Timeout),
            "disconnected",
        ),
    ] {
        let mut source = ScriptedSource {
            inner: Simulator::new(1),
            pull_error,
            stop_error,
            events: vec![],
        };
        let context = Context::inspect(&args("capture --simulate --json"));
        let v = check(
            Response {
                context,
                result: operation::acquire(&mut source, settings).map(Output::live),
            },
            1,
        );
        assert_eq!(source.events, ["start", "pull", "stop"]);
        assert_eq!(v["error"]["code"], code);
        if pull_error.is_some() && stop_error.is_some() {
            assert_eq!(v["error"]["cleanup"][0]["code"], "timeout");
        }
        source.events.clear();
        let result = operation::acquire(&mut source, settings).map(Output::live);
        let mut writer = SlowWriter(&source.events, vec![]);
        assert_eq!(
            report(Response { context, result }, &mut writer, Vec::new()),
            ExitCode::SUCCESS
        );
        assert!(writer.1.len() > 8192);
        println!(
            "{code}: start pull stop; recovered {:?} before slow output",
            source.events
        );
    }
}

struct FailedFlush(Vec<u8>);
impl Write for FailedFlush {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::other("flush failed"))
    }
}

#[test]
fn failed_output_never_appends_an_error_object() {
    check_output_failures(|| {
        run(
            &args("capture --simulate --samples 8 --json"),
            || panic!(),
            |_| panic!(),
        )
    });
}

pub(super) fn check_output_failures(invoke: impl Fn() -> Response) {
    let mut flush = FailedFlush(vec![]);
    let mut short = [0u8; 5];
    let mut slice = &mut short[..];
    for writer in [&mut flush as &mut dyn Write, &mut slice] {
        let mut err = vec![];
        assert_eq!(report(invoke(), writer, &mut err), ExitCode::from(4));
        assert!(String::from_utf8(err).unwrap().contains("output_failed"));
        check(invoke(), 0);
    }
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&flush.0).unwrap()["ok"],
        true
    );
    assert_eq!(short, flush.0[..5]);
}
