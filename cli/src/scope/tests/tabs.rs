use super::super::{
    input::{Action, Input},
    view::{Layout, Tab},
};
use super::layouts::{click, mouse};
use super::*;
use crossterm::event::{Event, MouseButton, MouseEventKind};

fn keys(v: &mut View, seq: &str) {
    for c in seq.chars() {
        key(v, KeyCode::Char(c))
    }
}

#[test]
fn spectrum_bin_spacing_keeps_units_in_both_layouts() {
    for (rate_hz, samples_per_channel, label) in [
        (1_000_000, 16_000, "62.5"),
        (1_000_000, 1600, "625"),
        (1_000_000, 1601, "624.60962"),
        (1_000_000, 65_536, "15.25879"),
        (48_000_000, 2, "24000000"),
        (48_000_000, 7, "6.8571429e6"),
    ] {
        let mut sim = Simulator::new(42);
        let mut v = View::default();
        v.settings = Settings {
            rate_hz,
            samples_per_channel,
        };
        sim.start(v.settings).unwrap();
        v.accept(sim.pull().unwrap()).unwrap();
        keys(&mut v, "v");
        for width in [80, 107, 108, 120] {
            let screen = display::render(&v, (width, 24), None);
            let rows = screen.buffer.content.chunks(screen.w);
            let expected = format!("Rectangular · {label} Hz/bin");
            assert!(
                rows.map(|r| r
                    .iter()
                    .map(|c| c.symbol().chars().next().unwrap())
                    .collect::<String>())
                    .any(|row| row.contains(&expected)),
                "{width}: {expected}"
            );
        }
    }
}

#[test]
fn only_current_tab_actions_reach_the_selected_lane() {
    let mut v = View::default();
    v.accept(fixture()).unwrap();
    let mut input = Input::default();
    let down = |x| mouse(MouseEventKind::Down(MouseButton::Left), x, 3);
    click(&mut v, &mut input, Action::Layout(Layout::Top));
    keys(&mut v, " 1_2_C");
    input.targets = display::render(&v, (80, 24), None).targets;
    input.event(&mut v, Event::Key(KeyCode::Char('v').into()));
    input.event(&mut v, down(13));
    for x in [1, 4, 12, 13, 41, 44, 52, 53] {
        input.targets = display::render(&v, (80, 24), None).targets;
        input.event(&mut v, down(x));
    }
    let config = v.config;
    keys(&mut v, "lmcgt[]searR+_");
    key(&mut v, KeyCode::Esc);
    assert!(v.held && v.cursors.visible && !v.overlay && v.edit.is_none());
    assert_eq!(
        (v.config, v.layout, v.tab),
        (config, Layout::Top, Tab::Spectrum)
    );
    assert_eq!(v.lanes.each_ref().map(|l| l.volts()), [0.5, 0.5]);
    click(&mut v, &mut input, Action::Tab(Tab::Scope));
    for (i, x) in [4, 44].into_iter().enumerate() {
        for offset in 0..9 {
            input.targets = display::render(&v, (80, 24), None).targets;
            input.event(&mut v, down(x + offset));
        }
        for (step, expected) in [(-1, 0.5), (1, 1.), (-1, 0.5), (1, 1.)] {
            click(&mut v, &mut input, Action::Scale(i, step));
            assert_eq!((v.target, v.lanes[i].volts()), (1, expected));
            assert_eq!(v.lanes[1 - i].volts(), if i == 0 { 0.5 } else { 1. });
        }
    }
    keys(&mut v, "V_");
    assert_eq!(v.lanes[1].volts(), 1.);
    keys(&mut v, "+");
    assert_eq!(v.lanes[1].volts(), 1.);
}

#[test]
fn spectrum_palette_and_current_mouse_targets_follow_the_display() {
    let mut v = View::default();
    let mut input = Input::default();
    keys(&mut v, ":next view");
    key(&mut v, KeyCode::Enter);
    let screen = |v: &View| display::render(v, (120, 30), None);
    assert!(text(&screen(&v)).contains("Waiting for the first capture"));
    v.accept(fixture()).unwrap();
    keys(&mut v, ":");
    let list = text(&screen(&v));
    assert!(list.contains("Start recording"));
    for absent in ["trigger", "Toggle cursors", "Cycle channel"] {
        assert!(!list.contains(absent));
    }
    keys(&mut v, "vrq");
    assert!(text(&screen(&v)).contains("No matches"));
    key(&mut v, KeyCode::Esc);
    keys(&mut v, ":increase");
    click(&mut v, &mut input, Action::Choose(0));
    assert_eq!(v.span, 2);
    click(&mut v, &mut input, Action::Span(-1));
    assert_eq!(v.span, 1);
    keys(&mut v, "--");
    assert_eq!(v.span, 0);
    click(&mut v, &mut input, Action::Span(1));
    click(&mut v, &mut input, Action::Target(1));
    click(&mut v, &mut input, Action::Hold);
    click(&mut v, &mut input, Action::Rate);
    assert!(v.pending() && v.held);
    assert_eq!((v.target, v.span, v.settings.rate_hz), (1, 1, 4_000_000));
    for col in 41..51 {
        assert_eq!(
            screen(&v).targets.at(col, 0),
            Some(Action::Tab(Tab::Recordings))
        )
    }
    keys(&mut v, ":next");
    key(&mut v, KeyCode::Enter);
    assert_eq!(v.tab, Tab::Recordings);
    keys(&mut v, "V");
    assert_eq!(v.tab, Tab::Scope);
}

#[test]
fn zoom_span_and_terminal_dimensions_leave_both_rows_unchanged() {
    let mut v = View::default();
    v.accept(fixture()).unwrap();
    keys(&mut v, " v");
    for width in [80, 107, 108, 120, 512, u16::MAX] {
        for (span, hz) in [10, 25, 50].into_iter().enumerate() {
            v.span = span;
            keys(&mut v, "vv=v");
            let s = display::render(&v, (width, 24), None);
            let t = text(&s);
            for label in [
                "▸ Spectrum",
                "▸ 1 · CH1",
                "F0 2.500 kHz",
                "6.0 dBV",
                "-4.2 dBV",
                "-7.7 dBV",
                "-1.4 dBV",
                "-17.0 dBV",
                "-23.9 dBV",
                "-70 dBV",
                "0 kHz",
            ] {
                assert!(t.contains(label), "{label} {width}");
            }
            let right = if width >= 108 { s.w - 39 } else { s.w - 3 };
            let col = 9 + ((right - 9) as f64 * 2.5 / hz as f64).round() as usize;
            assert_eq!(
                s.buffer.content[3 * s.w + col]
                    .symbol()
                    .chars()
                    .next()
                    .unwrap(),
                '▼'
            );
            assert_eq!(
                s.buffer.content[5 * s.w + col]
                    .symbol()
                    .chars()
                    .next()
                    .unwrap(),
                '┃'
            );
            assert!(t.contains(&format!("{hz} kHz span")));
        }
    }
}
