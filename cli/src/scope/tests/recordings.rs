use super::super::{
    input::{Action, Input},
    recording::{Capture, Saved},
    view::Tab,
};
use super::layouts::{click, mouse};
use super::*;
use crossterm::event::{Event, KeyEventKind, MouseButton, MouseEventKind};

fn capture(number: u64) -> Capture {
    Capture {
        number,
        path: format!("./capture-0123456789abcdef-{number:02}.isds"),
        rate_hz: SETTINGS.rate_hz,
    }
}

fn type_keys(view: &mut View, seq: &str) {
    for c in seq.chars() {
        key(view, KeyCode::Char(c));
    }
}

#[test]
fn recording_feedback_survives_footer_content_and_resize() {
    use isds_session::{Role, attach_shared, fixture as sessions};
    if !shared::isolated("recordings::recording_feedback_survives_footer_content_and_resize") {
        return;
    }
    let (host, mut client) =
        sessions::simulated(SETTINGS, CHANNELS, |id| Box::new(Simulator::new(id))).unwrap();
    let mut ai = attach_shared(Origin::Simulator, Role::Ai).unwrap();
    let basis = ai.inspect().unwrap();
    ai.claim(&basis).unwrap();
    for owner in [true, false] {
        let mut v = View::default();
        v.owner = owner;
        v.update_session(client.inspect().unwrap());
        let mut sim = Simulator::new(5);
        sim.start(SETTINGS).unwrap();
        for _ in 0..2 {
            v.accept(sim.pull().unwrap()).unwrap();
        }
        v.library.active = Some((capture(1), Instant::now()));
        for size in [(80, 24), (80, 26), (80, 28), (95, 30), (96, 30), (120, 40)] {
            for tab in [Tab::Scope, Tab::Spectrum] {
                v.tab = tab;
                type_keys(&mut v, "2");
                let screen = display::render(&v, size, None);
                let rows = text(&screen);
                assert!(rows.contains("1 2 CH2") && rows.contains("■ Stop"));
                assert!(rows.contains("01.isds") || rows.contains("Capture 01"));
                assert_eq!(rows.matches(": Commands").count(), 1);
            }
        }
        v.tab = Tab::Scope;
        type_keys(&mut v, " e2.67");
        key(&mut v, KeyCode::Enter);
        for history in [false, true] {
            if history {
                key(&mut v, KeyCode::PageUp);
            }
            assert_eq!(v.history_position().is_some(), history);
            for size in [
                (80, 26),
                (80, 27),
                (80, 24),
                (80, 25),
                (80, 28),
                (81, 29),
                (97, 26),
                (98, 27),
                (99, 26),
                (107, 24),
                (108, 25),
                (109, 27),
                (120, 30),
                (120, 40),
            ] {
                for state in [
                    "active",
                    "stopping",
                    "notice",
                    "hint",
                    "error",
                    "preferences",
                    "saved",
                ] {
                    v.library.active =
                        (!matches!(state, "error" | "saved")).then(|| (capture(1), Instant::now()));
                    v.library.stopping = state == "stopping";
                    v.library.failure =
                        (state == "error").then(|| Failure::new("recording_io", "disk full"));
                    v.notice = (state == "notice").then_some("Rate draft cancelled");
                    v.preference_error =
                        (state == "preferences").then_some("Appearance not saved · check HOME");
                    v.setting = (state == "hint").then_some(1);
                    v.settings_open = Some(state == "hint");
                    for ch in ['1', '2'] {
                        key(&mut v, KeyCode::Char(ch));
                        let s = display::render(&v, size, None);
                        let rows = text(&s);
                        let context = format!("{owner} {history} {size:?} {state}");
                        for label in [
                            if owner { "Owner" } else { "Attached" },
                            "Pending",
                            "Shown: 1 MSa/s CH1↑ 1.65 V",
                            "Shown simulated:5:",
                            if ch == '1' { "1 2 CH1" } else { "1 2 CH2" },
                        ] {
                            assert!(rows.contains(label), "{context} missing {label}");
                        }
                        let target = |label: &str, action: Option<Action>| {
                            assert_eq!(rows.matches(label).count(), 1, "{context} {label}");
                            let start = rows.split_once(label).unwrap().0.chars().count();
                            for i in start..start + label.chars().count() {
                                assert_eq!(
                                    s.targets.at(i % s.w, i / s.w),
                                    action,
                                    "{context} {label}"
                                );
                            }
                        };
                        target("Reclaim", Some(Action::Reclaim));
                        target(": Commands", Some(Action::Commands));
                        let footer: String = rows.chars().skip((s.h - 1) * s.w).collect();
                        let x = footer.split_once(": Commands").unwrap().0.chars().count();
                        for col in 0..s.w {
                            assert_eq!(
                                s.targets.at(col, s.h - 1) == Some(Action::Commands),
                                (x..x + 10).contains(&col),
                                "{context}"
                            );
                        }
                        if v.library.stopping {
                            target("Stopping…", None);
                        } else if v.library.recording() {
                            target("■ Stop ", Some(Action::Record));
                        } else {
                            target("● Record", Some(Action::Record));
                        }
                        if let Some(message) = v.notice {
                            assert!(rows.contains(message), "{context}");
                        }
                        if state == "error" {
                            assert!(rows.contains("Recording error"), "{context}");
                        }
                        if state == "preferences" {
                            assert!(rows.contains("Appearance not saved"), "{context}");
                        }
                    }
                }
            }
        }
    }
    host.unwrap().shutdown().unwrap();
}

#[test]
fn recording_errors_keep_help_and_trigger_edit_in_focus() {
    for mode in ["?", "e1"] {
        let mut v = View::default();
        let initial = v.config;
        v.library.active = Some((capture(1), Instant::now()));
        type_keys(&mut v, mode);
        if v.help {
            assert!(text(&display::render(&v, (80, 24), None)).contains("Esc Close help, then R"));
        }
        v.library.active = None;
        v.library.failure = Some(Failure::new("recording_io", "file too large"));
        let screen = display::render(&v, (80, 24), None);
        assert!(text(&screen).contains("Recording error"));
        type_keys(&mut v, "rgv");
        if mode == "?" {
            assert!(v.help);
        } else {
            assert_eq!(v.edit.as_deref(), Some("1rgv"));
        }
        assert_eq!((v.config, v.tab), (initial, Tab::Scope));
        assert!(!v.library.requested && v.library.failure.is_some());
        key(&mut v, KeyCode::Esc);
        assert!(v.edit.is_none() && !v.help);
    }
}

#[test]
fn all_tabs_share_one_intent_and_lock_rate_in_every_input_path() {
    for tab in [Tab::Scope, Tab::Spectrum, Tab::Recordings] {
        for active in [false, true] {
            let mut view = View::default();
            let mut input = Input::default();
            click(&mut view, &mut input, Action::Tab(tab));
            if active {
                view.library.active = Some((capture(1), Instant::now()));
            }
            for c in ['r', 'R'] {
                key(&mut view, KeyCode::Char(c));
                assert!(std::mem::take(&mut view.library.requested));
                for kind in [KeyEventKind::Release, KeyEventKind::Repeat] {
                    let mut k: KeyEvent = KeyCode::Char(c).into();
                    k.kind = kind;
                    input.event(&mut view, Event::Key(k));
                    assert!(!view.library.requested);
                }
            }
            let (x, y) = click(&mut view, &mut input, Action::Record);
            assert!(std::mem::take(&mut view.library.requested));
            input.event(
                &mut view,
                mouse(MouseEventKind::Down(MouseButton::Left), x, y),
            );
            assert!(!view.library.requested);
            let screen = display::render(&view, (120, 30), None);
            if active && tab == Tab::Recordings {
                assert_eq!(screen.targets.at(104, 6), Some(Action::Record));
            }
            let rate_available = !active && tab != Tab::Recordings;
            assert_eq!(
                (0..30).any(
                    |row| (0..120).any(|col| screen.targets.at(col, row) == Some(Action::Rate))
                ),
                rate_available
            );
            input.targets = screen.targets;
            input.event(&mut view, Event::Resize(80, 24));
            input.event(
                &mut view,
                mouse(MouseEventKind::Down(MouseButton::Left), x, y),
            );
            type_keys(&mut view, "?r?");
            if tab == Tab::Scope {
                type_keys(&mut view, "er");
                key(&mut view, KeyCode::Esc);
            }
            type_keys(&mut view, ":rvq");
            key(&mut view, KeyCode::Esc);
            assert!(!view.library.requested);
            for keyboard in [true, false] {
                type_keys(&mut view, ":");
                let list = text(&display::render(&view, (80, 24), None));
                assert_eq!(list.contains("Cycle sample rate"), rate_available);
                assert!(list.contains(if active {
                    "Stop recording"
                } else {
                    "Start recording"
                }));
                type_keys(&mut view, "record");
                if keyboard {
                    key(&mut view, KeyCode::Enter);
                } else {
                    click(&mut view, &mut input, Action::Choose(0));
                }
                assert!(view.palette.is_none() && std::mem::take(&mut view.library.requested));
            }
            type_keys(&mut view, "f");
            assert_eq!(view.settings != SETTINGS, rate_available);
        }
    }
}

#[test]
fn scroll_stops_at_last_full_page_and_reflows_after_resize() {
    let mut v = View::default();
    v.tab = Tab::Recordings;
    for number in 1..=8 {
        v.library.saved.push(Saved {
            mixed_rate: false,
            capture: capture(number),
            elapsed: Duration::from_secs(1),
            frames: 62,
        });
        if number == 2 {
            key(&mut v, KeyCode::Down);
            let t = text(&display::render(&v, (80, 24), None));
            assert!(t.contains("Capture 02") && t.contains("Capture 01"));
        }
    }
    for _ in 0..10 {
        key(&mut v, KeyCode::Down);
    }
    for (size, offset, first) in [
        ((80, 24), 3, "Capture 05"),
        ((120, 30), 2, "Capture 06"),
        ((140, 40), 0, "Capture 08"),
    ] {
        library::clamp_scroll(&mut v.library, size);
        let t = text(&display::render(&v, size, None));
        assert_eq!(v.library.offset, offset);
        assert!(t.contains(first) && t.contains("Capture 01"));
    }
}

#[test]
fn long_running_session_preserves_controls_and_reaches_oldest_file() {
    let mut v = View::default();
    v.accept(fixture()).unwrap();
    type_keys(&mut v, " Cvv");
    for number in 1..=12 {
        v.library.saved.push(Saved {
            mixed_rate: false,
            capture: capture(number),
            elapsed: Duration::from_secs(61723),
            frames: u64::MAX,
        });
    }
    v.library.active = Some((capture(13), Instant::now() - Duration::from_secs(61723)));
    for width in [80, 107, 108, 512, u16::MAX] {
        let screen = display::render(&v, (width, 24), None);
        let t = text(&screen);
        for part in [
            "Recordings 12",
            "Simulated",
            "■ Stop 1028:",
            "Stop recording",
            "Capture 12",
            "CH1",
            "CH2",
            "18446744073709551615",
            "12.isds",
            ": Commands",
            "q Quit",
        ] {
            assert!(t.contains(part), "{width}: {part}");
        }
        assert!(!t.contains("01.isds"));
        for _ in 0..15 {
            key(&mut v, KeyCode::PageDown);
        }
        assert!(text(&display::render(&v, (width, 24), None)).contains("01.isds"));
        for _ in 0..15 {
            key(&mut v, KeyCode::PageUp);
        }
        assert_eq!(v.library.offset, 0);
        type_keys(&mut v, "lmcgtse12f+=v");
        assert!(v.cursors.visible && v.held);
        assert_eq!(v.target, 0);
        let t = text(&display::render(&v, (width, 24), None));
        assert!(
            (t.contains("Freeze") || t.contains("Held"))
                && t.contains("■ Stop")
                && t.contains("Simulated")
        );
        type_keys(&mut v, "vv");
    }
}
