use super::*;
use crate::scope::{
    input::{Action, Input},
    view::Tab,
};
use crossterm::event::Event;
use std::sync::mpsc;

pub(super) fn raw(settings: CaptureSettings) -> RawCapture {
    assert_eq!(settings.channels, [1, 2]);
    assert_eq!(settings.rate_hz, 1_000_000);
    assert_eq!(settings.samples_per_channel, 16_384);
    RawCapture {
        scales: None,
        settings,
        unverified_inputs: isds_device::UnverifiedInputs {
            requested_gain: "wide",
            requested_coupling: "DC",
        },
        elapsed: Duration::from_micros(1234),
        adc_codes: [0, 32, 254, 64].repeat(8192),
    }
}

fn device_view() -> View {
    let mut v = View::new(&[1_000_000]);
    v.device = true;
    v.settings.samples_per_channel = 16_384;
    v
}

fn square(n: u64, phase: usize) -> Frame {
    let mut capture = raw(Default::default());
    capture.scales = Some(
        [isds_acquisition::VoltageScale {
            step_v: 0.05,
            at_zero_v: -5.,
        }; 2],
    );
    for (i, pair) in capture
        .adc_codes
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .enumerate()
    {
        let high = (i + phase) % 1000 < 400;
        pair[0] = if high { 140 } else { 100 };
        pair[1] = if i % 2 == 0 { 101 } else { 100 };
    }
    capture.into_frame(9, n).unwrap()
}

#[test]
fn repeating_a_trigger_shortcut_cannot_advance_to_single_or_rearm_it() {
    use crossterm::event::KeyEventKind::{Press, Release, Repeat};
    use isds_acquisition::trigger::Mode;

    let mut v = device_view();
    let mut input = Input::default();
    let mut send = |v: &mut View, c, kind| {
        let mut key = KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
        key.kind = kind;
        assert!(!input.event(v, Event::Key(key)));
    };
    v.config.level_v = 1.;
    v.accept(square(1, 0)).unwrap();
    for kind in [Press, Repeat, Release] {
        send(&mut v, 'g', kind);
    }
    v.accept(square(2, 100)).unwrap();
    assert_eq!(v.config.mode, Mode::Normal);
    assert!(!v.held);

    send(&mut v, 'g', Press);
    v.accept(square(3, 200)).unwrap();
    assert!(v.held);
    send(&mut v, 'a', Press);
    v.accept(square(4, 300)).unwrap();
    send(&mut v, 'a', Repeat);
    v.accept(square(5, 400)).unwrap();
    assert_eq!(v.snapshot().unwrap().frame.metadata().id.number, 4);
}

#[test]
fn one_space_press_resumes_once_even_if_the_terminal_reports_repeats() {
    use crossterm::event::KeyEventKind::{Press, Release, Repeat};

    let mut v = device_view();
    let mut input = Input::default();
    v.accept(square(1, 0)).unwrap();
    key(&mut v, KeyCode::Char(' '));
    assert!(v.held);
    for (n, kind) in [Press, Repeat, Release].into_iter().enumerate() {
        let mut event = KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE);
        event.kind = kind;
        input.event(&mut v, Event::Key(event));
        v.accept(square(n as u64 + 2, n * 100)).unwrap();
        assert!(!v.held);
        assert_eq!(
            v.snapshot().unwrap().frame.metadata().id.number,
            n as u64 + 2
        );
    }
}

#[test]
fn device_phase_changes_move_real_decision_and_center_the_selected_edge() {
    let mut v = device_view();
    v.config.level_v = 1.;
    for (n, phase) in [0, 321, 800, 999].into_iter().enumerate() {
        v.accept(square(n as u64 + 1, phase)).unwrap();
        let snap = v.snapshot().unwrap();
        assert_eq!(snap.first, Some(1000 - phase));
        let event = snap.event.unwrap();
        assert_eq!((event.index + phase) % 1000, 0);
        assert!(event.index >= 8192);
        let Samples::Volts(samples) = snap.samples(0) else {
            panic!()
        };
        assert_eq!(&samples[event.index - 1..=event.index], &[0., 2.]);
        assert!(matches!(
            snap.frame.channels()[0].samples,
            Samples::AdcCodes(_)
        ));
        assert_eq!(snap.signal().metadata(), snap.frame.metadata());
        let m = snap.readings[0].as_ref().unwrap();
        let high = (0..16384).filter(|i| (i + phase) % 1000 < 400).count() as f64 / 16384.;
        assert!((m.statistics.rms - 2. * high.sqrt()).abs() < 1e-9);
        assert!((m.statistics.mean - 2. * high).abs() < 1e-9);
        assert_eq!(m.statistics.peak_to_peak, 2.);
        let pulse = m.pulse.unwrap();
        assert_eq!((pulse.frequency_hz, pulse.duty), (1000., 0.4));
        assert!(snap.readings[1].as_ref().unwrap().pulse.is_err());
        let screen = display::render(&v, (140, 46), None);
        let at = screen
            .buffer
            .content
            .iter()
            .position(|c| c.symbol() == "▼")
            .unwrap()
            % 140;
        let edge = screen
            .buffer
            .content
            .chunks(140)
            .find(|row| row.iter().take(12).any(|c| c.symbol() == "▶"))
            .unwrap();
        assert!(
            edge[at - 1..=at + 1]
                .iter()
                .any(|c| ('\u{2801}'..='\u{28ff}').contains(&c.symbol().chars().next().unwrap()))
        );
        eprintln!(
            "phase {phase} first {:?} display {} edge cell {at}",
            snap.first, event.index
        );
    }
    key(&mut v, KeyCode::Char('t'));
    v.accept(square(5, 300)).unwrap();
    assert_eq!(v.snapshot().unwrap().first, Some(100));
    key(&mut v, KeyCode::Char('g'));
    key(&mut v, KeyCode::Char('s'));
    v.accept(square(6, 0)).unwrap();
    assert!(v.waiting && v.pending());
    assert_eq!(v.snapshot().unwrap().frame.metadata().id.number, 5);
    key(&mut v, KeyCode::Char('s'));
    key(&mut v, KeyCode::Char('g'));
    v.accept(square(7, 100)).unwrap();
    assert!(v.held);
    v.accept(square(8, 200)).unwrap();
    assert_eq!(v.snapshot().unwrap().frame.metadata().id.number, 7);
    key(&mut v, KeyCode::Char('a'));
    v.accept(square(9, 200)).unwrap();
    assert_eq!(v.snapshot().unwrap().first, Some(200));
}

#[test]
fn probe_changes_recompute_held_data_without_retrigger_and_raw_fallback_clears_estimates() {
    let mut v = device_view();
    v.config.level_v = 1.;
    v.accept(square(1, 0)).unwrap();
    v.accept(square(2, 50)).unwrap();
    v.held = true;
    let before = v.snapshot().unwrap().event.unwrap().index;
    assert!(v.spectra().is_some());
    key(&mut v, KeyCode::Char('x'));
    assert!(v.spectra.get().is_none());
    assert_eq!(v.config.level_v, 10.);
    assert_eq!(v.lanes[0].volts(), 10.);
    let snap = v.snapshot().unwrap();
    assert_eq!(snap.event.unwrap().index, before);
    assert_eq!(
        snap.readings[0].as_ref().unwrap().statistics.peak_to_peak,
        20.
    );
    assert_eq!(v.lanes[1].volts(), 1.);
    v.browse(-1);
    assert_eq!(v.snapshot().unwrap().config.level_v, 10.);
    v.resume();
    key(&mut v, KeyCode::Char('e'));
    v.accept(raw(Default::default()).into_frame(9, 3).unwrap())
        .unwrap();
    assert!(v.indexed() && v.edit.is_none() && v.spectra().is_none());
    assert!(!v.pending());
    assert!(!v.adjustable());
    v.accept(square(4, 50)).unwrap();
    assert!(v.estimated() && v.snapshot().unwrap().event.is_some());
    key(&mut v, KeyCode::Char('v'));
    let fft = text(&display::render(&v, (120, 40), None));
    assert!(fft.contains("Fixed rate") && !fft.contains("f Rate"));
    let preset = v.settings;
    key(&mut v, KeyCode::Char('f'));
    assert_eq!(v.settings, preset);
    assert!(!v.rate_available());
}

#[test]
fn raw_to_estimates_raises_rail_warning_and_no_crossing_survives_between_frames() {
    let mut v = device_view();
    v.config.level_v = 1.;
    for (number, code) in [(1, 0), (2, 255)] {
        let mut source = raw(Default::default());
        source.adc_codes.fill(code);
        source.scales = Some(
            [isds_acquisition::VoltageScale {
                step_v: 0.05,
                at_zero_v: -5.,
            }; 2],
        );
        v.accept(source.into_frame(9, number).unwrap()).unwrap();
        let shown = v.snapshot().unwrap();
        assert!(shown.event.is_none() && shown.first.is_none());
        assert!(shown.readings[0].as_ref().unwrap().quality.rail_hit);
        assert!(text(&display::render(&v, (80, 24), None)).contains("Rail"));
    }
}

fn show(v: &View, size: (u16, u16)) -> String {
    let s = display::render(v, size, Some(27.));
    let rows = s
        .buffer
        .content
        .chunks(s.w)
        .map(|r| {
            r.iter()
                .map(|c| c.symbol().chars().next().unwrap())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    eprintln!("{}x{}\n{rows}", s.w, s.h);
    rows
}

#[test]
fn raw_controls_history_and_measurements_follow_the_selected_capture() {
    let mut v = device_view();
    let mut input = Input::default();
    let config = v.config;
    let (mut source, _) = DeviceSource::new(75, |s| Ok(raw(s)));
    source.start(v.settings).unwrap();
    for n in 0..=35 {
        if n > 0 {
            v.accept(source.pull().unwrap()).unwrap();
        }
        if n != 0 && n != 35 {
            continue;
        }
        for c in "fgstea[]+".chars() {
            key(&mut v, KeyCode::Char(c));
        }
        assert_eq!(
            (v.config, v.settings, v.lanes[0].scale),
            (config, source.settings(), 1)
        );
        assert!(v.edit.is_none());
        for size in [(120, 40), (80, 24), (60, 20), (120, 40)] {
            input.event(&mut v, Event::Resize(size.0, size.1));
            let rows = show(&v, size);
            assert!(rows.contains("Device"));
            for bad in [
                "Simulated",
                "V/div",
                "µs",
                "Triggered",
                "Pre-trigger",
                "T 1.65",
                "Free run",
            ] {
                assert!(!rows.contains(bad), "{bad}");
            }
            if n > 0 && size.0 >= 80 {
                for expected in [
                    "254.00 ADC",
                    "127.00 ADC",
                    "32.00 ADC",
                    "48.00 ADC",
                    "27.0 fps",
                    "Req 1000000Hz",
                    "Sa/div",
                ] {
                    assert!(rows.contains(expected), "{expected}");
                }
            }
        }
        key(&mut v, KeyCode::Char(':'));
        let choices = show(&v, (120, 40));
        assert!(!choices.contains("Cycle sample rate") && !choices.contains("Change trigger"));
        key(&mut v, KeyCode::Esc);
    }
    for _ in 0..34 {
        key(&mut v, KeyCode::PageUp);
    }
    assert_eq!(v.history_position(), Some((1, 32)));
    let retained = v.snapshot().unwrap();
    assert_eq!(retained.frame.metadata().id.number, 4);
    let [a, b] = retained.readings.each_ref().map(|x| x.as_ref().unwrap());
    assert_eq!((a.statistics.mean, b.statistics.mean), (127., 48.));
    assert_eq!(a.capture, b.capture);
    assert!(a.pulse.is_err() && b.pulse.is_err());
    v.accept(source.pull().unwrap()).unwrap();
    assert_eq!(v.snapshot().unwrap().frame.metadata().id.number, 4);
    layouts::click(&mut v, &mut input, Action::Time(-1));
    for c in "2cml".chars() {
        key(&mut v, KeyCode::Char(c));
    }
    key(&mut v, KeyCode::Up);
    assert_eq!((v.time, v.target, v.lanes[1].quarters), (1, 1, 1));
    assert!(v.overlay && v.cursors.visible);
    assert!(show(&v, (80, 24)).contains("A:8092 B:8192 Δ+0 ADC"));
    key(&mut v, KeyCode::Char(' '));
    v.accept(source.pull().unwrap()).unwrap();
    assert_eq!(v.snapshot().unwrap().frame.metadata().id.number, 37);
    v.tab = Tab::Spectrum;
    key(&mut v, KeyCode::Char('='));
    assert_eq!(v.span, 1);
    assert!(show(&v, (80, 24)).contains("FFT unavailable"));
    assert!(v.spectra().is_none());
    v.tab = Tab::Recordings;
    assert!(!show(&v, (80, 24)).contains("simulator"));
    key(&mut v, KeyCode::Char('?'));
    assert!(show(&v, (80, 24)).contains("No voltage calibration"));
}

struct QuitDuringPull {
    started: mpsc::Receiver<()>,
    requested: bool,
    warned: bool,
}
impl Console for QuitDuringPull {
    fn size(&self) -> io::Result<(u16, u16)> {
        Ok((80, 24))
    }
    fn draw(&mut self, screen: Screen) -> io::Result<()> {
        self.warned = text(&screen).contains("End shared session?");
        Ok(())
    }
    fn wait(&mut self, _: Duration) -> io::Result<Option<Event>> {
        if self.warned {
            return Ok(Some(Event::Key(KeyCode::Char('Y').into())));
        }
        if self.requested {
            return Ok(None);
        }
        self.started.recv_timeout(Duration::from_secs(2)).unwrap();
        self.requested = true;
        Ok(Some(Event::Key(KeyCode::Char('q').into())))
    }
}

#[test]
fn quit_cannot_hide_failed_pull_or_trigger_another_capture() {
    if !shared::isolated("device::quit_cannot_hide_failed_pull_or_trigger_another_capture") {
        return;
    }
    for (error, code) in [
        (Error::Disconnected, "disconnected"),
        (Error::ShortTransfer, "short_transfer"),
        (Error::Ack, "invalid_ack"),
        (Error::Phase("stop", Box::new(Error::Timeout)), "timeout"),
        (
            Error::Cleanup(
                Box::new(Error::Ack),
                Box::new(Error::Phase("stop", Box::new(Error::Timeout))),
            ),
            "invalid_ack",
        ),
    ] {
        let expected = error.to_string();
        let (start, started) = mpsc::channel();
        let (finish, done) = mpsc::channel();
        let mut err = Some(error);
        let capture = Box::new(move |_| {
            start.send(()).unwrap();
            done.recv_timeout(Duration::from_secs(2)).unwrap();
            Err(err.take().expect("retried"))
        });
        let mut terminal = QuitDuringPull {
            started,
            requested: false,
            warned: false,
        };
        let session = isds_session::fixture::raw(initial(Origin::Device), capture).unwrap();
        let mut observer =
            isds_session::attach_shared(Origin::Device, isds_session::Role::Observer).unwrap();
        let release = std::thread::spawn(move || {
            assert!(observer.wait_for_end(Duration::from_secs(2)).unwrap());
            finish.send(()).unwrap();
        });
        let failure = run(session, &mut terminal, &shared::RUNNING).unwrap_err();
        release.join().unwrap();
        assert!(terminal.warned);
        eprintln!("quit racing pull: {} {}", failure.code, failure.message);
        assert_eq!(failure.code, code);
        assert!(failure.message.contains("state uncertain"), "{expected}");
        if expected.contains("cleanup") {
            assert!(failure.message.contains("cleanup: stop:"));
        }
        assert!(matches!(
            terminal.started.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
    }
}

#[test]
fn stale_simulator_mouse_controls_do_not_change_device_settings() {
    let sim = display::render(&View::default(), (120, 40), None);
    let mut v = device_view();
    let original = (v.config, v.settings);
    let mut input = Input::default();
    use crossterm::event::{MouseButton::Left, MouseEventKind::Down};
    for y in 0..sim.h {
        for x in 0..sim.w {
            if matches!(
                sim.targets.at(x, y),
                Some(
                    Action::Rate
                        | Action::Edit
                        | Action::Level(_)
                        | Action::Edge
                        | Action::Source
                        | Action::Mode
                )
            ) {
                input.targets = display::render(&View::default(), (120, 40), None).targets;
                input.event(&mut v, layouts::mouse(Down(Left), x, y));
            }
        }
    }
    assert_eq!((v.config, v.settings), original);
    assert!(v.edit.is_none());
}

#[test]
fn recorded_device_frames_match_cli_and_never_reuse_voltage_spectra() {
    use crate::scope::recording::{Capture as Clip, Saved};
    use serde_json::json;
    let path = std::env::temp_dir().join(format!("scope-raw-{:x}.isds", getrandom::u64().unwrap()));
    let mut writer =
        isds_recording::Writer::begin(std::fs::File::create_new(&path).unwrap()).unwrap();
    let (mut source, _) = DeviceSource::new(42, |s| Ok(raw(s)));
    source.start(source.settings()).unwrap();
    let mut live = device_view();
    for number in 1..=2 {
        let frame = source.pull().unwrap();
        assert_eq!(frame.metadata().id.number, number);
        writer.append(&frame).unwrap();
        live.accept(frame).unwrap();
    }
    writer.finish().unwrap();
    source.stop().unwrap();
    let path = path.display().to_string();
    let mut v = View::default();
    v.accept(fixture()).unwrap();
    v.tab = Tab::Spectrum;
    assert!(v.spectra().is_some());
    v.library.saved.push(Saved {
        mixed_rate: false,
        capture: Clip {
            number: 1,
            path: path.clone(),
            rate_hz: 1_000_000,
        },
        elapsed: Duration::ZERO,
        frames: 2,
    });
    v.open_saved(1);
    while v.advance_playback().unwrap() {}
    key(&mut v, KeyCode::PageDown);
    while v.advance_playback().unwrap() {}
    assert_eq!(v.snapshot().unwrap().frame, live.snapshot().unwrap().frame);
    v.tab = Tab::Spectrum;
    let spec = show(&v, (120, 40));
    assert!(spec.contains("Replay") && spec.contains("FFT unavailable"));
    assert!(!spec.contains("Harmonic") && !spec.contains("dBV") && v.spectra().is_none());
    v.tab = Tab::Scope;
    v.cursors.visible = true;
    for size in [(120, 40), (80, 24)] {
        let rows = show(&v, size);
        assert!(
            rows.contains("A:7792 B:8192 Δ+0 ADC")
                && rows.contains("127.00 ADC")
                && !rows.contains("µs")
        );
        key(&mut v, KeyCode::Char('-'));
        key(&mut v, KeyCode::Char('='));
    }
    let replay = |extra: &[&str]| {
        let args = ["replay", "--input", &path, "--frame", "2", "--json"]
            .into_iter()
            .chain(extra.iter().copied())
            .map(String::from)
            .collect::<Vec<_>>();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let response = crate::run(&args, || panic!(), |_| panic!());
        assert_eq!(
            crate::report(response, &mut out, &mut err),
            std::process::ExitCode::SUCCESS
        );
        assert!(err.is_empty());
        let result: serde_json::Value = serde_json::from_slice(&out).unwrap();
        let r = &result["result"];
        assert_eq!(
            r["capture_id"],
            json!({"origin":"device","session":"42","number":"2"})
        );
        assert_eq!(
            r["requested"],
            json!({"rate_hz":1000000,"samples_per_channel":16384})
        );
        assert_eq!(r["host_elapsed_us"], 1234);
        for field in ["applied", "first_index"] {
            assert_eq!(r.get(field), Some(&serde_json::Value::Null));
        }
        for field in ["preceding", "within"] {
            assert_eq!(r[field], "unknown");
        }
        r.clone()
    };
    let capture = replay(&[]);
    for (i, (id, pair, mean, pp)) in [("1", [0, 254], 127., 254.), ("2", [32, 64], 48., 32.)]
        .into_iter()
        .enumerate()
    {
        let ch = &capture["channels"][i];
        assert_eq!(ch["id"], i + 1);
        assert_eq!(ch["unit"], "adc_code");
        assert_eq!(ch["requested"], json!({"gain":"wide","coupling":"DC"}));
        assert_eq!(ch.get("applied"), Some(&serde_json::Value::Null));
        assert_eq!(ch["samples"], json!(pair.repeat(8192)));
        let r = replay(&["--measure", "--channel", id]);
        eprintln!("replay --frame 2 --measure --channel {id} --json exit=0 stderr empty {r}");
        let stats = &r["measurement"]["statistics"];
        let observed = v.snapshot().unwrap().readings[i]
            .as_ref()
            .unwrap()
            .statistics;
        assert_eq!((observed.mean, observed.peak_to_peak), (mean, pp));
        assert_eq!(stats["mean"], mean);
        assert_eq!(stats["peak_to_peak"], pp);
        assert_eq!(r["measurement"]["pulse"]["unavailable"], "raw_codes");
    }
    v.return_live();
    assert!(v.spectra().is_some());
    let mut offline = View::new(&[]);
    offline.open_offline(path.clone()).unwrap();
    while offline.advance_playback().unwrap() {}
    assert_eq!(offline.snapshot().unwrap().frame.metadata().id.number, 1);
    assert!(show(&offline, (80, 24)).contains("Sa/div"));
    std::fs::remove_file(path).unwrap();
}
