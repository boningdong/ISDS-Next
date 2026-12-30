use super::*;
use cells::Screen;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use isds_acquisition::{Continuity, Frame, Samples, Simulator, Source};
use isds_device::{CaptureSettings, DeviceSource, Error, RawCapture};
mod controls;
mod device;
mod layouts;
mod palette;
mod playback;
mod pty;
mod recordings;
mod rx23;
mod shared;
mod tabs;
mod transitions;

fn fixture() -> Frame {
    let mut sim = Simulator::new(5);
    sim.start(SETTINGS).unwrap();
    sim.pull().unwrap()
}

fn key(view: &mut View, code: KeyCode) {
    assert!(!view.key(KeyEvent::new(code, KeyModifiers::NONE)));
}

fn text(s: &Screen) -> String {
    s.buffer
        .content
        .iter()
        .map(|c| c.symbol().chars().next().unwrap())
        .collect()
}

#[test]
fn scope_rejects_ambiguous_sources_before_any_device_operation() {
    for args in [
        "scope",
        "scope --device --json",
        "scope --device --device",
        "scope --device --rate 1000000",
        "scope --simulate --device",
        "scope --device --input x",
        "scope --input --device",
        "identify --device",
        "scope --simulate --json",
        "scope --simulate --simulate",
        "scope --rate 1000000",
        "scope --input",
        "scope --input --simulate",
        "scope --input a --simulate",
        "scope --input a --input b",
        "scope --input a --json",
        "scope --input a --rate 1",
    ] {
        let args = args
            .split_whitespace()
            .map(String::from)
            .collect::<Vec<_>>();
        let response = crate::run(&args, || panic!("identify"), |_| panic!("capture"));
        let mut out = vec![];
        let mut err = vec![];
        let json = response.context.json;
        let status = crate::report(response, &mut out, &mut err);
        eprintln!(
            "{args:?} opens=0 status={status:?} stdout={} stderr={}",
            String::from_utf8_lossy(&out),
            String::from_utf8_lossy(&err)
        );
        assert_eq!(status, std::process::ExitCode::from(2));
        assert_eq!((out.is_empty(), err.is_empty()), (!json, json));
    }
}

#[test]
fn centered_trigger_and_readings_match_the_full_pwm_and_rc_frame() {
    let mut v = View::default();
    v.accept(fixture()).unwrap();
    let snapshot = v.snapshot().unwrap();
    let event = snapshot.event.unwrap();
    assert_eq!(event.index, 8000);
    let [pwm, rc] = snapshot.readings.each_ref().map(|m| m.as_ref().unwrap());
    assert_eq!(event.capture, pwm.capture);
    assert_eq!(event.capture, rc.capture);
    let pulse = pwm.pulse.unwrap();
    assert_eq!(
        (pulse.period_seconds, pulse.high_seconds),
        (0.0004, 0.00016)
    );
    assert_eq!((pulse.frequency_hz, pulse.duty), (2500., 0.4));
    assert_eq!(pwm.statistics.peak_to_peak, 3.3);
    let peak = 3.3 * (1. - (-160f64 / 135.).exp()) / (1. - (-400f64 / 135.).exp());
    let low = peak * (-240f64 / 135.).exp();
    assert!((rc.statistics.peak_to_peak - (peak - low)).abs() < 1e-10);
    for m in [pwm, rc] {
        assert_eq!(m.interval, 0..16000);
        assert!((m.statistics.mean - 1.32).abs() < 1e-10);
    }
    let Samples::Volts(values) = &snapshot.frame.channels()[1].samples else {
        panic!()
    };
    assert!((values[event.index] - low).abs() < 1e-10);
    assert!((values[event.index + 160] - peak).abs() < 1e-10);
    let s = display::render(&v, (160, 50), Some(28.));
    let content = text(&s);
    for expected in [
        "1 MSa/s",
        "28.0 fps",
        "3.30 V",
        "1.32 V",
        "2.50 kHz",
        "40.0%",
        "2.01 V",
        "43.8%",
        "1.65 V ▶",
        "▼ 0 s",
    ] {
        assert!(content.contains(expected), "{expected}");
    }
    // At time zero column 63 crosses CH1 and lands near the RC minimum.
    for (col, row, fg) in [
        (63, 18, 0xf1cd70),
        (63, 43, 0x67d2e1),
        (72, 35, 0x67d2e1),
        (63, 10, 0xb2c6dc),
    ] {
        assert!(
            (row - 1..=row + 1)
                .any(|y| s.buffer.content[y * 160 + col].fg == crate::scope::cells::rgb(fg)),
            "{col} {row}"
        );
    }
}

#[test]
fn hold_keeps_both_waveforms_and_measurements_until_a_fresh_delivery() {
    let mut v = View::default();
    v.accept(fixture()).unwrap();
    key(&mut v, KeyCode::Char(' '));
    let held = display::render(&v, (120, 30), None);
    let flat = |number| {
        let f = fixture();
        let mut meta = f.metadata().clone();
        meta.id.number = number;
        let mut channels = f.channels().to_vec();
        for ch in &mut channels {
            ch.samples = Samples::Volts(vec![0.25 * ch.id as f64; 16000]);
        }
        Frame::new(meta, channels).unwrap()
    };
    v.accept(flat(3)).unwrap();
    assert!(held.buffer.content == display::render(&v, (120, 30), None).buffer.content);
    key(&mut v, KeyCode::Char(' '));
    v.accept(flat(7)).unwrap();
    let resumed = display::render(&v, (120, 30), None);
    let content = text(&resumed);
    for expected in ["#7 ", "Free run", "0.25 V", "0.50 V", "0.00 V", "—"] {
        assert!(content.contains(expected))
    }
    assert!(!content.contains("2.50 kHz"));
    for (y, color) in [(11, 0xf1cd70), (19, 0x67d2e1)] {
        let rows = (y..y + 6)
            .filter(|row| {
                resumed.buffer.content[row * 120 + 10..row * 120 + 77]
                    .iter()
                    .any(|c| {
                        c.fg == crate::scope::cells::rgb(color) && ("⠁"..="⣿").contains(&c.symbol())
                    })
            })
            .count();
        assert_eq!(rows, 1);
    }
}

#[test]
fn gap_is_rejected_instead_of_drawing_a_false_connection() {
    let f = fixture();
    let mut meta = f.metadata().clone();
    meta.within = Continuity::Breaks(vec![8000]);
    let gap = Frame::new(meta, f.channels().to_vec()).unwrap();
    assert_eq!(
        View::default().accept(gap).unwrap_err().code,
        "invalid_frame"
    );
}

#[test]
fn resize_and_scale_bounds_preserve_measurements_and_target() {
    let mut v = View::default();
    v.accept(fixture()).unwrap();
    for _ in 0..12 {
        for k in [KeyCode::Up, KeyCode::Char('+'), KeyCode::Char('=')] {
            key(&mut v, k);
        }
    }
    assert_eq!(
        (v.lanes[0].position(), v.lanes[0].volts(), v.time_us()),
        (2., 5., 1000)
    );
    key(&mut v, KeyCode::Char('2'));
    for _ in 0..20 {
        for k in [KeyCode::Down, KeyCode::Char('_'), KeyCode::Char('-')] {
            key(&mut v, k);
        }
    }
    assert_eq!(
        (v.lanes[1].position(), v.lanes[1].volts(), v.time_us()),
        (-2., 0.5, 50)
    );
    for w in [0, 1, 79, 80, 81, 107, 108, 109, 512, u16::MAX] {
        for h in [0, 1, 23, 24, 25, 47, 48, 49, u16::MAX] {
            let s = display::render(&v, (w, h), None);
            assert!(s.buffer.content.len() <= 512 * 256);
            let content = text(&s);
            if w >= 80 && h >= 24 {
                for expected in [
                    "1.65 V ↑",
                    "1 2 CH2",
                    "3.30 V",
                    "2.01 V",
                    "50 µs",
                    "+2.00",
                    "-2.00",
                    "q Quit",
                ] {
                    assert!(content.contains(expected), "{w} {h}: {expected}");
                }
                assert!(!content.contains('╌'));
                assert!(content.contains("Acquisition"));
            } else if w * h.min(1) > 0 {
                assert!(content.contains('q'));
            }
        }
    }
}

#[test]
fn measured_paints_reset_on_hold() {
    let now = Instant::now();
    let mut r = Refresh::new(now);
    for i in 1..=10 {
        r.completed(now + Duration::from_millis(i * 100), true);
    }
    assert_eq!(r.fps, Some(10.));
    r.completed(now + Duration::from_secs(2), false);
    assert_eq!(r.fps, None);
}
