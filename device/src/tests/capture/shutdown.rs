use super::*;
use crate::protocol::timing::{Timing, Trace};
use std::{cell::Cell, time::Instant};

fn phase(name: &'static str, cause: Error) -> Error {
    Error::Phase(name, Box::new(cause))
}

fn combined(first: Error, second: Error) -> Error {
    Error::Cleanup(Box::new(first), Box::new(second))
}

#[test]
fn setup_expiry_before_read_or_on_matching_reply_still_allows_cleanup() {
    struct Expiring<'a> {
        script: Script,
        clock: &'a Cell<Instant>,
    }
    impl Expiring<'_> {
        fn expire_before_cleanup(&self) {
            // Only the two stop writes and their replies remain.
            if self.script.0.len() == 4 {
                self.clock.set(self.clock.get() + Duration::from_secs(5));
            }
        }
    }
    impl protocol::Transport for Expiring<'_> {
        fn write(&mut self, bytes: &[u8], timeout: Duration) -> Result<usize, Error> {
            let n = self.script.write(bytes, timeout)?;
            self.expire_before_cleanup();
            Ok(n)
        }
        fn read(&mut self, bytes: &mut [u8], timeout: Duration) -> Result<usize, Error> {
            let n = self.script.read(bytes, timeout)?;
            self.expire_before_cleanup();
            Ok(n)
        }
    }
    impl protocol::SampleTransport for Expiring<'_> {
        fn samples(&mut self, _: &mut [u8], _: Duration) -> Result<usize, Error> {
            panic!("expired setup must not request samples")
        }
    }
    for (index, name, target, command) in CHANGED_REPLIES {
        for read_reply in [false, true] {
            let mut script = Script::setup();
            script.0.truncate(index + usize::from(read_reply));
            script.stops();
            let clock = Cell::new(Instant::now());
            let timing = Timing {
                clock: Some(&clock),
                ..Timing::default()
            };
            let error = usb::claimed(
                Expiring {
                    script,
                    clock: &clock,
                },
                |p| protocol::capture_timed(p, Default::default(), timing),
                |p| {
                    assert!(p.script.0.is_empty());
                    Ok(())
                },
            )
            .unwrap_err();
            assert_eq!(error, phase(name, Error::Timeout));
            println!("{name} {target:02x}/{command:02x} read={read_reply} {error:?}");
        }
    }
}

fn replay() -> Script {
    // Reproduce the stop failures after a synthetic, fully acknowledged setup.
    let mut script = Script::setup();
    script.0.extend([
        Samples(vec![42; 36864]),
        Out(vec![2, 2, 16, 0, 0, 0, 0, 0]),
        Failure(Error::Timeout),
        WriteTimeout([2, 1, 16, 0, 0, 0, 0, 0]),
    ]);
    script
}

#[test]
fn full_read_then_missing_ch2_ack_and_ch1_write_timeout_withholds_frame() {
    for release in [Ok(()), Err(Error::Usb)] {
        let mut expected = combined(
            phase("CH2 off", Error::Timeout),
            phase("CH1 off", Error::Timeout),
        );
        if release.is_err() {
            expected = combined(expected, phase("release interface", Error::Usb));
        }
        let error = replay().execute(Default::default(), release).unwrap_err();
        assert_eq!(error, expected);
        println!("36864 bytes, CH2 write, ACK timeout, CH1 write timeout, release: {error}");
        let fresh = Script::complete(36864)
            .execute(Default::default(), Ok(()))
            .unwrap();
        assert_eq!(fresh.adc_codes.len(), 32768);
    }
}

struct Timed<'a> {
    script: Script,
    clock: &'a Cell<Instant>,
    // From the first sample read: expected allowance and simulated call cost in ms.
    calls: VecDeque<(u64, u64)>,
    sampling: Cell<bool>,
    before_stop_us: [u64; 2],
    attempts: Cell<usize>,
}

impl Timed<'_> {
    fn advance(&mut self, timeout: Duration) {
        if self.sampling.get() {
            let (expected, cost) = self.calls.pop_front().expect("extra transfer");
            assert_eq!(timeout, Duration::from_millis(expected));
            self.clock
                .set(self.clock.get() + Duration::from_millis(cost));
        }
    }
}

impl protocol::Transport for Timed<'_> {
    fn write(&mut self, data: &[u8], timeout: Duration) -> Result<usize, Error> {
        self.advance(timeout);
        self.script.write(data, timeout)
    }

    fn read(&mut self, data: &mut [u8], timeout: Duration) -> Result<usize, Error> {
        self.advance(timeout);
        self.script.read(data, timeout)
    }
}

impl protocol::SampleTransport for Timed<'_> {
    fn samples(&mut self, data: &mut [u8], timeout: Duration) -> Result<usize, Error> {
        self.advance(timeout);
        self.script.samples(data, timeout)
    }

    fn phase(&self, name: &'static str) {
        if name == "capture requested" {
            self.sampling.set(true);
        }
        if name.starts_with("attempt ") {
            let index = self.attempts.get();
            assert_eq!(name, ["attempt CH2 off", "attempt CH1 off"][index]);
            self.clock
                .set(self.clock.get() + Duration::from_micros(self.before_stop_us[index]));
            self.attempts.set(index + 1);
        }
    }
}

fn run(
    script: Script,
    calls: &[(u64, u64)],
    pauses: [u64; 2],
    release: Result<(), Error>,
    enabled: bool,
    sink: impl std::io::Write,
) -> Result<RawCapture, Error> {
    let clock = Cell::new(Instant::now());
    let port = Timed {
        script,
        clock: &clock,
        calls: calls.iter().copied().collect(),
        sampling: Cell::new(false),
        before_stop_us: pauses,
        attempts: Cell::new(0),
    };
    let released = Cell::new(false);
    let result = usb::deferred_trace(
        || {
            assert!(enabled && released.get());
            sink
        },
        |trace| {
            *trace = enabled.then(|| Trace::new(clock.get()));
            usb::claimed(
                port,
                |port| {
                    protocol::capture_timed(
                        port,
                        Default::default(),
                        Timing {
                            clock: Some(&clock),
                            trace: trace.as_mut(),
                            ..Default::default()
                        },
                    )
                },
                |port| {
                    assert!(port.script.0.is_empty() && port.calls.is_empty());
                    assert_eq!(port.attempts.get(), 2);
                    assert!(!released.replace(true));
                    release
                },
            )
        },
    );
    assert!(released.get());
    result
}

fn traced(
    script: Script,
    calls: &[(u64, u64)],
    pauses: [u64; 2],
) -> (Result<RawCapture, Error>, String) {
    let mut output = Vec::new();
    let result = run(script, calls, pauses, Ok(()), true, &mut output);
    let text = String::from_utf8(output).unwrap();
    if text.len() < 3000 {
        println!("{text}");
    }
    (result, text)
}

#[test]
fn transport_timeouts_consume_reserved_budgets_and_trace_only_metadata() {
    let calls = [(5000, 20), (1250, 0), (1250, 1250), (750, 750)];
    let (result, trace) = traced(replay(), &calls, [0, 0]);
    let expected = combined(
        phase("CH2 off", Error::Timeout),
        phase("CH1 off", Error::Timeout),
    );
    assert_eq!(result.unwrap_err(), expected);
    assert_eq!(
        trace,
        "\
usb t_us=0 phase=Request ep=01 OUT pending_bytes=36864 remaining_us=5000000 start
usb t_us=0 phase=Request ep=01 OUT pending_bytes=36864 remaining_us=5000000 complete bytes=8
usb t_us=0 phase=Samples ep=82 IN pending_bytes=36864 remaining_us=5000000 start
usb t_us=20000 phase=Samples ep=82 IN pending_bytes=0 remaining_us=4980000 complete bytes=36864
usb t_us=20000 phase=Stop2 ep=01 OUT pending_bytes=0 remaining_us=1250000 start
usb t_us=20000 phase=Stop2 ep=01 OUT pending_bytes=0 remaining_us=1250000 complete bytes=8
usb t_us=20000 phase=Stop2 ep=81 IN pending_bytes=0 remaining_us=1250000 start
usb t_us=1270000 phase=Stop2 ep=81 IN pending_bytes=0 remaining_us=0 transport_error=timeout
usb t_us=1270000 phase=Stop1 ep=01 OUT pending_bytes=0 remaining_us=750000 start
usb t_us=2020000 phase=Stop1 ep=01 OUT pending_bytes=0 remaining_us=0 transport_error=timeout\n"
    );
    let mut out = Vec::new();
    assert_eq!(
        run(replay(), &calls, [0, 0], Ok(()), false, &mut out).unwrap_err(),
        expected
    );
    assert!(out.is_empty());
    // A broken diagnostic destination after failed release cannot replace any error.
    assert_eq!(
        run(
            replay(),
            &calls,
            [0, 0],
            Err(Error::Usb),
            true,
            &mut [0u8; 0][..]
        )
        .unwrap_err(),
        combined(expected, phase("release interface", Error::Usb))
    );
}

fn data_then(steps: impl IntoIterator<Item = Step>) -> Script {
    let mut script = Script::setup();
    script
        .0
        .push_back(Samples((0..18432).flat_map(pair).collect()));
    script.0.extend(steps);
    script
}

fn stop(channel: u8) -> Step {
    Out(vec![2, channel, 16, 0, 0, 0, 0, 0])
}

fn ack(channel: u8) -> Step {
    In(vec![2, channel, 16, 1])
}

#[test]
fn delayed_reply_and_heartbeat_share_one_window_without_changing_data() {
    let script = || {
        data_then([
            stop(2),
            In(vec![0, 255, 254, 16]),
            Out(vec![0, 0, 254, 0, 0, 0, 2, 0]),
            ack(2),
            stop(1),
            ack(1),
        ])
    };
    let calls = [
        (5000, 7),
        (1250, 1),
        (1249, 100),
        (1149, 10),
        (1139, 1138),
        (751, 0),
        (751, 750),
    ];
    let (result, trace) = traced(script(), &calls, [0, 0]);
    let frame = result.unwrap();
    let plain = run(script(), &calls, [0, 0], Ok(()), false, std::io::sink()).unwrap();
    assert_eq!(frame.elapsed, Duration::from_millis(7));
    assert_eq!(frame.elapsed, plain.elapsed);
    assert_eq!(frame.settings, plain.settings);
    assert_eq!(frame.adc_codes, plain.adc_codes);
    assert_eq!(
        frame.adc_codes,
        (1028..17412).flat_map(pair).collect::<Vec<_>>()
    );
    assert!(
        trace.contains(
            "t_us=108000 phase=Stop2 ep=01 OUT pending_bytes=0 remaining_us=1149000 start"
        )
    );
    assert!(trace.ends_with("remaining_us=1000 complete bytes=4\n"));
}

#[test]
fn rejected_before_dispatch_and_expired_after_reply_are_distinct() {
    let (result, trace) = traced(
        data_then([stop(1), ack(1)]),
        &[(5000, 0), (750, 0), (750, 0)],
        [1250000, 0],
    );
    assert_eq!(result.unwrap_err(), phase("CH2 off", Error::Timeout));
    assert_eq!(trace.lines().filter(|s| s.contains("Stop2")).count(), 1);
    assert!(trace.contains("phase=Stop2 ep=01 OUT pending_bytes=0 remaining_us=0 deadline_before"));

    for pause in [749001, 750000] {
        let (result, trace) = traced(
            data_then([stop(2), ack(2)]),
            &[(5000, 0), (1250, 0), (1250, 1250)],
            [0, pause],
        );
        assert_eq!(
            result.unwrap_err(),
            combined(
                phase("CH2 off", Error::Timeout),
                phase("CH1 off", Error::Timeout)
            )
        );
        assert!(trace.contains("remaining_us=0 complete bytes=4\nusb t_us=1250000 phase=Stop2 ep=81 IN pending_bytes=0 remaining_us=0 deadline_after"));
        assert_eq!(trace.lines().filter(|s| s.contains("Stop1")).count(), 1);
        assert!(trace.ends_with(&format!(
            "remaining_us={} deadline_before\n",
            750000 - pause
        )));
        assert!(!trace.contains("transport_error"));
    }
    let (result, trace) = traced(
        data_then([stop(2), ack(2), stop(1), ack(1)]),
        &[(5000, 0), (1, 0), (1, 0), (751, 0), (751, 0)],
        [1249000, 0],
    );
    result.unwrap();
    assert!(trace.contains("phase=Stop2 ep=01 OUT pending_bytes=0 remaining_us=1000 start"));
}

#[test]
fn late_ch2_or_invalid_ch1_reply_is_terminal_and_redacted() {
    for reply in [ack(2), In(vec![2, 1, 16, 16]), In(b"PRIVATE".to_vec())] {
        let (result, trace) = traced(
            data_then([stop(2), Failure(Error::Timeout), stop(1), reply]),
            &[(5000, 0), (1250, 0), (1250, 1250), (750, 0), (750, 1)],
            [0, 0],
        );
        assert_eq!(
            result.unwrap_err(),
            combined(
                phase("CH2 off", Error::Timeout),
                phase("CH1 off", Error::Ack)
            )
        );
        assert!(
            !trace.contains("PRIVATE") && !trace.contains("50 52") && !trace.contains("status")
        );
        assert_eq!(trace.lines().count(), 12);
    }
}

#[test]
fn failed_drain_keeps_unread_bytes_and_reserves_both_stops() {
    let mut script = Script::setup();
    script.0.extend([
        Samples(vec![1; 512]),
        Failure(Error::Interrupted),
        Failure(Error::Timeout),
    ]);
    script.stops();
    let (result, trace) = traced(
        script,
        &[
            (5000, 0),
            (5000, 0),
            (500, 500),
            (750, 0),
            (750, 0),
            (1500, 0),
            (1500, 0),
        ],
        [0, 0],
    );
    assert_eq!(
        result.unwrap_err(),
        combined(
            phase("sample read", Error::Interrupted),
            phase("drain", Error::Timeout)
        )
    );
    assert!(trace.contains("phase=Drain ep=82 IN pending_bytes=36352 remaining_us=500000 start"));
    assert!(trace.contains("phase=Stop2 ep=01 OUT pending_bytes=36352 remaining_us=750000 start"));
}

#[test]
fn fragmented_samples_and_heartbeat_flood_preserve_final_stop_evidence() {
    let mut script = Script::setup();
    let mut calls = vec![(5000, 0); 144];
    script.0.extend((0..144).map(|_| Samples(vec![0; 256])));
    script.0.push_back(stop(2));
    calls.push((1250, 0));
    for i in 0..125 {
        script.0.extend([
            In(vec![0, 255, 254, 16]),
            Out(vec![0, 0, 254, 0, 0, 0, 2, 0]),
        ]);
        calls.extend([(1250 - 10 * i, 0), (1250 - 10 * i, 10)]);
    }
    script.0.extend([stop(1), ack(1)]);
    calls.extend([(750, 0), (750, 0)]);
    let (result, trace) = traced(script, &calls, [0, 0]);
    assert_eq!(result.unwrap_err(), phase("CH2 off", Error::Timeout));
    assert!(trace.starts_with("usb timing truncated\n"));
    assert!(trace.lines().count() <= 257);
    assert!(trace.contains("phase=Stop2 ep=81 IN pending_bytes=0 remaining_us=0 deadline_before"));
    assert!(
        trace.ends_with(
            "phase=Stop1 ep=81 IN pending_bytes=0 remaining_us=750000 complete bytes=4\n"
        )
    );
}

#[test]
fn slow_sink_runs_after_release_and_cannot_change_the_frame() {
    struct SlowSink(Vec<u8>);
    impl std::io::Write for SlowSink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if self.0.is_empty() {
                std::thread::sleep(Duration::from_millis(10));
            }
            self.0.write(bytes)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut sink = SlowSink(Vec::new());
    let mut script = Script::setup();
    script.0.extend((0..144).map(|_| Samples(vec![42; 256])));
    script.stops();
    let mut calls = vec![(5000, 0); 144];
    calls.extend([(1250, 0), (1250, 0), (2000, 0), (2000, 0)]);
    let frame = run(script, &calls, [0, 0], Ok(()), true, &mut sink).unwrap();
    assert_eq!(frame.adc_codes, vec![42; 32768]);
    assert!(sink.0.starts_with(b"usb timing truncated\n"));
}

#[test]
fn opaque_transport_errors_never_enter_the_timing_log() {
    let script = data_then([
        stop(2),
        Failure(phase("SECRET", Error::Usb)),
        stop(1),
        ack(1),
    ]);
    let (result, trace) = traced(
        script,
        &[(5000, 0), (1250, 0), (1250, 0), (2000, 0), (2000, 0)],
        [0, 0],
    );
    assert_eq!(
        result.unwrap_err(),
        phase("CH2 off", phase("SECRET", Error::Usb))
    );
    assert!(trace.contains("transport_error=usb") && !trace.contains("SECRET"));
}
