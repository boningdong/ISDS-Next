use super::super::{
    input::{Action, Input},
    view::Layout,
};
use super::*;
use MouseButton::Left;
use MouseEventKind::{Down, Drag, Up};
use crossterm::event::{Event, MouseButton, MouseEvent, MouseEventKind};

pub(super) fn mouse(kind: MouseEventKind, x: usize, y: usize) -> Event {
    Event::Mouse(MouseEvent {
        kind,
        column: x as u16,
        row: y as u16,
        modifiers: KeyModifiers::NONE,
    })
}

pub(super) fn click(v: &mut View, input: &mut Input, a: Action) -> (usize, usize) {
    let s = display::render(v, (120, 30), None);
    let (x, y) = (0..s.h)
        .flat_map(|y| (0..s.w).map(move |x| (x, y)))
        .find(|&(x, y)| s.targets.at(x, y) == Some(a))
        .unwrap_or_else(|| panic!("missing {a:?}"));
    input.targets = s.targets;
    input.event(v, mouse(Down(Left), x, y));
    (x, y)
}

#[test]
fn minimum_scale_fits_between_both_strip_buttons_without_becoming_clickable() {
    let mut v = View::default();
    v.accept(fixture()).unwrap();
    for c in " 1_2_C".chars() {
        key(&mut v, KeyCode::Char(c));
    }
    for layout in [Layout::Top, Layout::OnPlot] {
        v.layout = layout;
        for overlay in [false, true] {
            v.overlay = overlay;
            for width in [80, 81, 107, 108, 109, 120, 512, u16::MAX] {
                key(&mut v, KeyCode::Char('V'));
                let mut input = Input::default();
                input.event(&mut v, Event::Resize(width, 24));
                let spectrum = display::render(&v, (width, 24), None);
                assert!(text(&spectrum).contains("Spectrum · CH2"));
                key(&mut v, KeyCode::Char('v'));
                key(&mut v, KeyCode::Char('v'));
                let s = display::render(&v, (width, 24), None);
                let row: String = s.buffer.content[3 * s.w..4 * s.w]
                    .iter()
                    .map(|c| c.symbol().chars().next().unwrap())
                    .collect();
                assert_eq!(
                    row.matches("0.5 V/div").count(),
                    2,
                    "{layout:?} {overlay} {width}: {row}"
                );
                for (i, (byte, _)) in row.match_indices("0.5 V/div").enumerate() {
                    let x = row[..byte].chars().count();
                    for col in x..x + 9 {
                        assert_eq!(s.targets.at(col, 3), None);
                    }
                    for (start, step) in [(x - 3, -1), (x + 9, 1)] {
                        for col in start..start + 3 {
                            assert_eq!(s.targets.at(col, 3), Some(Action::Scale(i, step)));
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn layout_changes_preserve_history_pending_controls_and_sample_selection() {
    let mut v = View::default();
    let mut sim = Simulator::new(42);
    sim.start(SETTINGS).unwrap();
    for _ in 0..35 {
        v.accept(sim.pull().unwrap()).unwrap();
    }
    key(&mut v, KeyCode::PageUp);
    for c in "2+f]c-".chars() {
        key(&mut v, KeyCode::Char(c));
    }
    key(&mut v, KeyCode::Tab);
    key(&mut v, KeyCode::Up);
    key(&mut v, KeyCode::Left);
    let snap = v.snapshot().unwrap();
    let baseline = snap.readings.clone();
    let diff = plot::window(&v, snap).difference(&v, snap);
    let config = v.config;
    assert_eq!(v.layout, Layout::Sidebar);
    for (layout, label) in [
        (Layout::Sidebar, "B Sidebar"),
        (Layout::OnPlot, "C On plot"),
        (Layout::Top, "A Top"),
    ] {
        assert_eq!(v.layout, layout);
        for overlay in [false, true] {
            assert_eq!(v.overlay, overlay);
            for size in [
                (80, 24),
                (107, 25),
                (108, 24),
                (120, 31),
                (512, 256),
                (u16::MAX, u16::MAX),
            ] {
                key(&mut v, KeyCode::Char('V'));
                let fft = text(&display::render(&v, size, None));
                assert!(fft.contains("Pending") && fft.contains("History 31/32"));
                assert!(fft.contains("Shown: 1 MSa/s") && fft.contains("62.5 Hz/bin"));
                key(&mut v, KeyCode::Char('v'));
                key(&mut v, KeyCode::Char('v'));
                let s = display::render(&v, size, None);
                let t = text(&s);
                for part in [
                    "History 31/32",
                    "Pending",
                    "Shown:",
                    "▸ CH2",
                    "B  Δt",
                    "3.30 V",
                    "2.01 V",
                    "1.32 V",
                    "2.50 kHz",
                    "40.0%",
                    "43.8%",
                    if overlay { "M Split" } else { "M Overlay" },
                ] {
                    assert!(t.contains(part), "{part} {size:?} {layout:?}");
                }
                assert!(t.contains(&format!("▸ {label}")));
                assert_eq!(t.contains("Peak–peak"), layout == Layout::Top);
                assert_eq!(
                    s.buffer.content.len(),
                    usize::from(size.0.min(512)) * usize::from(size.1.min(256))
                );
                for ink in [0xffcb6a, 0x65e0e9] {
                    assert!(
                        s.buffer
                            .content
                            .iter()
                            .any(|c| c.fg == crate::scope::cells::rgb(ink)
                                && ('⠁'..='⣿').contains(&c.symbol().chars().next().unwrap()))
                    );
                }
            }
            let snap = v.snapshot().unwrap();
            assert_eq!(snap.readings, baseline);
            assert_eq!(plot::window(&v, snap).difference(&v, snap), diff);
            assert_eq!(
                (
                    v.config,
                    v.settings.rate_hz,
                    v.time_us(),
                    v.target,
                    v.percent
                ),
                (config, 4_000_000, 100, 1, 48)
            );
            assert_eq!((v.lanes[1].position(), v.lanes[1].volts()), (0.25, 2.));
            key(&mut v, KeyCode::Char('M'));
        }
        key(&mut v, KeyCode::Char('l'));
    }
    assert_eq!(v.layout, Layout::Sidebar);
    key(&mut v, KeyCode::Char(' '));
    sim.configure(v.settings).unwrap();
    v.accept(sim.pull().unwrap()).unwrap();
    assert!(!v.held && !v.pending());
    assert_ne!(v.snapshot().unwrap().readings, baseline);
}

#[test]
fn source_axis_and_both_handles_follow_each_layout() {
    let mut v = View::default();
    v.accept(fixture()).unwrap();
    let mut input = Input::default();
    for layout in [Layout::Top, Layout::Sidebar, Layout::OnPlot] {
        click(&mut v, &mut input, Action::Layout(layout));
        assert_eq!(v.layout, layout);
        for overlay in [false, true] {
            assert_eq!(v.overlay, overlay);
            for i in 0..2 {
                v.target = 1 - i;
                v.config.source = 1 + i as u8;
                v.lanes[i].scale = 1;
                v.lanes[i].quarters = 0;
                for a in [Action::Move(i, 1), Action::Scale(i, 1)] {
                    click(&mut v, &mut input, a);
                }
                assert_eq!((v.target, v.config.source), (1 - i, 1 + i as u8));
                let s = display::render(&v, (120, 30), None);
                let (top, last) = (0..30)
                    .find_map(|y| match s.targets.at(0, y) {
                        Some(Action::Voltage { top, last }) => Some((top, last)),
                        _ => None,
                    })
                    .unwrap();
                let high = if overlay { 9. } else { 5. };
                let low = if overlay { -7. } else { -3. };
                if overlay {
                    assert_eq!(
                        s.buffer.content[top * 120..top * 120 + 9]
                            .iter()
                            .map(|c| c.symbol().chars().next().unwrap())
                            .collect::<String>()
                            .trim(),
                        "9.00 V"
                    );
                    assert_eq!(
                        s.buffer.content[top * 120].fg,
                        crate::scope::cells::rgb([0xffcb6a, 0x65e0e9][i])
                    );
                }
                for (y, expected) in [
                    (0, high),
                    (29, low),
                    (
                        (top + last) / 2,
                        1. + (high - 1.) * ((last - top) % 2) as f64 / (last - top) as f64,
                    ),
                ] {
                    click(&mut v, &mut input, Action::Voltage { top, last });
                    input.event(&mut v, mouse(Drag(Left), 0, y));
                    input.event(&mut v, mouse(Up(Left), 0, y));
                    assert!((v.config.level_v - expected).abs() < 0.0051);
                }
                for (x, p) in [(0, 0), (43, 50), (119, 100)] {
                    click(&mut v, &mut input, Action::Origin { left: 10, last: 76 });
                    input.event(&mut v, mouse(Drag(Left), x, 1));
                    assert_eq!(v.percent, p);
                }
                v.percent = 50;
                v.config.level_v = 1.65;
            }
            click(&mut v, &mut input, Action::Overlay);
        }
    }
}

#[test]
fn changes_invalidate_old_targets_and_drags_before_repaint() {
    for event in [
        Event::FocusLost,
        Event::Resize(79, 23),
        mouse(Up(Left), 0, 0),
        Event::Key(KeyCode::Esc.into()),
        Event::Key(KeyCode::Char('L').into()),
        Event::Key(KeyCode::Char('m').into()),
        Event::Key(KeyCode::Char('V').into()),
        Event::Key(KeyCode::Char('?').into()),
    ] {
        let mut v = View::default();
        v.accept(fixture()).unwrap();
        let mut input = Input::default();
        click(&mut v, &mut input, Action::Origin { left: 10, last: 76 });
        input.event(&mut v, event);
        input.event(&mut v, mouse(Drag(Left), 0, 0));
        assert_eq!(v.percent, 50);
        if v.layout != Layout::Sidebar || v.overlay || v.help {
            input.event(&mut v, mouse(Down(Left), 99, 5));
            assert_eq!(v.lanes[0].volts(), 1.);
        }
    }
}

#[test]
fn shared_cells_union_spikes_runs_and_crossings_while_preserving_blank_margins() {
    let mut v = View::default();
    let f = fixture();
    let mut channels = f.channels().to_vec();
    for (i, c) in channels.iter_mut().enumerate() {
        let mut samples = vec![1.5; 16000];
        samples[8000] = if i == 0 { 5.5 } else { -2.5 };
        samples[8500..].fill(if i == 0 { 0.5 } else { 2.5 });
        c.samples = Samples::Volts(samples);
    }
    v.config.level_v = 10.;
    v.accept(Frame::new(f.metadata().clone(), channels).unwrap())
        .unwrap();
    v.overlay = true;
    v.cursors.visible = true;
    // y=4..=26 (92 dots), 67 columns. Spike at dot x=67 (right half of cell 43).
    let screen = display::render(&v, (120, 30), None);
    assert!(text(&screen).contains("0: midpoint"));
    assert!(text(&screen).contains("↑ 10.00 V"));
    for row in 4..27 {
        let cell = &screen.buffer.content[row * 120 + 43];
        assert!(('⠁'..='⣿').contains(&cell.symbol().chars().next().unwrap()));
        assert_eq!(
            crate::scope::cells::ink(cell.fg),
            match row {
                4..15 => 0xffcb6a,
                15 => 0xfff4ed,
                _ => 0x65e0e9,
            }
        );
    }
    assert_eq!(
        screen.buffer.content[15 * 120 + 43]
            .symbol()
            .chars()
            .next()
            .unwrap(),
        '\u{28bc}'
    );
    assert_eq!(
        screen.buffer.content[15 * 120 + 20]
            .symbol()
            .chars()
            .next()
            .unwrap(),
        '\u{2824}'
    );
    assert_eq!(
        screen.buffer.content[15 * 120 + 20].fg,
        crate::scope::cells::rgb(0xfff4ed)
    );
    v.time = 4;
    v.percent = 100;
    let screen = display::render(&v, (120, 31), None);
    assert!(text(&screen).contains("partial"));
    assert!((4..29).all(|y| {
        !('⠁'..='⣿').contains(
            &screen.buffer.content[y * 120 + 15]
                .symbol()
                .chars()
                .next()
                .unwrap(),
        )
    }));
}
