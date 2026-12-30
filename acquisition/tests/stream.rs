use isds_acquisition::*;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};

const FAST: Settings = Settings {
    rate_hz: 100,
    samples_per_channel: 4,
};
const SLOW: Settings = Settings { rate_hz: 1, ..FAST };
const LIMIT: Duration = Duration::from_millis(500);

fn wait_for(mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < Duration::from_secs(2));
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn simulator_preserves_samples_and_applies_changes_between_pulls() {
    let mut stream = Stream::new(Simulator::new(42)).unwrap();
    let settings = Settings {
        rate_hz: 1_000_000,
        samples_per_channel: 65_536,
    };
    let bad = Settings {
        samples_per_channel: 65_537,
        ..settings
    };
    let err = |e| Err(StreamError::Source(e));
    assert_eq!(stream.start(bad), err(SourceError::InvalidCount));
    assert_eq!(stream.configure(settings), err(SourceError::Stopped));
    stream.start(settings).unwrap();
    assert_eq!(stream.start(settings), err(SourceError::AlreadyRunning));
    assert_eq!(stream.configure(FAST), err(SourceError::UnsupportedRate));
    wait_for(|| stream.stats().pending);
    let delivery = stream.take().unwrap().unwrap();
    let mut direct = Simulator::new(42);
    direct.start(settings).unwrap();
    for _ in 0..delivery.skipped {
        direct.pull().unwrap();
    }
    assert_eq!(delivery.frame, direct.pull().unwrap());
    for channel in delivery.frame.channels() {
        let Samples::Volts(values) = &channel.samples else {
            panic!()
        };
        assert_eq!(values.capacity(), 65_536);
    }

    let shorter = Settings {
        samples_per_channel: 32_768,
        ..settings
    };
    wait_for(|| stream.stats().pending);
    stream.configure(shorter).unwrap();
    assert_eq!(stream.stats().cleared, 1);
    wait_for(|| stream.stats().pending);
    let next = stream.take().unwrap().unwrap();
    let meta = next.frame.metadata();
    assert_eq!(meta.applied, Some(shorter));
    assert_eq!(meta.preceding, Boundary::Continuous);
    assert_eq!(meta.first_index, Some((meta.id.number - 1) * 65_536));
    assert_eq!(
        next.skipped,
        meta.id.number - delivery.frame.metadata().id.number - 1
    );
    println!("count change: {meta:?}");

    let faster = Settings {
        rate_hz: 4_000_000,
        ..settings
    };
    stream.configure(faster).unwrap();
    wait_for(|| stream.stats().pending);
    let changed = stream.take().unwrap().unwrap();
    let meta = changed.frame.metadata();
    println!("rate change: {meta:?}");
    assert_eq!(meta.applied, Some(faster));
    assert_eq!(meta.first_index, Some(0));
    assert_eq!(meta.preceding, Boundary::Discontinuity);
    wait_for(|| stream.stats().pending);
    stream.stop().unwrap();
    let stopped = stream.stats();
    assert!(!stopped.running && !stopped.pending);
    assert_eq!(stream.stop(), err(SourceError::Stopped));
    assert!(stream.take().unwrap().is_none());
    assert_eq!(stream.stats(), stopped);
    stream.start(settings).unwrap();
    wait_for(|| stream.stats().pending);
    let restarted = stream.take().unwrap().unwrap();
    let meta = restarted.frame.metadata();
    println!("restart: {meta:?} after {stopped:?}");
    assert_eq!(meta.id.number, stopped.produced + 1);
    assert_eq!(meta.first_index, Some(0));
    assert_eq!(meta.preceding, Boundary::Discontinuity);
    stream.stop().unwrap();
}

type Step = Result<Frame, SourceError>;

#[derive(Default, Clone)]
struct Resource {
    held: Arc<AtomicBool>,
    events: Arc<Mutex<Vec<&'static str>>>,
}

struct Script {
    resource: Resource,
    steps: Receiver<Step>,
    entered: Sender<()>,
    cleanup: Result<(), SourceError>,
    panic_at: Option<&'static str>,
}

impl Resource {
    fn open(&self, cleanup: Result<(), SourceError>) -> (Stream, Sender<Step>, Receiver<()>) {
        self.open_with_panic(cleanup, None)
    }

    fn open_with_panic(
        &self,
        cleanup: Result<(), SourceError>,
        panic_at: Option<&'static str>,
    ) -> (Stream, Sender<Step>, Receiver<()>) {
        assert!(!self.held.swap(true, Ordering::SeqCst));
        let (send, steps) = mpsc::channel();
        let (entered, pulls) = mpsc::channel();
        let source = Script {
            resource: self.clone(),
            steps,
            entered,
            cleanup,
            panic_at,
        };
        (Stream::new(source).unwrap(), send, pulls)
    }

    fn log(&self, event: &'static str) {
        self.events.lock().unwrap().push(event);
    }
}

impl Drop for Script {
    fn drop(&mut self) {
        self.resource.log("release");
        self.resource.held.store(false, Ordering::SeqCst);
        assert_ne!(self.panic_at, Some("release"), "injected release panic");
    }
}

impl Source for Script {
    fn capabilities(&self) -> Capabilities<'_> {
        Capabilities {
            channels: &[7],
            rates_hz: &[1, 100],
            max_samples_per_channel: 4,
        }
    }

    fn start(&mut self, settings: Settings) -> Result<(), SourceError> {
        self.resource.log("start");
        self.capabilities().validate(settings)
    }

    fn configure(&mut self, settings: Settings) -> Result<(), SourceError> {
        self.resource.log("configure");
        self.capabilities().validate(settings)
    }

    fn pull(&mut self) -> Step {
        self.resource.log("pull");
        self.entered
            .send(())
            .map_err(|_| SourceError::Disconnected)?;
        self.steps
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| SourceError::Timeout)?
    }

    fn stop(&mut self) -> Result<(), SourceError> {
        self.resource.log("stop");
        assert_ne!(self.panic_at, Some("stop"), "injected stop panic");
        self.cleanup
    }
}

fn fixture(number: u64, settings: Settings) -> Frame {
    let (preceding, within) = match number {
        2 => (Boundary::Unknown, Continuity::Unknown),
        5 => (Boundary::Discontinuity, Continuity::Breaks(vec![1, 3])),
        _ => (Boundary::Continuous, Continuity::Continuous),
    };
    let adc = number == 2;
    let input = InputSettings {
        gain: "x2".into(),
        coupling: "AC".into(),
    };
    Frame::new(
        Metadata {
            id: CaptureId {
                origin: Origin::Simulated,
                session: 19,
                number,
            },
            requested: settings,
            applied: (!adc).then_some(settings),
            first_index: (!adc).then_some(33),
            host_elapsed: Some(Duration::from_micros(47)),
            preceding,
            within,
        },
        vec![Channel {
            id: 7,
            label: "probe".into(),
            requested: Some(input.clone()),
            applied: (!adc).then_some(input),
            samples: if adc {
                Samples::AdcCodes(vec![0, 1, 88, 255])
            } else {
                Samples::Volts(vec![-0.8, 0., 1.2, 2.])
            },
        }],
    )
    .unwrap()
}

#[test]
fn latest_only_counts_sparse_overwrites_gaps_and_transition_discards() {
    let resource = Resource::default();
    let (mut stream, steps, pulls) = resource.open(Ok(()));
    stream.start(FAST).unwrap();
    for id in [2, 5, 9, 10, 15] {
        pulls.recv_timeout(LIMIT).unwrap();
        if id == 5 || id == 10 {
            let delivery = stream.take().unwrap().unwrap();
            let (expected, skipped) = if id == 5 { (2, 0) } else { (9, 1) };
            assert_eq!(delivery.frame, fixture(expected, FAST));
            assert_eq!(delivery.skipped, skipped);
        }
        steps.send(Ok(fixture(id, FAST))).unwrap();
    }
    wait_for(|| stream.stats().produced == 5);
    let ledger = StreamStats {
        running: true,
        produced: 5,
        taken: 2,
        overwritten: 2,
        pending: true,
        boundary_gaps: 1,
        internal_breaks: 2,
        unknown_boundaries: 1,
        unknown_interiors: 1,
        ..Default::default()
    };
    assert_eq!(stream.stats(), ledger);
    stream.configure(SLOW).unwrap();
    steps.send(Ok(fixture(20, SLOW))).unwrap();
    wait_for(|| stream.stats().pending);
    assert_eq!(
        stream.configure(Settings {
            samples_per_channel: 0,
            ..SLOW
        }),
        Err(StreamError::Source(SourceError::InvalidCount))
    );
    let delivery = stream.take().unwrap().unwrap();
    assert_eq!(delivery.frame, fixture(20, SLOW));
    assert_eq!(delivery.skipped, 2);
    stream.configure(SLOW).unwrap();
    steps.send(Ok(fixture(29, SLOW))).unwrap();
    wait_for(|| stream.stats().pending);
    stream.stop().unwrap();
    assert_eq!(
        stream.stats(),
        StreamStats {
            produced: 7,
            taken: 3,
            cleared: 2,
            pending: false,
            running: false,
            ..ledger
        }
    );
    println!(
        "before={ledger:?} after={:?} events={:?}",
        stream.stats(),
        resource.events.lock().unwrap()
    );
    assert_eq!(
        *resource.events.lock().unwrap(),
        [
            "start",
            "pull",
            "pull",
            "pull",
            "pull",
            "pull",
            "configure",
            "pull",
            "configure",
            "configure",
            "pull",
            "stop"
        ]
    );
}

#[test]
fn terminal_fault_releases_before_notification_and_allows_reacquisition() {
    use SourceError::*;
    for (fault, cleanup) in [
        (Timeout, Ok(())),
        (
            ShortTransfer {
                expected_bytes: 4,
                actual_bytes: 3,
            },
            Ok(()),
        ),
        (Disconnected, Err(Stopped)),
        (InvalidFrame(FrameError::LengthMismatch), Err(Timeout)),
    ] {
        let resource = Resource::default();
        let (mut stream, steps, _pulls) = resource.open(cleanup);
        steps.send(Ok(fixture(2, FAST))).unwrap();
        steps.send(Err(fault)).unwrap();
        stream.start(FAST).unwrap();
        wait_for(|| stream.stats().terminal.is_some());
        let stats = stream.stats();
        println!("{stats:?} {:?}", resource.events.lock().unwrap());
        assert_eq!(stats.terminal, Some(StreamError::Source(fault)));
        assert_eq!(stats.cleanup_panics, 0);
        assert_eq!(stats.cleanup_error, cleanup.err().filter(|e| *e != Stopped));
        assert_eq!((stats.produced, stats.cleared), (1, 1));
        assert!(!stats.running && !stats.pending);
        assert_eq!(
            stats.timeouts,
            u64::from(fault == Timeout || cleanup == Err(Timeout))
        );
        assert_eq!(stats.other_errors, u64::from(fault != Timeout));
        assert_eq!(stream.take().unwrap_err(), StreamError::Source(fault));
        assert_eq!(stream.stop(), Err(StreamError::Source(fault)));
        assert_eq!(
            *resource.events.lock().unwrap(),
            ["start", "pull", "pull", "stop", "release"]
        );
        let (mut fresh, steps, _pulls) = resource.open(Ok(()));
        steps.send(Ok(fixture(5, SLOW))).unwrap();
        fresh.start(SLOW).unwrap();
        wait_for(|| fresh.stats().pending);
        assert_eq!(fresh.take().unwrap().unwrap().frame, fixture(5, SLOW));
        fresh.stop().unwrap();
    }
}

#[test]
fn cleanup_panic_preserves_timeout_and_releases_before_notification() {
    for stage in ["stop", "release"] {
        let resource = Resource::default();
        let (mut stream, steps, _pulls) = resource.open_with_panic(Ok(()), Some(stage));
        steps.send(Ok(fixture(2, FAST))).unwrap();
        steps.send(Err(SourceError::Timeout)).unwrap();
        stream.start(FAST).unwrap();
        wait_for(|| stream.stats().terminal.is_some());
        let stats = stream.stats();
        println!(
            "panic at {stage}: {stats:?} {:?}",
            resource.events.lock().unwrap()
        );
        assert!(!resource.held.load(Ordering::SeqCst));
        assert_eq!(
            *resource.events.lock().unwrap(),
            ["start", "pull", "pull", "stop", "release"]
        );
        let timeout = StreamError::Source(SourceError::Timeout);
        assert_eq!(stats.terminal, Some(timeout));
        assert_eq!(stats.cleanup_panics, 1);
        assert_eq!(stats.cleanup_error, None);
        assert_eq!((stats.timeouts, stats.other_errors), (1, 1));
        assert_eq!(stats.cleared, 1);
        assert_eq!(stream.take().unwrap_err(), timeout);
        assert_eq!(stream.stop(), Err(timeout));
        let (mut fresh, steps, _pulls) = resource.open(Ok(()));
        steps.send(Ok(fixture(5, SLOW))).unwrap();
        fresh.start(SLOW).unwrap();
        wait_for(|| fresh.stats().pending);
        assert_eq!(fresh.take().unwrap().unwrap().frame, fixture(5, SLOW));
        fresh.stop().unwrap();
    }
}

#[test]
fn stop_and_drop_interrupt_pacing_and_wait_only_for_current_pull() {
    for (stop, gated) in [(true, true), (true, false), (false, false)] {
        let resource = Resource::default();
        let (mut stream, steps, pulls) = resource.open(Ok(()));
        stream.start(SLOW).unwrap();
        pulls.recv_timeout(LIMIT).unwrap();
        if !gated {
            steps.send(Ok(fixture(2, SLOW))).unwrap();
            wait_for(|| stream.stats().pending);
        }
        let (done, watchdog) = mpsc::channel();
        let start = Instant::now();
        let task = thread::spawn(move || {
            if stop {
                stream.stop().unwrap();
            }
            drop(stream);
            done.send(()).unwrap();
        });
        let timer = if gated {
            assert_eq!(
                watchdog.recv_timeout(Duration::from_millis(20)),
                Err(mpsc::RecvTimeoutError::Timeout)
            );
            let release = Instant::now();
            steps.send(Ok(fixture(2, SLOW))).unwrap();
            release
        } else {
            start
        };
        watchdog.recv_timeout(LIMIT).unwrap();
        let elapsed = timer.elapsed();
        println!("stop={stop} gated={gated} elapsed={elapsed:?}");
        assert!(elapsed < LIMIT);
        task.join().unwrap();
        assert!(!resource.held.load(Ordering::SeqCst));
        assert_eq!(
            *resource.events.lock().unwrap(),
            ["start", "pull", "stop", "release"]
        );
    }
}
