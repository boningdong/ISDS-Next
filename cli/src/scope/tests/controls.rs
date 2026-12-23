use super::*;
use crate::scope::input::{Action, Input};
use crossterm::event::{Event, KeyEventKind, MouseButton, MouseEvent, MouseEventKind};
use isds_acquisition::{
    Delivery,
    trigger::{Edge, Mode},
};

fn chars(v: &mut View, seq: &str) {
    for c in seq.chars() {
        key(v, KeyCode::Char(c))
    }
}

#[test]
fn recording_requests_do_not_change_advertised_frequencies() {
    for rates in [&[1, 4, 8, 16, 48][..], &[1, 16][..], &[1][..]] {
        let hz = rates.iter().map(|r| r * 1_000_000).collect::<Vec<_>>();
        let mut v = View::new(&hz);
        for expected in hz.iter().cycle().skip(1).take(hz.len()) {
            chars(&mut v, "f");
            assert_eq!(v.settings.rate_hz, *expected);
            for c in ['r', 'R'] {
                for m in [KeyModifiers::NONE, KeyModifiers::SHIFT] {
                    assert!(!v.key(KeyEvent::new(KeyCode::Char(c), m)));
                    assert!(std::mem::take(&mut v.library.requested));
                    assert_eq!(v.settings.rate_hz, *expected)
                }
            }
        }
    }
}

#[test]
fn modifiers_releases_and_modal_keys_cannot_change_unrelated_controls() {
    let mut v = View::default();
    let mut input = Input::default();
    for (c, m) in [
        ('=', KeyModifiers::SHIFT),
        ('-', KeyModifiers::SHIFT),
        ('+', KeyModifiers::NONE),
        ('_', KeyModifiers::NONE),
    ] {
        v.key(KeyEvent::new(KeyCode::Char(c), m));
        assert_eq!(v.time_us(), 200);
        assert_eq!(v.lanes[0].volts(), if "+=".contains(c) { 2. } else { 1. });
    }
    for m in [
        KeyModifiers::CONTROL,
        KeyModifiers::SUPER,
        KeyModifiers::ALT,
    ] {
        assert!(!v.key(KeyEvent::new(KeyCode::Char('f'), m)))
    }
    let mut release = KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE);
    release.kind = KeyEventKind::Release;
    input.event(&mut v, Event::Key(release));
    chars(&mut v, "?fgt2?");
    chars(&mut v, "e--.f");
    let edit = display::render(&v, (80, 24), None);
    assert!(text(&edit).contains("Enter a decimal"));
    assert!(!text(&edit).contains("V/div    ? Help"));
    assert_eq!(edit.targets.at(2, 23), None);
    key(&mut v, KeyCode::Enter);
    assert!(v.edit.is_some());
    key(&mut v, KeyCode::Esc);
    for bad in ["e1x2", "e123456789", "e1e3", "eNaN"] {
        chars(&mut v, bad);
        key(&mut v, KeyCode::Enter);
        assert!(v.edit.is_some());
        key(&mut v, KeyCode::Esc);
    }
    assert_eq!(
        (v.settings, v.config.level_v, v.target),
        (SETTINGS, 1.65, 0)
    );
    for (seq, level) in [("e-123", -10.), ("e99", 10.), ("e1.237", 1.24)] {
        chars(&mut v, seq);
        key(&mut v, KeyCode::Enter);
        assert_eq!(v.config.level_v, level);
    }
    for (k, p) in [(KeyCode::Right, 100), (KeyCode::Left, 0)] {
        for _ in 0..80 {
            key(&mut v, k)
        }
        assert_eq!(v.percent, p)
    }
    chars(&mut v, "0");
    assert_eq!(v.percent, 50);
}

fn pointer(kind: MouseEventKind, x: u16, y: u16) -> Event {
    Event::Mouse(MouseEvent {
        kind,
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    })
}

#[test]
fn painted_lane_buttons_do_not_steal_keyboard_focus_and_drag_uses_source_lane() {
    use MouseEventKind::{Down, Drag, Up};
    let left = MouseButton::Left;
    for (w, h, x, y) in [(120, 30, 83, 5), (80, 24, 1, 19)] {
        let mut v = View::default();
        v.accept(fixture()).unwrap();
        let mut input = Input::default();
        for i in 0..2 {
            v.target = 1 - i;
            let (col, row) = if i == 0 {
                (x, y)
            } else if w == 120 {
                (x, y + 6)
            } else {
                (x + 40, y)
            };
            for j in [16, 34] {
                input.targets = display::render(&v, (w, h), None).targets;
                input.event(&mut v, pointer(Down(left), col + j, row));
                input.event(&mut v, pointer(Up(left), col + j, row));
            }
            assert_eq!((v.target, v.config.source), (1 - i, 1));
            assert_eq!((v.lanes[i].volts(), v.lanes[i].position()), (2., 0.25));
            key(&mut v, KeyCode::Down);
            key(&mut v, KeyCode::Up);
            assert_eq!(v.lanes[i].position(), 0.25);
        }
        chars(&mut v, "s");
        let s = display::render(&v, (w, h), None);
        let row = (0..h)
            .find(|&r| {
                s.buffer.content[usize::from(r * w)]
                    .symbol()
                    .chars()
                    .next()
                    .unwrap()
                    == 'T'
            })
            .unwrap();
        input.targets = s.targets;
        input.event(&mut v, pointer(Down(left), 0, row));
        input.event(&mut v, pointer(Drag(left), 0, 0));
        assert_eq!(v.config.level_v, 5.);
        input.event(&mut v, Event::Resize(60, 10));
        input.event(&mut v, pointer(Drag(left), 0, h));
        input.event(&mut v, pointer(Down(left), 0, row));
        input.event(&mut v, pointer(Drag(left), 0, h));
        assert_eq!(v.config.level_v, 5.);
        assert_eq!(input.targets.at(0, 0), None);
    }
}

fn steps(number: u64, edges: &[usize]) -> Frame {
    let f = fixture();
    let mut meta = f.metadata().clone();
    meta.id.number = number;
    let mut channels = f.channels().to_vec();
    for c in &mut channels {
        let (low, high) = if c.id == 1 { (0., 3.3) } else { (3.3, 0.) };
        let mut a = vec![low; 16000];
        for &i in edges {
            a[i - 1] = 1.65;
            a[i] = high;
        }
        c.samples = Samples::Volts(a)
    }
    Frame::new(meta, channels).unwrap()
}

#[test]
fn history_evicts_oldest_and_holds_only_accepted_captures() {
    use KeyCode::{PageDown, PageUp};
    let mut v = View::default();
    for n in 1..=65 {
        if n <= 2 {
            key(&mut v, PageUp);
            key(&mut v, PageDown);
            assert!(!v.held);
        }
        v.accept(steps(n, &[8000 + n as usize])).unwrap();
    }
    chars(&mut v, "g");
    v.accept(steps(66, &[])).unwrap();
    assert!(v.waiting);
    let mut bytes = 0;
    for n in (34..=65).rev() {
        let a = v.snapshot().unwrap();
        assert_eq!(a.event.unwrap().index, 8000 + n as usize);
        assert_eq!(a.frame.metadata().id.number, n);
        for ch in a.frame.channels() {
            let Samples::Volts(values) = &ch.samples else {
                panic!()
            };
            bytes += values.capacity() * size_of::<f64>();
        }
        key(&mut v, PageUp);
    }
    assert_eq!(bytes, 8_192_000);
    assert_eq!(v.history_position(), Some((1, 32)));
    assert_eq!(v.snapshot().unwrap().frame.metadata().id.number, 34);
    for _ in 0..33 {
        key(&mut v, PageDown)
    }
    assert!(v.held);
    assert_eq!(v.snapshot().unwrap().frame.metadata().id.number, 65);
    chars(&mut v, " ");
    v.deliver(Delivery {
        frame: steps(80, &[42]),
        skipped: 13,
    })
    .unwrap();
    key(&mut v, PageUp);
    assert_eq!(v.snapshot().unwrap().frame.metadata().id.number, 65);
    assert_eq!(v.history_position(), Some((31, 32)));
    assert!(View::default().snapshot().is_none());
}

#[test]
fn mixed_history_preserves_readings_and_trigger_until_fresh_single_hit() {
    let mut v = View::default();
    v.accept(fixture()).unwrap();
    let original = display::render(&v, (120, 30), None);
    chars(&mut v, "fst]");
    let f = steps(2, &[8500]);
    let mut meta = f.metadata().clone();
    meta.applied = Some(v.settings);
    meta.requested = v.settings;
    v.accept(Frame::new(meta, f.channels().to_vec()).unwrap())
        .unwrap();
    assert!(
        v.snapshot().unwrap().readings[0]
            .as_ref()
            .unwrap()
            .statistics
            .mean
            < 0.01
    );
    key(&mut v, KeyCode::PageUp);
    chars(&mut v, "]");
    let held = display::render(&v, (120, 30), Some(28.));
    for expected in [
        "History 1/2",
        "#1 ",
        "1.32 V",
        "Shown: 1 MSa/s CH1↑ 1.65 V",
        "Pending",
    ] {
        assert!(text(&held).contains(expected));
    }
    assert!(!text(&held).contains("fps"));
    for (i, c) in original.buffer.content.iter().enumerate() {
        if ('\u{2800}'..='\u{28ff}').contains(&c.symbol().chars().next().unwrap()) {
            assert_eq!(
                held.buffer.content[i].symbol().chars().next().unwrap(),
                c.symbol().chars().next().unwrap()
            )
        }
    }
    v.accept(steps(3, &[])).unwrap();
    assert!(held.buffer.content == display::render(&v, (120, 30), None).buffer.content);
    chars(&mut v, "ffffst[[gg");
    v.accept(steps(4, &[])).unwrap();
    assert!(v.waiting && !v.held);
    assert_eq!(v.snapshot().unwrap().event.unwrap().index, 8000);
    v.accept(steps(5, &[45])).unwrap();
    assert!(v.held && v.history_position().is_none());
    assert_eq!(v.snapshot().unwrap().frame.metadata().id.number, 5);
    key(&mut v, KeyCode::PageUp);
    chars(&mut v, "a");
    v.accept(steps(6, &[60])).unwrap();
    assert_eq!(v.snapshot().unwrap().event.unwrap().index, 60);
}

#[test]
fn first_hit_and_displayed_zero_follow_distinct_search_origins() {
    for (source, edge) in [(1, Edge::Rising), (2, Edge::Falling)] {
        for (edges, first, zero) in [
            (vec![3], 3, 3),
            (vec![15999], 15999, 15999),
            (vec![3, 8000, 9001], 3, 9001),
        ] {
            let mut v = View::default();
            v.config.source = source;
            v.config.edge = edge;
            v.accept(steps(1, &edges)).unwrap();
            let a = v.snapshot().unwrap();
            assert_eq!(a.first, Some(first));
            assert_eq!(a.event.unwrap().index, zero);
        }
    }
    for (source, edge) in [(1, Edge::Falling), (2, Edge::Rising), (2, Edge::Falling)] {
        let mut v = View::default();
        v.config.source = source;
        v.config.edge = edge;
        v.accept(fixture()).unwrap();
        let a = v.snapshot().unwrap();
        let Samples::Volts(samples) = &a.frame.channels()[source as usize - 1].samples else {
            panic!()
        };
        let i = a.event.unwrap().index;
        assert_eq!(samples[i - 1] < 1.65, edge == Edge::Rising);
        assert_eq!(samples[i] > 1.65, edge == Edge::Rising);
    }
}

#[test]
fn misses_rearm_and_pending_settings_preserve_snapshot_identity() {
    for mode in [Mode::Auto, Mode::Normal, Mode::Single] {
        let mut v = View::default();
        v.config.mode = mode;
        v.accept(steps(1, &[])).unwrap();
        assert_eq!(v.waiting, mode != Mode::Auto);
        assert_eq!(v.snapshot().is_some(), mode == Mode::Auto);
        v.accept(steps(2, &[4])).unwrap();
        assert_eq!(v.held, mode == Mode::Single);
        if mode == Mode::Single {
            chars(&mut v, "fs]");
            v.accept(steps(3, &[4])).unwrap();
            assert!(v.pending() && v.held);
            assert!(
                text(&display::render(&v, (80, 24), None)).contains("Shown: 1 MSa/s CH1↑ 1.65 V")
            );
            chars(&mut v, "ffffs[a");
            assert!(!v.held);
        }
        v.accept(steps(4, &[])).unwrap();
        let id = if mode == Mode::Auto { 4 } else { 2 };
        for m in &v.snapshot().unwrap().readings {
            assert_eq!(m.as_ref().unwrap().capture.number, id)
        }
        v.accept(steps(5, &[7])).unwrap();
        assert_eq!(
            v.snapshot().unwrap().readings[0]
                .as_ref()
                .unwrap()
                .capture
                .number,
            5
        );
        chars(&mut v, "g");
        assert!(!v.held);
    }
}

#[test]
fn malformed_or_stale_deliveries_cannot_replace_the_display() {
    let mut v = View::default();
    v.accept(fixture()).unwrap();
    for case in 0..4 {
        let f = fixture();
        let mut meta = f.metadata().clone();
        meta.id.number = 3;
        let mut channels = f.channels().to_vec();
        match case {
            0 => meta.applied = None,
            1 => channels[1].id = 3,
            2 => channels[0].samples = Samples::AdcCodes(vec![0; 16000]),
            _ => chars(&mut v, "f"),
        }
        assert_eq!(
            v.accept(Frame::new(meta, channels).unwrap())
                .unwrap_err()
                .code,
            "invalid_frame"
        );
        assert_eq!(
            v.snapshot().unwrap().readings[0]
                .as_ref()
                .unwrap()
                .capture
                .number,
            1
        )
    }
}

#[test]
fn every_rate_and_span_keeps_both_lanes_on_the_same_partial_window() {
    let mut sim = Simulator::new(42);
    sim.start(SETTINGS).unwrap();
    let mut v = View::default();
    for rate in [1, 4, 8, 16, 48] {
        assert_eq!(v.settings.rate_hz, rate * 1_000_000);
        sim.configure(v.settings).unwrap();
        v.accept(sim.pull().unwrap()).unwrap();
        if rate == 48 {
            let a = v.snapshot().unwrap();
            assert!(
                a.first.is_none()
                    && a.readings
                        .iter()
                        .all(|r| r.as_ref().unwrap().pulse.is_err())
            );
            sim.pull().unwrap();
            v.deliver(Delivery {
                frame: sim.pull().unwrap(),
                skipped: 1,
            })
            .unwrap();
            assert_eq!(v.snapshot().unwrap().first, Some(6400));
        }
        for (index, span) in [500, 1000, 2000, 5000, 10000].into_iter().enumerate() {
            v.time = index;
            for percent in [0, 17, 50, 100] {
                v.percent = percent;
                let s = display::render(&v, (120, 30), None);
                let origin = 10 + (66 * percent as usize + 50) / 100;
                assert_eq!(
                    s.targets.at(origin, 2),
                    Some(Action::Origin { left: 10, last: 76 })
                );
                let n = span * rate as usize;
                let before = n * percent as usize / 100;
                let zero = v.snapshot().unwrap().event.unwrap().index;
                let snap = v.snapshot().unwrap();
                let diff = plot::window(&v, snap).difference(&v, snap);
                let a = zero as isize + (3 * n / 10) as isize - before as isize;
                let b = a + (n / 5) as isize;
                if a >= 0 && b < 16000 {
                    let d = diff.unwrap();
                    assert_eq!(
                        (d.a, d.b, d.capture),
                        (a as usize, b as usize, snap.frame.metadata().id)
                    );
                } else {
                    assert!(diff.is_none());
                }
                let partial = before > zero || n - before >= 16000 - zero;
                assert_eq!(text(&s).contains("partial"), partial);
                for x in 0..67 {
                    let slot = (x * n + 33) / 66;
                    if slot + zero + n / 60 < before || slot + zero >= before + 16000 + n / 60 {
                        assert!((2..28).all(|y| {
                            !('\u{2800}'..='\u{28ff}').contains(
                                &s.buffer.content[y * 120 + 10 + x]
                                    .symbol()
                                    .chars()
                                    .next()
                                    .unwrap(),
                            )
                        }));
                    }
                }
            }
        }
        chars(&mut v, "f")
    }
}

#[test]
fn cursor_keys_select_original_samples_even_when_guides_share_a_cell() {
    let mut v = View::default();
    chars(&mut v, "C");
    let screen = |v: &View| text(&display::render(v, (108, 24), None));
    assert!(screen(&v).contains("Δt —"));
    v.accept(steps(1, &[8000])).unwrap();
    let difference = |v: &View| {
        let snap = v.snapshot().unwrap();
        plot::window(v, snap).difference(v, snap).unwrap()
    };
    let shift = |v: &mut View, code| assert!(!v.key(KeyEvent::new(code, KeyModifiers::SHIFT)));
    let d = difference(&v);
    assert_eq!((d.a, d.b, d.input.channel), (7600, 8000, 1));
    assert!(screen(&v).contains("A  Δt 400 µs   1/Δt 2.500 kHz"));
    shift(&mut v, KeyCode::Right);
    assert_eq!(v.percent, 50);
    assert!(screen(&v).contains("380 µs   1/Δt 2.632 kHz"));
    chars(&mut v, "2");
    assert_eq!(difference(&v).input.channel, 2);
    for _ in 0..19 {
        shift(&mut v, KeyCode::Right)
    }
    assert!(screen(&v).contains("Δt 0 µs   1/Δt —"));
    assert!(screen(&v).contains("A/B"));
    key(&mut v, KeyCode::Tab);
    shift(&mut v, KeyCode::Left);
    assert!(screen(&v).contains("B  Δt 20 µs"));
    shift(&mut v, KeyCode::Left);
    v.cursors.percent = [48, 49];
    assert!(screen(&v).contains("A/B"));
    assert!(screen(&v).contains("B  Δt 20 µs"));
    for (code, stop) in [(KeyCode::Left, 0), (KeyCode::Right, 100)] {
        for _ in 0..110 {
            shift(&mut v, code)
        }
        assert_eq!(v.cursors.percent, [48, stop]);
    }
    key(&mut v, KeyCode::Left);
    assert_eq!(v.percent, 48);
    chars(&mut v, "?c");
    key(&mut v, KeyCode::Esc);
    assert!(v.cursors.visible);
    chars(&mut v, "e");
    key(&mut v, KeyCode::Esc);
    assert!(v.cursors.visible);
    key(&mut v, KeyCode::Esc);
    assert!(!v.cursors.visible);
}

#[test]
fn zoom_and_resize_use_selected_capture_and_leave_full_readings_intact() {
    let mut v = View::default();
    v.accept(steps(1, &[8000])).unwrap();
    let baseline = v.snapshot().unwrap().readings.clone();
    chars(&mut v, "f");
    let mut sim = Simulator::new(8);
    sim.start(v.settings).unwrap();
    v.accept(sim.pull().unwrap()).unwrap();
    key(&mut v, KeyCode::PageUp);
    chars(&mut v, "c-2+");
    for size in [(80, 24), (107, 24), (108, 24), (120, 30)] {
        let s = display::render(&v, size, None);
        assert!(text(&s).contains("Δt 200 µs   1/Δt 5.000 kHz"));
        assert!(text(&s).contains("-500 µs"));
        let snap = v.snapshot().unwrap();
        assert_eq!(snap.readings, baseline);
        let d = plot::window(&v, snap).difference(&v, snap).unwrap();
        assert_eq!((d.a, d.b, d.rate_hz), (7800, 8000, 1_000_000));
    }
    chars(&mut v, "=");
    assert!(text(&display::render(&v, (80, 24), None)).contains("Δt 400 µs"));
}

#[test]
fn cursor_guides_leave_mouse_zoom_and_both_trigger_drags_available() {
    use MouseEventKind::{Down, Drag, Up};
    for (size, zoom) in [((80, 24), (17, 14)), ((120, 30), (100, 2))] {
        let mut v = View::default();
        v.accept(fixture()).unwrap();
        chars(&mut v, "c ");
        let mut input = Input::default();
        let left = MouseButton::Left;
        for (marker, destination) in [('−', zoom), ('▼', (10, 1)), ('T', (0, 0))] {
            let s = display::render(&v, size, None);
            let (x, y) = if marker == '−' {
                zoom
            } else {
                let i = s
                    .buffer
                    .content
                    .iter()
                    .enumerate()
                    .position(|(index, c)| {
                        c.symbol().chars().next().unwrap() == marker
                            && (marker != 'T' || index % s.w == 0)
                    })
                    .unwrap();
                ((i % s.w) as u16, (i / s.w) as u16)
            };
            input.targets = s.targets;
            input.event(&mut v, pointer(Down(left), x, y));
            input.event(&mut v, pointer(Drag(left), destination.0, destination.1));
            input.event(&mut v, pointer(Up(left), destination.0, destination.1));
        }
        assert_eq!((v.time_us(), v.percent, v.config.level_v), (100, 0, 3.5));
        assert_eq!(v.cursors.percent, [30, 50]);
    }
}

#[test]
fn blank_slots_are_unavailable_even_when_coincident_and_recover_on_free_run() {
    let mut v = View::default();
    chars(&mut v, "c");
    for (n, edge, p) in [(1, 3, 0), (2, 15999, 100)] {
        v.accept(steps(n, &[edge])).unwrap();
        for pair in [[p, 50], [p, p]] {
            v.cursors.percent = pair;
            assert!(text(&display::render(&v, (80, 24), None)).contains("Δt —   1/Δt —"));
        }
    }
    v.accept(steps(3, &[])).unwrap();
    let snap = v.snapshot().unwrap();
    let d = plot::window(&v, snap).difference(&v, snap).unwrap();
    assert_eq!((d.a, d.b), (9000, 9000));
    v.target = 2;
    let snap = v.snapshot().unwrap();
    assert!(plot::window(&v, snap).difference(&v, snap).is_none());
}
