use super::*;
use isds_acquisition::{Capabilities, SourceError};
use isds_session::{Rejection, Role, SharedError, attach_shared, fixture as sessions};
use std::sync::mpsc;

pub(super) static RUNNING: AtomicBool = AtomicBool::new(false);

pub(super) fn isolated(name: &str) -> bool {
    isolated_case(name, "")
}

pub(super) fn isolated_case(name: &str, case: &str) -> bool {
    let test = format!("scope::tests::{name}");
    if std::env::var("ISDS_SCOPE_CHILD").as_deref() == Ok(&test) {
        return true;
    }
    let home = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("t{:x}", getrandom::u32().unwrap()));
    std::fs::create_dir(&home).unwrap();
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &test, "--nocapture"])
        .env("ISDS_SCOPE_CHILD", &test)
        .env("ISDS_PTY_CASE", case)
        .env(if cfg!(windows) { "USERPROFILE" } else { "HOME" }, &home)
        .current_dir(&home)
        .status()
        .unwrap();
    std::fs::remove_dir_all(home).unwrap();
    assert!(result.success());
    false
}

#[test]
fn raw_contender_never_pulls() {
    if !isolated("shared::raw_contender_never_pulls") {
        return;
    }
    let settings = initial(Origin::Device);
    let (owner, client) = sessions::raw(settings, |s| Ok(device::raw(s))).unwrap();
    let (other, reader) = sessions::raw(settings, |_| panic!("second owner")).unwrap();
    assert!(other.is_none());
    assert_eq!(client.identity(), reader.identity());
    assert!(owner.unwrap().shutdown().unwrap().failure.is_none());
}

#[test]
fn frozen_draft_and_palette_do_not_survive_a_control_change() {
    if !isolated("shared::frozen_draft_and_palette_do_not_survive_a_control_change") {
        return;
    }
    let (host, client) =
        sessions::simulated(SETTINGS, CHANNELS, |id| Box::new(Simulator::new(id))).unwrap();
    let mut session = session::Live::new(client);
    let mut v = View::default();
    session.refresh(&mut v).unwrap();
    v.held = true;
    for c in "f:sample".chars() {
        key(&mut v, KeyCode::Char(c));
    }
    assert_ne!(v.settings, SETTINGS);
    let mut ai = attach_shared(Origin::Simulator, Role::Ai).unwrap();
    let state = ai.inspect().unwrap();
    let grant = ai.claim(&state).unwrap();
    session.refresh(&mut v).unwrap();
    assert_eq!(v.settings, SETTINGS);
    let locked = display::render(&v, (80, 24), None);
    assert!(text(&locked).contains("Rate locked · reopen Commands"));
    assert!(text(&locked).contains("Reclaim"));
    assert!((0..80).any(|x| locked.targets.at(x, 23) == Some(input::Action::Reclaim)));
    key(&mut v, KeyCode::Enter);
    assert!(v.palette.is_some());
    key(&mut v, KeyCode::Esc);
    for tab in [view::Tab::Scope, view::Tab::Spectrum] {
        v.tab = tab;
        key(&mut v, KeyCode::Char('f'));
        let s = display::render(&v, (80, 24), None);
        assert!(!(0..24).any(|y| (0..80).any(|x| s.targets.at(x, y) == Some(input::Action::Rate))));
        assert_eq!(v.settings, SETTINGS);
    }
    session.reclaim(&mut v).unwrap();
    assert!(ai.configure(&grant, SETTINGS).is_err());
    v.resume();
    session.refresh(&mut v).unwrap();
    assert_eq!(ai.inspect().unwrap().revision, 1);
    // A stale operator request is rejected even if the grant has already gone.
    key(&mut v, KeyCode::Char('f'));
    let basis = ai.inspect().unwrap();
    let grant = ai.claim(&basis).unwrap();
    ai.release(&grant).unwrap();
    session.refresh(&mut v).unwrap();
    assert_eq!(v.notice, Some("stale_control"));
    assert_eq!(v.settings, SETTINGS);
    assert_eq!(ai.inspect().unwrap().revision, 1);
    host.unwrap().shutdown().unwrap();
}

// Hold publication at the start, the in-flight rate change and the end of
// the interval. The real worker still validates and publishes every frame.
struct GatedSimulator {
    sim: Simulator,
    held: mpsc::Sender<u64>,
    resume: mpsc::Receiver<()>,
}

const LAST: u64 = 7;
const WATCH: Duration = Duration::from_secs(5);

impl Source for GatedSimulator {
    fn capabilities(&self) -> Capabilities<'_> {
        self.sim.capabilities()
    }
    fn start(&mut self, settings: Settings) -> Result<(), SourceError> {
        self.sim.start(settings)
    }
    fn configure(&mut self, settings: Settings) -> Result<(), SourceError> {
        self.sim.configure(settings)
    }
    fn pull(&mut self) -> Result<Frame, SourceError> {
        let frame = self.sim.pull()?;
        let number = frame.metadata().id.number;
        if number <= 2 || number == LAST + 1 {
            self.held.send(number).unwrap();
            self.resume.recv_timeout(WATCH).unwrap();
        }
        Ok(frame)
    }
    fn stop(&mut self) -> Result<(), SourceError> {
        self.sim.stop()
    }
}

#[test]
fn record_across_settings_while_the_display_waits() {
    if !isolated("shared::record_across_settings_while_the_display_waits") {
        return;
    }
    let (held, blocked) = mpsc::channel();
    let (resume, permits) = mpsc::channel();
    let (host, client) = sessions::simulated(SETTINGS, CHANNELS, |id| {
        Box::new(GatedSimulator {
            sim: Simulator::new(id),
            held,
            resume: permits,
        })
    })
    .unwrap();
    assert_eq!(blocked.recv_timeout(WATCH).unwrap(), 1);
    let id = client.identity();
    let mut live = session::Live::new(client);
    let mut v = View::default();
    v.config.level_v = 10.;
    v.config.mode = isds_acquisition::trigger::Mode::Normal;
    let deadline = Instant::now() + WATCH;
    let first_path = format!("capture-{:016x}-01.isds", id.instance);
    std::fs::write(&first_path, b"keep").unwrap();
    v.library.toggle(id, SETTINGS.rate_hz, false, &RUNNING);
    while !v.library.check() {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert_eq!(v.library.failure.as_ref().unwrap().code, "recording_exists");
    assert_eq!(std::fs::read(first_path).unwrap(), b"keep");
    v.library.toggle(id, SETTINGS.rate_hz, false, &RUNNING);
    while !v.library.observing() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    resume.send(()).unwrap();
    assert_eq!(blocked.recv_timeout(WATCH).unwrap(), 2);
    while !v.waiting {
        live.refresh(&mut v).unwrap();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(v.snapshot().is_none());
    let mut other = attach_shared(Origin::Simulator, Role::Operator).unwrap();
    let basis = other.inspect().unwrap();
    let second = Settings {
        rate_hz: 4_000_000,
        samples_per_channel: 801,
    };
    let change = other.configure(&basis, second).unwrap();
    assert_eq!(change.latest, 1);
    // No display polls during these pulls. The recording must still include every ID.
    resume.send(()).unwrap();
    assert_eq!(blocked.recv_timeout(WATCH).unwrap(), LAST + 1);
    assert_eq!(other.inspect().unwrap().latest, LAST);
    v.library.toggle(id, SETTINGS.rate_hz, false, &RUNNING);
    assert!(v.library.stopping);
    while !v.library.check() {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert!(v.library.failure.is_none());
    let saved = &v.library.saved[0];
    assert!(saved.mixed_rate);
    assert_eq!(saved.frames, LAST);
    // Pin the complete interval with one exact read per ID before resuming.
    let expected: Vec<_> = (1..=LAST)
        .map(|number| {
            let capture = other.exact(id.capture_id(number)).unwrap();
            let (revision, settings) = if number <= 2 {
                (1, SETTINGS)
            } else {
                (change.revision, second)
            };
            assert_eq!(capture.revision, revision);
            assert_eq!(capture.frame.metadata().requested, settings);
            capture.frame
        })
        .collect();
    resume.send(()).unwrap();
    // Force real count-based eviction before the first offline decode.
    let retained = loop {
        let state = other.inspect().unwrap();
        if state.latest >= LAST + 32 {
            break state;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(retained.oldest, retained.latest - 31);
    assert!(matches!(
        other.exact(id.capture_id(LAST)),
        Err(SharedError::Rejected(Rejection::Expired))
    ));
    eprintln!(
        "pinned 1..={LAST}; retained {}..={}; last recorded ID expired before decode",
        retained.oldest, retained.latest
    );
    let mut reader =
        isds_recording::Reader::open(std::fs::File::open(&saved.capture.path).unwrap()).unwrap();
    for (number, original) in (1..=LAST).zip(expected) {
        let frame = reader
            .next_frame()
            .unwrap()
            .expect("missing recorded frame");
        assert_eq!(frame.metadata().id, id.capture_id(number));
        assert_eq!(frame, original);
    }
    assert!(reader.next_frame().unwrap().is_none());
    host.unwrap().shutdown().unwrap();
}

#[test]
fn trigger_editor_survives_settings_and_resize() {
    if !isolated("shared::trigger_editor_survives_settings_and_resize") {
        return;
    }
    let (host, mut client) =
        sessions::simulated(SETTINGS, CHANNELS, |id| Box::new(Simulator::new(id))).unwrap();
    let mut v = View::default();
    v.owner = host.is_some();
    v.update_session(client.inspect().unwrap());
    v.accept(fixture()).unwrap();
    key(&mut v, KeyCode::Char(' '));
    let mut input = input::Input::default();
    for layout in [
        view::Layout::Top,
        view::Layout::OnPlot,
        view::Layout::Sidebar,
    ] {
        v.layout = layout;
        for size in [
            (80, 24),
            (107, 25),
            (108, 24),
            (120, 30),
            (120, 34),
            (120, 40),
        ] {
            v.settings_open = Some(true);
            let render = |v: &View| text(&display::render(v, size, None));
            assert!(render(&v).contains("F10 Close"));
            key(&mut v, KeyCode::Char('e'));
            assert!(render(&v).contains('▏'), "{layout:?} {size:?}");
            for draft in ["2", "2.", "2.6", "2.67"] {
                key(&mut v, KeyCode::Char(draft.chars().last().unwrap()));
                assert!(render(&v).contains(&format!("{draft}▏")));
            }
            for dims in [(120, 40), (80, 24), size] {
                input.event(&mut v, crossterm::event::Event::Resize(dims.0, dims.1));
                let frame = text(&display::render(&v, dims, None));
                assert!(
                    frame.contains("2.67▏") && frame.contains("Enter Apply"),
                    "{layout:?} {dims:?}"
                );
            }
            assert_eq!(v.config.level_v, 1.65);
            key(&mut v, KeyCode::Enter);
            assert!(!render(&v).contains('▏') && render(&v).contains("F10 Close"));
            key(&mut v, KeyCode::F(10));
            let s = display::render(&v, size, None);
            let pos = s
                .buffer
                .area
                .positions()
                .find(|p| {
                    s.buffer[*p].symbol() == "2"
                        && s.targets.at(p.x.into(), p.y.into()) == Some(input::Action::Edit)
                })
                .unwrap();
            assert!(text(&s).contains("2.67"));
            input.targets = s.targets;
            input.event(
                &mut v,
                layouts::mouse(
                    crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
                    pos.x.into(),
                    pos.y.into(),
                ),
            );
            assert!(render(&v).contains('▏'));
            for ch in "3.14".chars() {
                key(&mut v, KeyCode::Char(ch));
            }
            assert!(render(&v).contains("3.14▏"));
            key(&mut v, KeyCode::Esc);
            assert_eq!(v.config.level_v, 2.67);
            assert!(render(&v).contains("2.67") && !render(&v).contains('▏'));
            v.config.level_v = 1.65;
        }
    }
    host.unwrap().shutdown().unwrap();
}

#[test]
fn selected_channel_remains_visible_with_reclaim_after_resize() {
    use crossterm::event::{Event, MouseButton, MouseEventKind};
    if !isolated("shared::selected_channel_remains_visible_with_reclaim_after_resize") {
        return;
    }
    let (host, client) =
        sessions::simulated(SETTINGS, CHANNELS, |id| Box::new(Simulator::new(id))).unwrap();
    let mut live = session::Live::new(client);
    let mut ai = attach_shared(Origin::Simulator, Role::Ai).unwrap();
    let basis = ai.inspect().unwrap();
    ai.claim(&basis).unwrap();
    let mut v = View::default();
    v.owner = host.is_some();
    live.refresh(&mut v).unwrap();
    v.accept(fixture()).unwrap();
    key(&mut v, KeyCode::Char(' '));
    let mut ui = Interaction::default();
    for size in [(80, 24), (120, 30), (108, 24), (107, 25)] {
        ui.painted_size = Some(size);
        ui.input.event(&mut v, Event::Resize(size.0, size.1));
        let first = display::render(&v, size, None);
        assert!(text(&first).contains("1 2 CH1"));
        key(&mut v, KeyCode::Char('2'));
        let second = display::render(&v, size, None);
        assert_ne!(first.buffer, second.buffer);
        let rows = text(&second);
        for label in ["Owner", "AI #", "Reclaim", "1 2 CH2", "Shown simulated:"] {
            assert!(rows.contains(label), "{size:?} {label}");
        }
        assert!(!rows.contains("1 2 CH1"));
        let click = |s: &Screen, action, symbol: &str| {
            let p = s
                .buffer
                .area
                .positions()
                .find(|p| {
                    s.buffer[*p].symbol() == symbol
                        && s.targets.at(p.x.into(), p.y.into()) == Some(action)
                })
                .unwrap();
            layouts::mouse(
                MouseEventKind::Down(MouseButton::Left),
                p.x.into(),
                p.y.into(),
            )
        };
        let title = click(&second, input::Action::Target(0), "C");
        ui.input.targets = second.targets;
        ui.input.event(&mut v, title);
        let selected = display::render(&v, size, None);
        assert!(text(&selected).contains("1 2 CH1"));
        let plus = click(&selected, input::Action::Scale(1, 1), "+");
        ui.input.targets = selected.targets;
        ui.input.event(&mut v, plus);
        assert!(text(&display::render(&v, size, None)).contains("1 2 CH2"));
        assert_eq!((v.lanes[0].volts(), v.lanes[1].volts()), (1., 2.));
        key(&mut v, KeyCode::Char('_'));
        key(&mut v, KeyCode::Char('1'));
        if size == (107, 25) {
            let frame = display::render(&v, size, None);
            let reclaim = click(&frame, input::Action::Reclaim, "R");
            ui.input.targets = frame.targets;
            ui.handle(reclaim, Some(&mut live), &mut v, &RUNNING)
                .unwrap();
            assert!(text(&display::render(&v, size, None)).contains("Operator"));
        }
    }
    host.unwrap().shutdown().unwrap();
}

#[test]
fn pending_footer_keeps_one_working_command_and_the_selected_channel() {
    use crossterm::event::{Event, MouseButton, MouseEventKind};
    use input::Action;
    if !isolated("shared::pending_footer_keeps_one_working_command_and_the_selected_channel") {
        return;
    }
    let (host, mut client) =
        sessions::simulated(SETTINGS, CHANNELS, |id| Box::new(Simulator::new(id))).unwrap();
    let mut peer = attach_shared(Origin::Simulator, Role::Ai).unwrap();
    let basis = peer.inspect().unwrap();
    peer.claim(&basis).unwrap();
    let mut input = input::Input::default();
    for owner in [true, false] {
        let mut v = View::default();
        v.owner = owner;
        v.update_session(client.inspect().unwrap());
        let mut sim = Simulator::new(5);
        sim.start(SETTINGS).unwrap();
        for _ in 0..2 {
            v.accept(sim.pull().unwrap()).unwrap();
        }
        for c in " e2.67".chars() {
            key(&mut v, KeyCode::Char(c));
        }
        key(&mut v, KeyCode::Enter);
        assert!(v.held && v.pending());
        for history in [false, true] {
            if history {
                key(&mut v, KeyCode::PageUp);
            }
            assert_eq!(v.history_position().is_some(), history);
            for (w, h) in (80..=110).flat_map(|w| [(w, 26), (w, 27)]).chain(
                [80, 107, 108, 109, 120]
                    .into_iter()
                    .flat_map(|w| [24, 25, 28, 29, 30, 33, 34, 35, 37, 38, 39, 40].map(|h| (w, h))),
            ) {
                input.event(&mut v, Event::Resize(w, h));
                key(&mut v, KeyCode::Char('2'));
                let s = display::render(&v, (w, h), None);
                let rows = text(&s);
                let footer: String = rows.chars().skip((s.h - 1) * s.w).collect();
                for label in [
                    if owner { "Owner" } else { "Attached" },
                    "Reclaim",
                    "1 2 CH2",
                    "Pending",
                    "Shown: 1 MSa/s CH1↑ 1.65 V",
                    "Shown simulated:5:",
                ] {
                    assert!(rows.contains(label), "{w}x{h} missing {label}: {footer}");
                }
                let label = ": Commands";
                assert_eq!(rows.matches(label).count(), 1, "{w}x{h}: {footer}");
                let x = footer.split_once(label).unwrap().0.chars().count();
                for col in 0..s.w {
                    assert_eq!(
                        s.targets.at(col, s.h - 1) == Some(Action::Commands),
                        (x..x + label.len()).contains(&col),
                        "{w}x{h} col {col}"
                    );
                }
                if w == 80 {
                    input.targets = s.targets;
                    input.event(
                        &mut v,
                        layouts::mouse(MouseEventKind::Down(MouseButton::Left), x + 3, s.h - 1),
                    );
                    assert!(v.palette.is_some());
                    key(&mut v, KeyCode::Esc);
                    key(&mut v, KeyCode::Char('1'));
                    let first = display::render(&v, (w, h), None);
                    assert!(text(&first).contains("1 2 CH1"));
                    let p = first
                        .buffer
                        .area
                        .positions()
                        .find(|p| {
                            first.buffer[*p].symbol() == "C"
                                && first.targets.at(p.x.into(), p.y.into())
                                    == Some(Action::Target(1))
                        })
                        .unwrap();
                    input.targets = first.targets;
                    input.event(
                        &mut v,
                        layouts::mouse(
                            MouseEventKind::Down(MouseButton::Left),
                            p.x.into(),
                            p.y.into(),
                        ),
                    );
                    assert!(text(&display::render(&v, (w, h), None)).contains("1 2 CH2"));
                }
            }
        }
    }
    host.unwrap().shutdown().unwrap();
}

#[test]
fn compact_session_preserves_full_id_when_settings_change() {
    if !isolated("shared::compact_session_preserves_full_id_when_settings_change") {
        return;
    }
    let (host, mut client) =
        sessions::simulated(SETTINGS, CHANNELS, |id| Box::new(Simulator::new(id))).unwrap();
    let mut v = View::default();
    v.update_session(client.inspect().unwrap());
    v.accept(fixture()).unwrap();
    let id = v.snapshot().unwrap().frame.metadata().id;
    v.notice = Some("Rate draft cancelled");
    for w in [80, 107, 108, 120] {
        for h in [24, 25, 26, 30, 48, 50] {
            for tab in [view::Tab::Scope, view::Tab::Spectrum, view::Tab::Recordings] {
                v.tab = tab;
                for _ in 0..3 {
                    v.layout = v.layout.next();
                    v.config.mode = isds_acquisition::trigger::Mode::Single;
                    v.cursors.visible = true;
                    let s = display::render(&v, (w, h), None);
                    assert!(text(&s).contains(&format!(
                        "simulated:{}:{}  1000000 Hz ×16000",
                        id.session, id.number
                    )));
                    if tab == view::Tab::Scope {
                        assert!(text(&s).contains("Arm"));
                    }
                }
            }
            v.help = true;
            v.tab = view::Tab::Scope;
            let s = display::render(&v, (w, h), None);
            assert!(text(&s).contains("Scope") && text(&s).contains("Navigation"));
            v.help = false;
        }
    }
    host.unwrap().shutdown().unwrap();
}

#[test]
#[ignore = "interactive simulator peer for PTY tests"]
fn controller() {
    use std::io::BufRead;
    let mut ai = attach_shared(Origin::Simulator, Role::Ai).unwrap();
    let mut basis = ai.inspect().unwrap();
    for line in std::io::stdin().lock().lines() {
        let command = line.unwrap();
        let result = match command.as_str() {
            "claim" => {
                let state = ai.inspect().unwrap();
                ai.claim(&state)
            }
            "release" => ai.release(&basis),
            "write" => ai.configure(
                &basis,
                Settings {
                    rate_hz: 4_000_000,
                    ..basis.settings()
                },
            ),
            "inspect" => ai.inspect(),
            _ => panic!("unknown command"),
        };
        if command != "inspect"
            && let Ok(snapshot) = &result
        {
            basis = snapshot.clone();
        }
        eprintln!("{command}: {result:?}");
    }
}
