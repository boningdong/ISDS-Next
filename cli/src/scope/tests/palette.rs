use super::super::input::{Action, Input};
use super::layouts::{click, mouse};
use super::*;
use crossterm::event::{Event, MouseButton, MouseEventKind};

fn type_keys(v: &mut View, seq: &str) {
    for c in seq.chars() {
        key(v, KeyCode::Char(c));
    }
}

#[test]
fn palette_results_match_shortcuts_and_do_not_expose_future_commands() {
    let mut v = View::default();
    v.accept(fixture()).unwrap();
    let screen = |v: &View| display::render(v, (80, 24), None);
    type_keys(&mut v, ":");
    let list = text(&screen(&v));
    assert!(list.contains("Next view"));
    assert!(list.contains("Start recording"));
    for absent in ["Increase span", "Replay"] {
        assert!(!list.contains(absent));
    }
    key(&mut v, KeyCode::Esc);
    let mut other = View::default();
    other.accept(fixture()).unwrap();
    for (shortcut, query) in [
        (' ', "sPaCe F"),
        ('l', "channel lay"),
        ('m', "overlay"),
        ('C', "toggle"),
        ('t', "trigger edge"),
        ('[', "["),
        (']', "raise"),
        ('2', "CH2"),
        ('1', "CH1"),
        (' ', "Resume"),
    ] {
        key(&mut other, KeyCode::Char(shortcut));
        type_keys(&mut v, ":");
        type_keys(&mut v, query);
        key(&mut v, KeyCode::Enter);
        assert!(v.palette.is_none());
        assert!(
            screen(&v).buffer.content == screen(&other).buffer.content,
            "{query}"
        );
    }
}

#[test]
fn filter_is_modal_bounded_and_rejects_stale_mouse_rows() {
    let mut v = View::default();
    v.accept(fixture()).unwrap();
    let mut input = Input::default();
    let screen = |v: &View| display::render(v, (120, 30), None);
    type_keys(&mut v, "C");
    click(&mut v, &mut input, Action::Commands);
    input.targets = screen(&v).targets;
    input.event(
        &mut v,
        mouse(MouseEventKind::Down(MouseButton::Left), 1, 29),
    );
    assert!(!v.held);
    for _ in 0..12 {
        key(&mut v, KeyCode::Down);
    }
    assert!(text(&screen(&v)).contains("▸ 2"));
    for _ in 0..12 {
        key(&mut v, KeyCode::Up);
    }
    assert!(text(&screen(&v)).contains("▸ Space"));
    let old = screen(&v);
    assert_eq!(old.targets.at(36, 10), Some(Action::Choose(0)));
    input.targets = old.targets;
    input.event(&mut v, Event::Key(KeyCode::Char('T').into()));
    input.event(
        &mut v,
        mouse(MouseEventKind::Down(MouseButton::Left), 36, 10),
    );
    assert!(v.palette.is_some());
    type_keys(&mut v, "rig");
    key(&mut v, KeyCode::Down);
    assert!(text(&screen(&v)).contains("▸ ["));
    type_keys(&mut v, "g");
    assert!(text(&screen(&v)).contains("▸ T"));
    click(&mut v, &mut input, Action::Choose(2));
    assert_eq!(v.config.level_v, 1.70);
    assert!(v.palette.is_none());
    type_keys(&mut v, ":q");
    type_keys(&mut v, &"f".repeat(100));
    key(&mut v, KeyCode::Enter);
    assert!(text(&screen(&v)).contains("No matches"));
    for _ in 0..40 {
        key(&mut v, KeyCode::Backspace);
    }
    assert!(text(&screen(&v)).contains("▸ Space"));
    click(&mut v, &mut input, Action::Choose(0));
    assert!(v.held);
    type_keys(&mut v, ":rR?C2");
    assert!(v.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)));
    key(&mut v, KeyCode::Esc);
    assert!(v.cursors.visible && v.held && !v.help);
    assert_eq!((v.settings, v.target), (SETTINGS, 0));
    type_keys(&mut v, "?:");
    assert!(v.help && v.palette.is_none());
    key(&mut v, KeyCode::Esc);
    type_keys(&mut v, "e:");
    assert!(v.edit.is_some() && v.palette.is_none());
    key(&mut v, KeyCode::Esc);
    type_keys(&mut v, ":");
    input.event(&mut v, Event::Resize(79, 24));
    assert!(v.palette.is_none());
}
