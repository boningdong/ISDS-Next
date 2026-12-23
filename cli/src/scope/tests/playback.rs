use super::super::{
    input::{Action, Input},
    recording::{Capture, Saved},
    view::Tab,
};
use super::layouts::{click, mouse};
use super::*;
use crossterm::event::{
    Event,
    MouseButton::Left,
    MouseEventKind::{Down, Drag, Up},
};
use std::fs;

struct Clip(std::path::PathBuf);
impl Drop for Clip {
    fn drop(&mut self) {
        fs::remove_file(&self.0).unwrap();
    }
}

fn clip(v: &mut View) -> Clip {
    let path = std::env::temp_dir().join(format!("playback-{:x}.isds", getrandom::u64().unwrap()));
    let mut writer = isds_recording::Writer::begin(fs::File::create_new(&path).unwrap()).unwrap();
    let mut source = Simulator::new(77);
    source
        .start(Settings {
            rate_hz: 1_000_000,
            samples_per_channel: 16000,
        })
        .unwrap();
    for _ in 0..4 {
        writer.append(&source.pull().unwrap()).unwrap();
    }
    writer.finish().unwrap();
    v.library.saved.push(Saved {
        mixed_rate: false,
        capture: Capture {
            number: 42,
            path: path.display().to_string(),
            rate_hz: 1_000_000,
        },
        elapsed: Duration::ZERO,
        frames: 4,
    });
    v.tab = Tab::Recordings;
    key(v, KeyCode::Enter);
    while v.advance_playback().unwrap() {}
    Clip(path)
}

fn type_keys(v: &mut View, keys: &str) {
    for ch in keys.chars() {
        key(v, KeyCode::Char(ch));
    }
}

#[test]
fn attached_replay_names_the_clip_with_channel_and_reclaim() {
    use isds_session::{Role, attach_shared, fixture as sessions};
    if !shared::isolated("playback::attached_replay_names_the_clip_with_channel_and_reclaim") {
        return;
    }
    let (host, mut client) =
        sessions::simulated(SETTINGS, CHANNELS, |id| Box::new(Simulator::new(id))).unwrap();
    let mut ai = attach_shared(Origin::Simulator, Role::Ai).unwrap();
    let state = ai.inspect().unwrap();
    ai.claim(&state).unwrap();
    let mut v = View::default();
    v.update_session(client.inspect().unwrap());
    let _clip = clip(&mut v);
    type_keys(&mut v, "2");
    for size in [(80, 24), (120, 40), (108, 24), (80, 25)] {
        let s = display::render(&v, size, None);
        let rows = text(&s);
        let footer = &rows.chars().skip((s.h - 1) * s.w).collect::<String>();
        for label in ["Capture 42", "1/4", "Paused", "1 2 CH2"] {
            assert!(footer.contains(label), "{size:?} {label}: {footer}");
        }
        for label in ["Attached", "AI #", "Reclaim", "Shown simulated:77:1"] {
            assert!(rows.contains(label), "{size:?} {label}");
        }
    }
    host.unwrap().shutdown().unwrap();
}

#[test]
fn replay_origin_cursors_and_frame_seek_have_distinct_targets() {
    let mut v = View::default();
    v.accept(fixture()).unwrap();
    let live_id = v.snapshot().unwrap().frame.metadata().id;
    v.percent = 36;
    let config = v.config;
    let _clip = clip(&mut v);
    let mut input = Input::default();
    key(&mut v, KeyCode::PageDown);
    v.advance_playback().unwrap();
    let id = v.snapshot().unwrap().frame.metadata().id;
    assert_eq!(id.session, 77);
    type_keys(&mut v, "fgstea[]C");
    assert!(v.edit.is_none());
    assert_eq!((v.settings, v.config), (SETTINGS, config));
    for (dir, limit) in [(KeyCode::Left, 0), (KeyCode::Right, 100)] {
        for _ in 0..60 {
            key(&mut v, dir);
        }
        assert_eq!(v.percent, limit);
    }
    type_keys(&mut v, "0");
    for size in [(80, 24), (120, 30), (120, 40)] {
        let screen = display::render(&v, size, None);
        for (action, symbol) in [
            (Action::Shift(-1), "←"),
            (Action::Center, "%"),
            (Action::Shift(1), "→"),
        ] {
            assert!(
                screen.buffer.area.positions().any(|p| {
                    screen.buffer[p].symbol() == symbol
                        && screen.targets.at(p.x.into(), p.y.into()) == Some(action)
                }),
                "{size:?} {action:?}"
            );
        }
    }
    let (_, row) = click(&mut v, &mut input, Action::Origin { left: 13, last: 72 });
    for (x, expected) in [(0, 0), (119, 100), (31, 31), (43, 51)] {
        input.event(&mut v, mouse(Drag(Left), x, row));
        assert_eq!(v.percent, expected);
    }
    input.event(&mut v, mouse(Up(Left), 43, row));
    input.event(&mut v, mouse(Drag(Left), 0, row));
    assert_eq!(v.percent, 51);
    key(&mut v, KeyCode::Char('0'));
    assert_eq!(v.cursors.percent, [30, 50]);
    assert_eq!(v.snapshot().unwrap().frame.metadata().id, id);
    v.key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    let snap = v.snapshot().unwrap();
    let d = plot::window(&v, snap).difference(&v, snap).unwrap();
    assert_eq!((d.a, d.b, d.rate_hz), (7620, 8000, 1_000_000));
    let (_, bar) = click(&mut v, &mut input, Action::Seek { left: 44, last: 76 });
    for (x, n) in [(0, 1), (119, 4), (55, 2)] {
        input.event(&mut v, mouse(Drag(Left), x, bar));
        v.advance_playback().unwrap();
        assert_eq!(v.player.as_ref().unwrap().transport.shown, n);
        assert_eq!((v.percent, v.cursors.percent), (50, [31, 50]));
    }
    input.event(&mut v, Event::Resize(80, 24));
    input.event(&mut v, mouse(Drag(Left), 119, bar));
    v.advance_playback().unwrap();
    assert_eq!(v.snapshot().unwrap().frame.metadata().id, id);
    type_keys(&mut v, "r");
    assert_eq!((v.percent, v.config), (36, config));
    assert_eq!(v.snapshot().unwrap().frame.metadata().id, live_id);
    assert!(v.resuming);
}

#[test]
fn read_failure_during_search_invalidates_the_old_command_until_escape() {
    let mut v = View::default();
    let clip = clip(&mut v);
    let original = v.config;
    key(&mut v, KeyCode::End);
    type_keys(&mut v, ":ret");
    let mut input = Input::default();
    input.targets = display::render(&v, (120, 30), None).targets;
    assert_eq!(input.targets.at(36, 10), Some(Action::Choose(0)));
    fs::File::options()
        .write(true)
        .open(&clip.0)
        .unwrap()
        .set_len(10)
        .unwrap();
    v.advance_playback().unwrap();
    assert!(v.snapshot().is_none());
    input.event(&mut v, mouse(Down(Left), 36, 10));
    key(&mut v, KeyCode::Enter);
    type_keys(&mut v, "urn rgq");
    input.event(&mut v, Event::Resize(79, 20));
    input.event(&mut v, Event::Resize(120, 30));
    let screen = text(&display::render(&v, (120, 30), None));
    assert!(screen.contains("return rgq") && screen.contains("Replay failed"));
    assert!(!v.library.requested && v.player.as_ref().unwrap().error.is_some());
    assert_eq!(v.config, original);
    key(&mut v, KeyCode::Esc);
    type_keys(&mut v, "r");
    assert!(v.player.is_none() && v.resuming);
}

#[test]
fn stale_pause_command_at_eof_never_restarts_playback() {
    let mut v = View::default();
    let _clip = clip(&mut v);
    let mut input = Input::default();
    click(&mut v, &mut input, Action::Play(true));
    type_keys(&mut v, ":pause");
    v.player.as_mut().unwrap().transport.seek(4, Instant::now());
    v.advance_playback().unwrap();
    key(&mut v, KeyCode::Enter);
    v.advance_playback().unwrap();
    let t = &v.player.as_ref().unwrap().transport;
    assert_eq!(t.shown, 4);
    assert!(!t.playing());
    type_keys(&mut v, ":play");
    key(&mut v, KeyCode::Enter);
    v.advance_playback().unwrap();
    assert_eq!(v.player.as_ref().unwrap().transport.shown, 1);
}
