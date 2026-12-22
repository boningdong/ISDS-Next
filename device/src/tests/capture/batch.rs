use super::*;
use crate::BatchFailure;
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

fn script(count: usize, chunk: usize) -> Script {
    let data = descriptor();
    let mut script = Script::handshake(data[..63].to_vec());
    script.0.insert(6, In(data[63..192].to_vec()));
    script.0.insert(7, In(data[192..].to_vec()));
    for number in 0..count {
        script.0.extend(Script::setup().0.into_iter().skip(8));
        let wire: Vec<_> = (0..18432)
            .flat_map(pair)
            .map(|x| x ^ number as u8)
            .collect();
        script
            .0
            .extend(wire.chunks(chunk).map(|b| Samples(b.to_vec())));
        script.stops();
    }
    script
}

struct Port<'a> {
    script: Script,
    dropped: &'a Cell<bool>,
    log: RefCell<String>,
    stop: &'a AtomicBool,
    cancel_at: &'a str,
}

impl Port<'_> {
    fn event(&self, event: &str) {
        if self.cancel_at == event {
            self.stop.store(true, Ordering::Relaxed);
        }
        self.log.borrow_mut().push_str(event);
        self.log.borrow_mut().push('\n');
    }
}

impl Drop for Port<'_> {
    fn drop(&mut self) {
        self.dropped.set(true);
    }
}

impl protocol::Transport for Port<'_> {
    fn write(&mut self, bytes: &[u8], timeout: Duration) -> Result<usize, Error> {
        self.script.write(bytes, timeout)
    }
    fn read(&mut self, bytes: &mut [u8], timeout: Duration) -> Result<usize, Error> {
        self.script.read(bytes, timeout)
    }
}

impl protocol::SampleTransport for Port<'_> {
    fn samples(&mut self, bytes: &mut [u8], timeout: Duration) -> Result<usize, Error> {
        self.event("read");
        self.script.samples(bytes, timeout)
    }
    fn phase(&self, name: &'static str) {
        self.event(name);
    }
    fn diagnostic(&self, message: std::fmt::Arguments<'_>) {
        self.event(&message.to_string());
    }
}

fn run(
    script: Script,
    count: u64,
    cancel_at: &str,
    release: Result<(), Error>,
    tracing: bool,
) -> (Result<Vec<RawCapture>, BatchFailure>, String) {
    let dropped = Cell::new(false);
    let stop = AtomicBool::new(false);
    let mut log = String::new();
    let mut timing = Vec::new();
    let mut claims = 0;
    let mut releases = 0;
    let result = crate::batch::run(
        count,
        &stop,
        || {
            assert!(dropped.get() && tracing);
            &mut timing
        },
        |batch| {
            claims += 1;
            usb::claimed(
                Port {
                    script,
                    dropped: &dropped,
                    log: RefCell::default(),
                    stop: &stop,
                    cancel_at,
                },
                |port| batch.acquire(port, tracing),
                |port| {
                    releases += 1;
                    assert!(
                        port.script.0.is_empty(),
                        "{} steps left",
                        port.script.0.len()
                    );
                    log = port.log.take();
                    release
                },
            )
        },
    );
    assert_eq!((claims, releases, dropped.get()), (1, 1, true));
    log.push_str(&String::from_utf8(timing).unwrap());
    (result, log)
}

#[test]
fn one_claim_one_qualification_and_indexed_fresh_samples() {
    for count in [1, 2, 100] {
        let (result, log) = run(script(count, 4095), count as u64, "", Ok(()), true);
        let frames = result.unwrap();
        assert_eq!(frames.len(), count);
        assert_eq!(log.matches("gain qualification=true").count(), 1);
        assert_eq!(log.matches("matched status=01").count(), 12 * count);
        assert_eq!(log.matches("batch timing frame=").count(), count);
        assert!(!log.contains("truncated"));
        for (number, frame) in frames.iter().enumerate() {
            assert_eq!(frame.adc_codes.len(), 32768);
            assert_eq!(frame.adc_codes.capacity(), 36864 + 511);
            for (i, &bytes) in frame.adc_codes.as_chunks::<2>().0.iter().enumerate() {
                assert_eq!(bytes, pair(1028 + i).map(|x| x ^ number as u8));
            }
            for event in ["start", "complete"] {
                assert!(log.contains(&format!("batch frame={} {event}\n", number + 1)));
            }
        }
        if count == 2 {
            println!("{log}");
        }
    }
}

#[test]
fn bad_limit_or_prior_cancellation_never_opens_and_failed_open_never_releases() {
    for n in [0, 101, u64::MAX, 1] {
        let error =
            crate::batch::run(n, &AtomicBool::new(n == 1), Vec::new, |_| panic!()).unwrap_err();
        assert_eq!(error.cancelled, n == 1);
        assert_eq!(error.cause.is_some(), n != 1);
        assert_eq!(error.attempted, 0);
    }
    let error =
        crate::batch::run(2, &AtomicBool::new(false), Vec::new, |_| Err(Error::Busy)).unwrap_err();
    assert_eq!(error.cause, Some(Error::Busy));
    assert_eq!(error.completed, 0);
}

#[test]
fn cancellation_finishes_admitted_frame_only() {
    for (event, done, limit) in [
        ("gain qualification=true", 0, 3),
        ("scope start", 1, 3),
        ("read", 1, 3),
        ("attempt CH2 off", 1, 3),
        ("batch frame=2 complete", 2, 3),
        ("batch frame=3 complete", 3, 3),
    ] {
        let (result, log) = run(script(done, 36864), limit, event, Ok(()), false);
        let error = result.unwrap_err();
        println!("{event}: {error:?}");
        assert!(error.cancelled && error.cause.is_none());
        assert_eq!((error.attempted, error.completed), (done, done));
        assert!(!log.contains("batch timing"));
    }
}

#[test]
fn failures_end_the_batch_even_with_concurrent_cancellation() {
    for done in 0..3 {
        for fault in 0..9 {
            let mut s = script(done, 36864);
            let mut bad = Script::setup();
            let expected = match fault {
                0..=2 => {
                    bad.0.truncate(18);
                    bad.0[17] = match fault {
                        0 => Failure(Error::Timeout),
                        1 => In(vec![2, 1, 8, 1]),
                        _ => In(vec![2, 255, 8, 16]),
                    };
                    bad.stops();
                    "sample rate"
                }
                3 => {
                    bad.0.truncate(15);
                    bad.0[14] = ShortWrite;
                    bad.stops();
                    "channel enable"
                }
                4..=6 => {
                    bad.0.extend([
                        Samples(vec![1]),
                        match fault {
                            4 => Samples(vec![]),
                            5 => Samples(vec![0; 36864]),
                            _ => Failure(Error::Disconnected),
                        },
                        Failure(Error::Timeout),
                    ]);
                    bad.stops();
                    "sample read"
                }
                _ => {
                    bad.0.push_back(Samples(vec![0; 36864]));
                    bad.stops();
                    if fault == 7 {
                        bad.0[33] = Failure(Error::Timeout);
                    }
                    bad.0[35] = Failure(Error::Interrupted);
                    if fault == 7 { "CH2 off" } else { "CH1 off" }
                }
            };
            s.0.extend(bad.0.into_iter().skip(8));
            let event = if fault == 6 && done == 0 { "read" } else { "" };
            let (result, log) = run(s, 3, event, Err(Error::Usb), true);
            let e = result.unwrap_err();
            println!("fault {fault}: {e:?}");
            assert_eq!((e.attempted, e.completed), (done + 1, done));
            assert_eq!(e.cancelled, !event.is_empty());
            let message = e.cause.unwrap().to_string();
            assert!(message.starts_with(expected) && message.contains("release interface"));
            if (4..=6).contains(&fault) {
                assert!(message.contains("drain"));
                assert!(log.contains("phase=Drain ep=82 IN pending_bytes=36863"));
            }
            if fault == 7 {
                assert!(message.contains("CH1 off"));
            }
        }
    }
    let e = run(script(2, 36864), 2, "", Err(Error::Usb), true)
        .0
        .unwrap_err();
    assert_eq!(e.completed, 2);
    assert!(
        e.cause
            .unwrap()
            .to_string()
            .starts_with("release interface")
    );
    assert!(run(script(1, 36864), 1, "", Ok(()), false).0.is_ok());
}

#[test]
fn truncated_trace_keeps_last_failure_and_both_stops() {
    let mut s = Script::setup();
    s.0.extend((0..100).map(|_| Samples(vec![0])));
    s.0.extend([Failure(Error::Timeout), Samples(vec![0; 36764])]);
    s.stops();
    let (result, log) = run(s, 2, "", Ok(()), true);
    assert!(result.is_err());
    assert!(log.matches("usb t_us=").count() <= 256);
    for text in [
        "usb timing truncated",
        "transport_error=timeout",
        "phase=Stop2",
        "phase=Stop1",
    ] {
        assert!(log.contains(text));
    }
}

#[test]
#[ignore = "run separately for matched one and hundred frame cost"]
fn batch_cost() {
    let count: usize = std::env::var("ISDS_TEST_COUNT").unwrap().parse().unwrap();
    assert!([1, 100].contains(&count));
    let s = script(count, 36864);
    let start = Instant::now();
    let frames = run(s, count as u64, "", Ok(()), false).0.unwrap();
    let elapsed = start.elapsed();
    println!(
        "count={count} total_us={} mean_us={} capacity={} event_size={} frame_size={}",
        elapsed.as_micros(),
        elapsed.as_micros() / count as u128,
        frames.iter().map(|f| f.adc_codes.capacity()).sum::<usize>(),
        std::mem::size_of::<protocol::timing::Observation>(),
        std::mem::size_of::<RawCapture>()
    );
}
