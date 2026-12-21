use super::*;
use isds_session::{Role, attach_shared, fixture as sessions};

pub(super) static RUNNING: AtomicBool = AtomicBool::new(false);

pub(super) fn isolated(name: &str) -> bool {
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
        .env("HOME", &home)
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
    let (host, client) = sessions::simulated(SETTINGS, |id| Box::new(Simulator::new(id))).unwrap();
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
