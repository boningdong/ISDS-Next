use super::*;
use crate::scope::{SETTINGS, View};
use isds_acquisition::{Boundary, Continuity, Samples, Simulator, Stream};
use isds_recording::Reader;
use std::{fs, path::PathBuf, sync::mpsc, thread};

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("isds-tui-{:x}", getrandom::u64().unwrap()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn arm(&self, recorder: &Recorder, library: &mut Library, number: u64) -> PathBuf {
        let path = self.0.join(format!("test-{number}.isds"));
        let start = recorder.arm(Destination::begin(&path).unwrap()).unwrap();
        library.active = Some((
            Capture {
                number,
                path: path.display().to_string(),
                rate_hz: SETTINGS.rate_hz,
            },
            start,
        ));
        path
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

static RUNNING: AtomicBool = AtomicBool::new(false);

#[test]
fn raw_failure_aborts_the_interval_and_new_session_preserves_existing_files() {
    use isds_device::{DeviceSource, RawCapture, UnverifiedInputs};
    let dir = Directory::new();
    let recorder = Recorder::default();
    let mut library = Library::default();
    for session in 1..=3 {
        let mut calls = 0;
        let (device, errors) = DeviceSource::new(session, move |settings| {
            calls += 1;
            let mut adc_codes = [3, 25].repeat(16384);
            if session == 1 && calls == 2 {
                adc_codes.pop();
            }
            Ok(RawCapture {
                settings,
                adc_codes,
                elapsed: Duration::from_millis(3),
                unverified_inputs: UnverifiedInputs {
                    requested_gain: "wide",
                    requested_coupling: "DC",
                },
            })
        });
        let settings = device.settings();
        let mut source = recorder.wrap(device);
        source.start(settings).unwrap();
        let path = dir.arm(&recorder, &mut library, session);
        let first = source.pull().unwrap();
        if session == 1 {
            assert!(source.pull().is_err());
            assert!(errors.try_recv().is_ok());
            assert_eq!(
                library.close(&recorder, false, &RUNNING).unwrap_err().code,
                "recording_incomplete"
            );
            assert!(!path.exists());
        } else {
            source.stop().unwrap();
            if session == 2 {
                fs::write(&path, b"existing").unwrap();
                assert_eq!(
                    library.close(&recorder, true, &RUNNING).unwrap_err().code,
                    "recording_exists"
                );
                assert_eq!(fs::read(&path).unwrap(), b"existing");
            } else {
                library.close(&recorder, true, &RUNNING).unwrap();
                let mut reader = Reader::open(fs::File::open(path).unwrap()).unwrap();
                assert_eq!(reader.next_frame().unwrap(), Some(first));
                assert_eq!(reader.next_frame().unwrap(), None);
            }
        }
        assert_eq!(library.saved.len(), usize::from(session == 3));
    }
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
}

#[test]
fn append_failure_keeps_search_modal_and_invalidates_painted_stop() {
    use crate::scope::{
        display,
        input::{Action, Input},
        view::Tab,
    };
    use crossterm::event::{Event, KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    for tab in [Tab::Scope, Tab::Spectrum, Tab::Recordings] {
        let dir = Directory::new();
        let recorder = Recorder::default();
        let mut view = View::default();
        view.tab = tab;
        let original = view.config;
        dir.arm(&recorder, &mut view.library, 1);
        let mut script = Script::new(std::convert::identity);
        script.corrupt = Some(|m| m.id.number += 1);
        let mut source = recorder.wrap(script);
        source.start(SETTINGS).unwrap();
        for _ in 0..3 {
            source.pull().unwrap();
        }
        for c in ":stop reco".chars() {
            assert!(!view.key(KeyCode::Char(c).into()));
        }
        let mut input = Input::default();
        input.targets = display::render(&view, (120, 30), None).targets;
        assert_eq!(input.targets.at(36, 11), Some(Action::Choose(0)));
        source.pull().unwrap();
        view.library.check(&recorder);
        assert_eq!(dir.0.read_dir().unwrap().count(), 0);
        let click = Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 36,
            row: 11,
            modifiers: KeyModifiers::NONE,
        });
        assert!(!input.event(&mut view, click));
        assert!(!view.key(KeyCode::Enter.into()));
        for c in "rdingqvg".chars() {
            assert!(!view.key(KeyCode::Char(c).into()));
        }
        input.event(&mut view, Event::Resize(79, 23));
        input.event(&mut view, Event::Resize(120, 30));
        let screen = display::render(&view, (120, 30), None);
        let text: String = screen.cells.iter().map(|c| c.ch).collect();
        assert!(text.contains(": stop recordingqvg") && text.contains("Recording failed"));
        assert_eq!(screen.targets.at(36, 11), None);
        input.targets = screen.targets;
        assert!(!input.event(&mut view, click));
        assert!(!view.key(KeyCode::Enter.into()));
        assert!(view.palette.is_some() && !view.library.requested && !view.library.recording());
        assert_eq!((view.config, view.tab), (original, tab));
        assert_eq!(
            view.library.failure.as_ref().unwrap().code,
            "recording_invalid"
        );
        view.key(KeyCode::Esc.into());
        assert!(view.palette.is_none() && !view.library.requested);
        view.key(KeyCode::Char('r').into());
        assert!(view.library.requested);
    }
}

type PullGate = (mpsc::Sender<()>, mpsc::Receiver<Result<(), SourceError>>);

struct Script {
    sim: Simulator,
    change: fn(Frame) -> Frame,
    gate: Option<PullGate>,
    corrupt: Option<fn(&mut isds_acquisition::Metadata)>,
}

impl Script {
    fn new(change: fn(Frame) -> Frame) -> Self {
        Self {
            sim: Simulator::new(37),
            change,
            gate: None,
            corrupt: None,
        }
    }
}

impl Source for Script {
    fn capabilities(&self) -> Capabilities<'_> {
        Capabilities {
            channels: &[1, 2],
            rates_hz: &[1_000_000, 8_000_000],
            max_samples_per_channel: 16000,
        }
    }
    fn start(&mut self, settings: Settings) -> Result<(), SourceError> {
        self.sim.start(settings)
    }
    fn configure(&mut self, settings: Settings) -> Result<(), SourceError> {
        self.sim.configure(settings)
    }
    fn stop(&mut self) -> Result<(), SourceError> {
        self.sim.stop()
    }
    fn pull(&mut self) -> Result<Frame, SourceError> {
        if let Some((entered, release)) = &self.gate {
            entered.send(()).unwrap();
            release.recv_timeout(Duration::from_secs(3)).unwrap()?;
        }
        let frame = self.sim.pull()?;
        if frame.metadata().id.number == 4
            && let Some(change) = self.corrupt
        {
            let mut meta = frame.metadata().clone();
            change(&mut meta);
            return Ok(Frame::new(meta, frame.channels().to_vec()).unwrap());
        }
        Ok((self.change)(frame))
    }
}

#[test]
fn in_flight_pull_belongs_to_prior_interval_and_failure_prevents_publish() {
    let dir = Directory::new();
    for (number, result) in [
        (1, Ok(())),
        (2, Err(SourceError::Timeout)),
        (3, Err(SourceError::Disconnected)),
    ] {
        let mut source = Script::new(std::convert::identity);
        let (enter, entered) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        source.gate = Some((enter, wait));
        let recorder = Recorder::default();
        let mut source = recorder.wrap(source);
        assert_eq!(source.capabilities().rates_hz, [1_000_000, 8_000_000]);
        source.start(SETTINGS).unwrap();
        let mut library = Library::default();
        let path = thread::scope(|s| {
            let worker = s.spawn(|| source.pull());
            entered.recv_timeout(Duration::from_secs(3)).unwrap();
            let start = s.spawn(|| dir.arm(&recorder, &mut library, number));
            wait_for_transition(&recorder);
            release.send(Ok(())).unwrap();
            worker.join().unwrap().unwrap();
            start.join().unwrap()
        });
        release.send(Ok(())).unwrap();
        let initial = source.pull().unwrap();
        entered.recv().unwrap();
        assert_eq!(initial.metadata().id.number, 2);
        thread::scope(|s| {
            let worker = s.spawn(|| source.pull());
            entered.recv_timeout(Duration::from_secs(3)).unwrap();
            let finish = s.spawn(|| library.close(&recorder, true, &RUNNING));
            wait_for_transition(&recorder);
            release.send(result).unwrap();
            assert_eq!(worker.join().unwrap().map(drop), result);
            assert_eq!(finish.join().unwrap().is_ok(), result.is_ok());
        });
        assert_eq!(path.exists(), result.is_ok());
        if result.is_ok() {
            let mut reader = Reader::open(fs::File::open(path).unwrap()).unwrap();
            assert_eq!(reader.next_frame().unwrap().unwrap(), initial);
            assert_eq!(
                reader.next_frame().unwrap().unwrap().metadata().id.number,
                3
            );
            assert!(reader.next_frame().unwrap().is_none());
        }
        println!(
            "stop in pull 3: {result:?}, published {}",
            library.saved.len()
        );
    }
}

fn wait_for_transition(recorder: &Recorder) {
    let start = Instant::now();
    assert!(recorder.0.interval.try_lock().is_err());
    while recorder.0.transition.try_lock().is_ok() {
        assert!(start.elapsed() < Duration::from_secs(3));
        thread::yield_now();
    }
}

#[test]
fn overwritten_display_does_not_drop_frames_or_hide_gaps_in_recording() {
    let dir = Directory::new();
    let recorder = Recorder::default();
    let mut library = Library::default();
    let change = |frame: Frame| {
        let mut meta = frame.metadata().clone();
        meta.host_elapsed = Some(Duration::from_nanos(meta.id.number));
        match meta.id.number % 3 {
            0 => {
                meta.preceding = Boundary::Discontinuity;
                meta.within = Continuity::Breaks(vec![2, 70]);
            }
            1 => {
                meta.preceding = Boundary::Unknown;
                meta.within = Continuity::Unknown;
            }
            _ => {}
        }
        Frame::new(meta, frame.channels().to_vec()).unwrap()
    };
    let mut stream = Stream::new(recorder.wrap(Script::new(change))).unwrap();
    stream.start(SETTINGS).unwrap();
    let mut previous = 0;
    let mut sim = Simulator::new(37);
    sim.start(SETTINGS).unwrap();
    for number in 1..=2 {
        let wait_for = |n| {
            let start = Instant::now();
            while stream.stats().produced < n {
                assert!(start.elapsed() < Duration::from_secs(3));
                thread::yield_now();
            }
        };
        wait_for(previous + 2);
        let path = dir.arm(&recorder, &mut library, number);
        let first_possible = stream.stats().produced;
        wait_for(first_possible + 10);
        library.close(&recorder, true, &RUNNING).unwrap();
        let mut reader = Reader::open(fs::File::open(path).unwrap()).unwrap();
        let mut count = 0;
        let mut first = 0;
        while let Some(actual) = reader.next_frame().unwrap() {
            let id = actual.metadata().id.number;
            if count == 0 {
                first = id;
                assert!(first > previous + 1);
            } else {
                assert_eq!(id, previous + 1);
            }
            for _ in previous + 1..id {
                sim.pull().unwrap();
            }
            let expected = change(sim.pull().unwrap());
            assert_eq!(actual, expected);
            for (a, b) in actual.channels().iter().zip(expected.channels()) {
                let (Samples::Volts(a), Samples::Volts(b)) = (&a.samples, &b.samples) else {
                    panic!()
                };
                assert!(a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits()));
            }
            previous = id;
            count += 1;
        }
        println!(
            "interval {number} IDs {first}..={previous}, {count} exact matches; {:?}",
            stream.stats()
        );
        assert_eq!(library.saved.last().unwrap().frames, count);
        assert!(count >= 9 && stream.stats().overwritten >= count);
    }
    stream.stop().unwrap();
}

#[test]
fn failed_sequence_empty_or_interrupted_intervals_cannot_commit() {
    let dir = Directory::new();
    for change in [
        (|m: &mut isds_acquisition::Metadata| m.id.number += 1)
            as fn(&mut isds_acquisition::Metadata),
        |m| m.id.number -= 1,
        |m| m.id.session += 1,
    ] {
        let recorder = Recorder::default();
        let mut library = Library::default();
        let mut sim = Simulator::new(7);
        sim.start(SETTINGS).unwrap();
        dir.arm(&recorder, &mut library, 1);
        let mut script = Script::new(std::convert::identity);
        script.sim = sim;
        script.corrupt = Some(change);
        let mut source = recorder.wrap(script);
        for _ in 0..4 {
            source.pull().unwrap();
        }
        library.check(&recorder);
        assert_eq!(library.failure.take().unwrap().code, "recording_invalid");
        assert!(!library.recording());
        for (n, interrupt) in [(2, false), (3, true), (4, false)] {
            let path = dir.arm(&recorder, &mut library, n);
            assert_eq!(
                source.configure(SETTINGS),
                Err(SourceError::UnsupportedRate)
            );
            if n > 2 {
                source.pull().unwrap();
            }
            assert_eq!(
                library
                    .close(&recorder, true, &AtomicBool::new(interrupt))
                    .is_ok(),
                n == 4
            );
            assert_eq!(path.exists(), n == 4);
        }
        source.configure(SETTINGS).unwrap();
        assert_eq!(library.saved.len(), 1);
        assert_eq!(dir.0.read_dir().unwrap().count(), 1);
        fs::remove_file(dir.0.join("test-4.isds")).unwrap();
    }
}

#[test]
fn committed_cleanup_warning_retains_metadata_and_identifies_both_paths() {
    for committed in [false, true] {
        let mut library = Library::default();
        let saved = Saved {
            capture: Capture {
                number: 1,
                path: "./capture.isds".into(),
                rate_hz: 1_000_000,
            },
            elapsed: Duration::from_secs(2),
            frames: 125,
        };
        let error = FileError::Cleanup {
            primary: (!committed).then(|| Box::new(FileError::Exists)),
            staging: "test.partial".into(),
            committed: committed.then(|| "capture.isds".into()),
            error: std::io::Error::other("unlink failed"),
        };
        let failure = library.publish(saved, Err(error)).unwrap_err();
        assert_eq!(library.saved.len(), usize::from(committed));
        assert!(
            failure.message.contains("test.partial") && failure.message.contains("unlink failed")
        );
        assert_eq!(
            failure
                .message
                .contains("already committed to \"capture.isds\""),
            committed
        );
        assert_eq!(
            failure.message.contains("choose a new recording path"),
            !committed
        );
    }
}

#[test]
fn slow_writer_finishes_one_in_flight_frame_before_stop() {
    let dir = Directory::new();
    let recorder = Recorder::default();
    let mut library = Library::default();
    let path = dir.arm(&recorder, &mut library, 1);
    recorder.boundary().unwrap().write_delay = Duration::from_millis(40);
    let mut stream = Stream::new(recorder.wrap(Simulator::new(12))).unwrap();
    let start = Instant::now();
    stream.start(SETTINGS).unwrap();
    while stream.stats().produced < 3 {
        assert!(start.elapsed() < Duration::from_secs(3));
        thread::yield_now();
    }
    let before = stream.stats().produced;
    let stopping = Instant::now();
    library.close(&recorder, true, &RUNNING).unwrap();
    let latency = stopping.elapsed();
    stream.stop().unwrap();
    let count = Reader::open(fs::File::open(path).unwrap())
        .unwrap()
        .validate()
        .unwrap();
    println!(
        "40 ms write delay: {before} published before stop, {count} saved in {:?}, stop {latency:?}",
        start.elapsed()
    );
    assert!(count >= before && latency < Duration::from_millis(500));
}

#[test]
fn inspection_waiting_and_single_change_only_the_display() {
    let dir = Directory::new();
    let recorder = Recorder::default();
    let mut view = View::default();
    let mut source = recorder.wrap(Simulator::new(42));
    source.start(SETTINGS).unwrap();
    let path = dir.arm(&recorder, &mut view.library, 1);
    let steps = [
        "", "", "C-", " ", "v", "v", "v ", "e10", "g", "g", "e1.65", "v", "v",
    ];
    for (i, keys) in steps.iter().enumerate() {
        for c in keys.chars() {
            view.key(crossterm::event::KeyCode::Char(c).into());
        }
        if i == 7 || i == 10 {
            view.key(crossterm::event::KeyCode::Enter.into());
        }
        if i == 4 {
            view.browse(-1);
        }
        view.accept(source.pull().unwrap()).unwrap();
        if i == 4 {
            assert!(view.history_position().is_some());
        }
        if i == 8 {
            assert!(view.waiting);
        }
        if i == 11 {
            assert!(view.held);
        }
    }
    view.library.close(&recorder, true, &RUNNING).unwrap();
    assert_eq!(
        Reader::open(fs::File::open(path).unwrap())
            .unwrap()
            .validate()
            .unwrap(),
        steps.len() as u64
    );
}
