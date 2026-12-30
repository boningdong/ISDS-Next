use super::*;
use crate::scope::{
    cells::rgb,
    input::Action,
    style::Style,
    view::{Layout, Tab},
};
use ratatui::{layout::Rect, style::Modifier};

fn frozen() -> View {
    let mut v = View::default();
    v.accept(fixture()).unwrap();
    v.held = true;
    v
}

#[test]
fn overview_band_tracks_both_channels_without_changing_the_capture() {
    let mut v = frozen();
    let id = v.snapshot().unwrap().frame.metadata().id;
    let band = |v: &View| {
        let s = display::render(v, (120, 40), None);
        let columns = |y: u16| {
            (0..79u16)
                .filter(|x| s.buffer[(*x, y)].bg == rgb(0x405566))
                .collect::<Vec<_>>()
        };
        assert_eq!(columns(6), columns(7));
        columns(6)
    };
    // 2 ms of a 16 ms frame mapped to 75 columns.
    let first = band(&v);
    assert!((9..=10).contains(&first.len()) && (32..=36).contains(&first[0]));
    v.percent = 0;
    let shifted = band(&v);
    assert!(shifted[0] > first[0]);
    v.time = 3;
    assert!(band(&v).len() > shifted.len());
    assert_eq!(id, v.snapshot().unwrap().frame.metadata().id);
}

#[test]
fn fades_are_local_interrupted_and_settle_at_180_ms() {
    let mut v = frozen();
    let mut style = Style::default();
    let t = Instant::now();
    let size = (120, 40);
    style.render(&v, size, None, t);
    for action in ['v', ':'] {
        key(&mut v, KeyCode::Char(action));
        let first = style.render(&v, size, None, t);
        let region = first.commands.unwrap_or(Rect::new(
            first.active_tab.start as u16,
            first.tab_row as u16,
            first.active_tab.len() as u16,
            1,
        ));
        let middle = style.render(&v, size, None, t + Duration::from_millis(90));
        assert!(style.animating());
        let last = style.render(&v, size, None, t + Duration::from_millis(180));
        assert!(!style.animating());
        let mut changed = 0;
        for pos in last.buffer.area.positions() {
            let a = &first.buffer[pos];
            let b = &middle.buffer[pos];
            let c = &last.buffer[pos];
            if a != c || b != c {
                assert!(region.contains(pos));
                changed += 1;
            }
        }
        assert!(changed > 0 && first.buffer != middle.buffer && middle.buffer != last.buffer);
        eprintln!("{action}: {region:?}, {changed} changed cells, 0 outside");
        style.reduced_motion = true;
        assert_eq!(style.render(&v, size, None, t).buffer, last.buffer);
        style.reduced_motion = false;
    }
    key(&mut v, KeyCode::Esc);
    key(&mut v, KeyCode::Char('v'));
    style.render(&v, size, None, t);
    key(&mut v, KeyCode::Char(':'));
    style.render(&v, size, None, t);
    key(&mut v, KeyCode::Char('q'));
    let small = style.render(&v, (60, 24), None, t);
    assert!(small.commands.is_none());
    key(&mut v, KeyCode::Esc);
    style.reduced_motion = true;
    key(&mut v, KeyCode::Char('v'));
    let instant = style.render(&v, size, None, t);
    assert_eq!(instant.buffer, display::render(&v, size, None).buffer);
    assert!(!style.animating());
}

#[test]
fn compact_and_framed_layouts_keep_hit_regions_bounded() {
    let mut v = frozen();
    v.cursors.visible = true;
    for w in [80, 107, 108, 120] {
        for h in [24, 25, 26, 27, 28, 33, 34, 37, 38, 40, 50] {
            for tab in [Tab::Scope, Tab::Spectrum, Tab::Recordings] {
                v.tab = tab;
                let s = display::render(&v, (w, h), None);
                let row = if h >= 28 {
                    2
                } else if h >= 26 {
                    1
                } else {
                    0
                };
                assert_eq!(s.targets.at(4, row), Some(Action::Tab(Tab::Scope)));
                assert_eq!(
                    s.buffer[(4, row as u16)]
                        .modifier
                        .contains(Modifier::UNDERLINED),
                    tab == Tab::Scope
                );
                if tab == Tab::Recordings {
                    continue;
                }
                assert_eq!(
                    text(&s).contains("Status"),
                    h >= 34 || (tab == Tab::Spectrum && w >= 108)
                );
                if tab == Tab::Spectrum {
                    continue;
                }
                assert_eq!(text(&s).contains("F10 Close"), h >= 38);
                for layout in [Layout::Sidebar, Layout::Top, Layout::OnPlot] {
                    v.layout = layout;
                    for overlay in [true, false] {
                        v.overlay = overlay;
                        v.settings_open = Some(true);
                        let s = display::render(&v, (w, h), None);
                        let rows = text(&s);
                        assert!(
                            rows.contains("Settings › Appearance") && rows.contains("F6 Nerd"),
                            "{w}x{h}"
                        );
                        let close = rows[..rows.find("F10 Close").unwrap()].chars().count();
                        assert_eq!(
                            s.targets.at(close % s.w, close / s.w),
                            Some(Action::Settings(false))
                        );
                        v.settings_open = None;
                    }
                }
            }
        }
    }
}

#[test]
fn keyboard_and_pointer_preferences_converge() {
    let mut v = frozen();
    let mut other = frozen();
    let mut input = input::Input::default();
    layouts::click(&mut other, &mut input, Action::Settings(true));
    for (keycode, action) in [
        (KeyCode::F(3), Action::Corners(None)),
        (KeyCode::F(4), Action::LabelShape),
        (KeyCode::F(5), Action::LabelShape),
        (KeyCode::F(6), Action::Icons),
        (KeyCode::F(8), Action::TriggerLine),
        (KeyCode::F(9), Action::LevelMarker),
        (KeyCode::Char('i'), Action::Tint(0)),
        (KeyCode::Char(','), Action::Tint(-1)),
        (KeyCode::Char('.'), Action::Tint(1)),
        (KeyCode::Char('n'), Action::Motion),
    ] {
        key(&mut v, keycode);
        layouts::click(&mut other, &mut input, action);
        assert!(v.appearance == other.appearance, "{action:?}");
    }
    for _ in 0..30 {
        key(&mut v, KeyCode::Char('.'));
    }
    assert!(text(&display::render(&v, (120, 40), None)).contains("20%"));
    for _ in 0..30 {
        key(&mut v, KeyCode::Char(','));
    }
    assert!(text(&display::render(&v, (120, 40), None)).contains("off"));
    key(&mut v, KeyCode::Char('p'));
    key(&mut v, KeyCode::Char('b'));
    key(&mut v, KeyCode::Enter);
    assert!(text(&display::render(&v, (120, 40), None)).contains("Mixed"));
    key(&mut v, KeyCode::F(3));
    assert!(!text(&display::render(&v, (120, 40), None)).contains("Mixed"));
}
