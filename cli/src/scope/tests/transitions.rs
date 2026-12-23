use super::{layouts::mouse, shared::RUNNING, *};
use crossterm::event::{Event, MouseButton, MouseEventKind};
use isds_session::{Rejection, Role, SharedError, attach_shared, fixture};
use std::{fs, path::Path};

fn until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn paint(ui: &mut Interaction, v: &View) -> String {
    let screen = display::render(v, (120, 30), None);
    let cells = text(&screen);
    ui.painted_size = Some((120, 30));
    ui.input.targets = screen.targets;
    cells
}

fn press(ui: &mut Interaction, live: &mut session::Live, v: &mut View, c: char) {
    let event = Event::Key(KeyCode::Char(c).into());
    assert!(!ui.handle(event, Some(live), v, &RUNNING).unwrap());
}

#[test]
fn stop_after_eviction_requires_a_fresh_start() {
    if !shared::isolated_case(
        "transitions::stop_after_eviction_requires_a_fresh_start",
        "stall",
    ) {
        return;
    }
    let (host, client) =
        fixture::simulated(SETTINGS, CHANNELS, |id| Box::new(Simulator::new(id))).unwrap();
    let mut live = session::Live::new(client);
    let mut ui = Interaction::default();
    let mut v = View::default();
    live.refresh(&mut v).unwrap();
    press(&mut ui, &mut live, &mut v, 'r');
    until(|| Path::new("held").exists());
    assert!(paint(&mut ui, &v).contains("■ Stop"));
    let last = live.client.inspect().unwrap().latest;
    until(|| live.client.inspect().unwrap().oldest > last + 1);
    fs::write("released", []).unwrap();
    until(|| v.library.finished());
    press(&mut ui, &mut live, &mut v, 'r');
    assert!(v.library.check());
    assert_eq!(v.library.failure.as_ref().unwrap().code, "capture_expired");
    assert!(!v.library.recording() && v.library.saved.is_empty());
    assert!(!fs::read_dir(".").unwrap().flatten().any(|e| {
        let path = e.path();
        path.is_file()
            && matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("isds" | "partial")
            )
    }));
    assert!(paint(&mut ui, &v).contains("Recording error"));
    press(&mut ui, &mut live, &mut v, 'r');
    assert_eq!(v.library.active.as_ref().unwrap().0.number, 2);
    until(|| v.library.take_capture().is_some());
    press(&mut ui, &mut live, &mut v, 'r');
    until(|| v.library.check());
    assert!(v.library.failure.is_none());
    assert_eq!(v.library.saved.len(), 1);
    assert!(Path::new(&v.library.saved[0].capture.path).is_file());
    host.unwrap().shutdown().unwrap();
}

#[test]
fn first_reclaim_click_uses_the_painted_epoch_across_completion() {
    if !shared::isolated_case(
        "transitions::first_reclaim_click_uses_the_painted_epoch_across_completion",
        "stall",
    ) {
        return;
    }
    for owner in [true, false] {
        for replace in [false, true] {
            let (host, client) =
                fixture::simulated(SETTINGS, CHANNELS, |id| Box::new(Simulator::new(id))).unwrap();
            let mut live = session::Live::new(if owner {
                client
            } else {
                attach_shared(Origin::Simulator, Role::Operator).unwrap()
            });
            let mut ai = attach_shared(Origin::Simulator, Role::Ai).unwrap();
            let state = ai.inspect().unwrap();
            let grant = ai.claim(&state).unwrap();
            let mut v = View::default();
            v.owner = owner;
            let mut ui = Interaction::default();
            live.refresh(&mut v).unwrap();
            press(&mut ui, &mut live, &mut v, 'r');
            until(|| Path::new("held").exists());
            press(&mut ui, &mut live, &mut v, 'r');
            let cells = paint(&mut ui, &v);
            assert!(cells.contains("Stopping"));
            let offset = cells[..cells.find("Reclaim").unwrap()]
                .chars()
                .count();
            let click = mouse(
                MouseEventKind::Down(MouseButton::Left),
                offset % 120,
                offset / 120,
            );
            fs::write("released", []).unwrap();
            until(|| v.library.finished());
            if replace {
                ai.release(&grant).unwrap();
                let basis = ai.inspect().unwrap();
                ai.claim(&basis).unwrap();
            }
            let before = ai.inspect().unwrap();
            assert!(!ui.handle(click, Some(&mut live), &mut v, &RUNNING).unwrap());
            let after = ai.inspect().unwrap();
            if replace {
                assert_eq!(v.notice, Some("stale_control"));
                assert_eq!(
                    (after.controller, after.epoch),
                    (before.controller, before.epoch)
                );
            } else {
                assert_eq!((after.controller, after.epoch), (0, grant.epoch + 1));
                assert!(matches!(
                    ai.configure(&grant, SETTINGS),
                    Err(SharedError::Rejected(Rejection::StaleControl))
                ));
            }
            assert_eq!(after.revision, grant.revision);
            assert!(v.library.check());
            assert_eq!(v.library.saved.len(), 1);
            host.unwrap().shutdown().unwrap();
            fs::remove_file("held").unwrap();
            fs::remove_file("released").unwrap();
        }
    }
}

#[test]
fn commands_keep_the_query_and_report_the_stop_result_across_resize() {
    if !shared::isolated_case(
        "transitions::commands_keep_the_query_and_report_the_stop_result_across_resize",
        "stall",
    ) {
        return;
    }
    let (host, client) =
        fixture::simulated(SETTINGS, CHANNELS, |id| Box::new(Simulator::new(id))).unwrap();
    let mut live = session::Live::new(client);
    let mut v = View::default();
    let mut ui = Interaction::default();
    live.refresh(&mut v).unwrap();
    for fail in [false, true] {
        press(&mut ui, &mut live, &mut v, 'r');
        until(|| Path::new("held").exists());
        for c in "r:stop".chars() {
            press(&mut ui, &mut live, &mut v, c);
        }
        assert!(paint(&mut ui, &v).contains(": stop"));
        v.shrink();
        if fail {
            let last = live.client.inspect().unwrap().latest;
            until(|| live.client.inspect().unwrap().oldest > last + 1);
        }
        fs::write("released", []).unwrap();
        until(|| v.library.check());
        let result = if fail {
            "Recording failed"
        } else {
            "Recording saved"
        };
        assert!(text(&display::render(&v, (60, 16), None)).contains(result));
        let cells = paint(&mut ui, &v);
        assert!(cells.contains(result) && cells.contains(": stop"));
        assert_eq!(v.library.failure.is_some(), fail);
        assert_eq!(v.library.saved.len(), 1);
        key(&mut v, KeyCode::Enter);
        assert!(!v.library.requested && v.palette.is_some());
        key(&mut v, KeyCode::Esc);
        fs::remove_file("held").unwrap();
        fs::remove_file("released").unwrap();
    }
    host.unwrap().shutdown().unwrap();
}
