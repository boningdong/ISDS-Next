use super::*;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;

pub(crate) mod live;
pub(crate) mod load;
mod protocol;

const WATCH: Duration = Duration::from_secs(5);

fn command() {
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).unwrap();
    assert_eq!(line, "go\n");
}

pub fn event(label: &str) {
    println!("@{label}");
    std::io::stdout().flush().unwrap();
}

pub fn pause(label: &str, deadline: Option<Instant>) {
    if std::env::var("PAUSE").as_deref() == Ok(label) {
        event(label);
        command();
        if let Some(end) = deadline {
            let left = end.saturating_duration_since(Instant::now());
            assert!(left > Duration::from_millis(500));
            event(&format!("remaining_ms={}", left.as_millis()));
        }
    }
}

struct State;
impl Drop for State {
    fn drop(&mut self) {
        event("drop");
    }
}

fn observe(mut client: Client) {
    assert_eq!(client.status().unwrap(), client.identity());
    event(&format!("attached {:016x}", client.identity().instance));
    command();
    event(&format!("end {:?}", client.wait_for_end(WATCH)));
}

#[test]
fn child() {
    let Ok(home) = std::env::var("ISDS_CHILD_HOME") else {
        return;
    };
    let home = PathBuf::from(home);
    assert_eq!(std::env::home_dir().unwrap(), home);
    assert_eq!(
        home.parent().unwrap(),
        std::env::temp_dir().canonicalize().unwrap()
    );
    assert!(
        home.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("i6")
    );
    assert_eq!(home.canonicalize().unwrap(), home);
    // SAFETY: isolated test process, no other test is run here.
    unsafe {
        libc::umask(0);
    }
    let mode = std::env::var("MODE").unwrap();
    let source = if mode == "sim" {
        Source::Simulator
    } else {
        Source::Device
    };
    event("waiting");
    command();
    match mode.as_str() {
        mode if mode.starts_with("live-") => live::run(mode),
        "short" => {
            let result = short_operation(
                source,
                |access| {
                    assert!(access.is_some());
                    event("direct callback");
                    command();
                },
                |_| panic!("unexpected attachment"),
            );
            event(&format!("{result:?}"));
        }
        "direct" => match CaptureOwner::acquire() {
            Ok(_guard) => {
                event("locked");
                command();
            }
            Err(e) => event(&format!("{e:?}")),
        },
        "attach" => match attach(source) {
            Ok(client) => observe(client),
            Err(e) => event(&format!("{e:?}")),
        },
        "load" | "baseline" => load::run(mode == "load"),
        _ => {
            let result = start_or_attach(source, |id, owner| {
                assert_eq!(id.source, source);
                assert_eq!(owner.is_some(), source == Source::Device);
                event("open");
                if mode == "fail" {
                    Err(Error::Io)
                } else {
                    Ok(State)
                }
            });
            match result {
                Ok(Session::Host(mut host)) => {
                    assert_eq!(host.parts().1.is_some(), source == Source::Device);
                    event(&format!("host {:016x}", host.identity().instance));
                    command();
                    if mode == "drop" {
                        drop(host);
                        event("dropped");
                    } else {
                        event(&format!("shutdown {:?}", host.shutdown()));
                    }
                }
                Ok(Session::Attached(client)) => observe(client),
                Err(e) => event(&format!("{e:?}")),
            }
        }
    }
    event("done");
}

struct Home(PathBuf);

impl Home {
    fn new() -> Self {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("i6{:08x}", getrandom::u32().unwrap()));
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        Self(root)
    }

    fn dir(&self) -> PathBuf {
        self.0.join(".isds")
    }
    fn socket(&self, id: &str) -> PathBuf {
        self.dir().join(format!("d{id}"))
    }

    fn spawn(&self, mode: &str, pause: &str) -> Process {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tests::child", "--nocapture", "--test-threads=1"])
            .env("ISDS_CHILD_HOME", &self.0)
            .env("HOME", &self.0)
            .env("MODE", mode)
            .env("PAUSE", pause)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout)
                .lines()
                .map_while(std::result::Result::ok)
            {
                if let Some((_, message)) = line.split_once('@')
                    && tx.send(message.to_owned()).is_err()
                {
                    break;
                }
            }
        });
        let mut process = Process {
            child,
            rx,
            events: vec![],
            start: Instant::now(),
        };
        println!("{} {mode} pause={pause}", process.child.id());
        process.expect("waiting");
        process
    }

    fn run(&self, mode: &str, pause: &str) -> Process {
        let mut p = self.spawn(mode, pause);
        p.go();
        p
    }

    fn host(&self, mode: &str) -> (Process, String) {
        let mut p = self.run(mode, "");
        let id = p.host();
        (p, id)
    }

    fn probe(&self) {
        let mut p = self.run("direct", "");
        p.expect("locked");
        p.go();
        p.done();
    }

    fn vacant(&self) {
        assert_eq!(fs::read_dir(self.dir()).unwrap().count(), 0);
        println!("no discovery record or endpoint");
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

struct Process {
    child: Child,
    rx: Receiver<String>,
    events: Vec<String>,
    start: Instant,
}

impl Process {
    fn go(&mut self) {
        writeln!(self.child.stdin.as_mut().unwrap(), "go").unwrap();
    }

    fn next(&mut self) -> String {
        let line = self.rx.recv_timeout(WATCH).expect("child event watchdog");
        println!(
            "{} +{}ms {line}",
            self.child.id(),
            self.start.elapsed().as_millis()
        );
        self.events.push(line.clone());
        line
    }

    fn expect(&mut self, label: &str) {
        assert_eq!(self.next(), label);
    }

    fn host(&mut self) -> String {
        self.expect("election");
        self.expect("bind");
        self.finish_start()
    }

    fn finish_start(&mut self) -> String {
        self.expect("open");
        self.expect("publish");
        self.next().strip_prefix("host ").unwrap().to_owned()
    }

    fn shutdown(mut self) {
        self.go();
        self.expect("drop");
        self.expect("shutdown Ok(())");
        self.done();
    }

    fn done(&mut self) {
        self.expect("done");
        let end = Instant::now() + WATCH;
        while self.child.try_wait().unwrap().is_none() {
            assert!(Instant::now() < end);
            thread::yield_now();
        }
        assert!(self.child.wait().unwrap().success());
        let counts = ["election", "open", "bind", "publish", "drop"]
            .map(|s| self.events.iter().filter(|e| *e == s).count());
        println!(
            "{} election/open/bind/publish/drop {counts:?}",
            self.child.id()
        );
    }

    fn kill(&mut self) {
        use std::os::unix::process::ExitStatusExt;
        // Child::wait closes stdin before reaping. Keep the control pipe open
        // so EOF cannot wake the paused child and run destructors before SIGKILL.
        let control = self.child.stdin.take().unwrap();
        self.child.kill().unwrap();
        let status = self.child.wait().unwrap();
        drop(control);
        assert_eq!(status.signal(), Some(libc::SIGKILL));
        println!("{} reaped {status}", self.child.id());
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn short_guard_excludes_other_openers_and_never_retries_after_contention() {
    let home = Home::new();
    let mut first = home.run("short", "");
    first.expect("election");
    first.expect("direct callback");
    home.vacant();
    let mut second = home.run("short", "busy");
    second.expect("election");
    second.expect("busy");
    first.go();
    first.expect("Ok(())");
    first.done();
    second.go();
    assert!(second.next().starts_with("remaining_ms="));
    second.expect("Err(Busy)");
    second.done();
    let (host, _) = home.host("start");
    let mut short = home.run("short", "");
    short.expect("election");
    assert!(short.next().starts_with("Err("));
    short.done();
    host.shutdown();
    home.probe();
}

#[test]
fn busy_request_never_promotes_after_pre_ready_death() {
    let home = Home::new();
    let mut winner = home.run("start", "reserved");
    winner.expect("election");
    winner.expect("reserved");
    let mut contender = home.run("start", "busy");
    contender.expect("election");
    contender.expect("busy");
    winner.kill();
    home.probe();
    contender.go();
    assert!(contender.next().starts_with("remaining_ms="));
    contender.expect("Busy");
    contender.done();
    home.vacant();
    let mut observer = home.run("attach", "");
    observer.expect("Unavailable");
    observer.done();
    home.vacant();
    home.probe();
    let (host, id) = home.host("start");
    let mut client = home.run("attach", "");
    client.expect(&format!("attached {id}"));
    host.shutdown();
    client.go();
    client.expect("end Ok(true)");
    client.done();
    home.vacant();
}

#[test]
fn simultaneous_hosts_share_one_instance_and_exclude_standalone() {
    for _ in 0..3 {
        let home = Home::new();
        let mut group: Vec<_> = (0..3).map(|_| home.spawn("start", "")).collect();
        for p in &mut group {
            p.go();
        }
        let mut host = None;
        let mut clients = vec![];
        let mut ids = vec![];
        for mut p in group {
            p.expect("election");
            let result = p.next();
            if result == "bind" {
                ids.push(p.finish_start());
                assert!(host.replace(p).is_none());
            } else {
                ids.push(result.strip_prefix("attached ").unwrap().to_owned());
                clients.push(p);
            }
        }
        assert!(ids.iter().all(|i| *i == ids[0]));
        assert_eq!(clients.len(), 2);
        let (sim, sim_id) = home.host("sim");
        let mut sim_client = home.run("sim", "");
        sim_client.expect("election");
        sim_client.expect(&format!("attached {sim_id}"));
        let mut direct = home.run("direct", "");
        direct.expect("Busy");
        direct.done();
        let _stalled = UnixStream::connect(home.socket(&ids[0])).unwrap();
        host.unwrap().shutdown();
        for mut p in clients {
            p.go();
            p.expect("end Ok(true)");
            p.done();
        }
        home.probe();
        sim.shutdown();
        sim_client.go();
        sim_client.expect("end Ok(true)");
        sim_client.done();
    }
}

#[test]
fn standalone_and_host_race_and_forced_orders() {
    let home = Home::new();
    let mut direct = home.spawn("direct", "");
    let mut contender = home.spawn("start", "");
    direct.go();
    contender.go();
    let first = direct.next();
    if first == "locked" {
        contender.expect("election");
        contender.expect("Busy");
        contender.done();
        direct.go();
        direct.done();
    } else {
        assert_eq!(first, "Busy");
        direct.done();
        contender.host();
        contender.shutdown();
    }
    let mut direct = home.run("direct", "");
    direct.expect("locked");
    let mut other = home.run("start", "");
    other.expect("election");
    other.expect("Busy");
    other.done();
    direct.go();
    direct.done();
    let mut owner = home.run("start", "bound");
    owner.expect("election");
    owner.expect("bind");
    owner.expect("bound");
    let mut other = home.run("start", "busy");
    other.expect("election");
    other.expect("busy");
    other.go();
    owner.go();
    let id = owner.finish_start();
    assert!(other.next().starts_with("remaining_ms="));
    other.expect(&format!("attached {id}"));
    fs::remove_file(home.socket(&id)).unwrap();
    let mut loser = home.run("start", "");
    loser.expect("election");
    loser.expect("Busy");
    loser.done();
    let mut direct = home.run("direct", "");
    direct.expect("Busy");
    direct.done();
    owner.shutdown();
    other.go();
    other.expect("end Ok(true)");
    other.done();
    home.probe();
}

#[test]
fn failure_drop_and_crash_windows_release_ownership() {
    let home = Home::new();
    let mut failed = home.run("fail", "");
    for e in ["election", "bind", "open", "Io"] {
        failed.expect(e);
    }
    failed.done();
    home.vacant();
    home.probe();
    let mut bound = home.run("start", "bound");
    for e in ["election", "bind", "bound"] {
        bound.expect(e);
    }
    bound.kill();
    let residue = fs::read_dir(home.dir())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(!home.dir().join("device").exists());
    let (mut host, id) = home.host("start");
    let mut client = home.run("attach", "");
    client.expect(&format!("attached {id}"));
    host.kill();
    client.go();
    client.expect("end Err(Lost)");
    client.done();
    assert!(home.socket(&id).exists());
    home.probe();
    let (mut next, new_id) = home.host("drop");
    assert_ne!(new_id, id);
    assert!(!home.socket(&id).exists());
    assert!(residue.exists());
    let mut client = home.run("attach", "");
    client.expect(&format!("attached {new_id}"));
    next.go();
    next.expect("drop");
    next.expect("dropped");
    next.done();
    client.go();
    client.expect("end Ok(true)");
    client.done();
    let (mut missing, id) = home.host("start");
    missing.kill();
    fs::remove_file(home.socket(&id)).unwrap();
    home.host("start").0.shutdown();
    home.probe();
}

fn metadata(path: &std::path::Path) -> (u64, u32, u32) {
    let m = path.symlink_metadata().unwrap();
    println!(
        "inode {} uid {} mode {:o}",
        m.ino(),
        m.uid(),
        m.mode() & 0o777
    );
    (m.ino(), m.uid(), m.mode() & 0o777)
}

#[test]
fn private_paths_reject_substitutions_and_preserve_unrelated_objects() {
    let home = Home::new();
    let dir = home.dir();
    let record = dir.join("device");
    let reject = |error: &str, elected: bool| {
        let mut p = home.run("start", "");
        if elected {
            p.expect("election");
        }
        p.expect(error);
        p.done();
    };
    std::os::unix::fs::symlink(&home.0, &dir).unwrap();
    reject("UnsafePath", false);
    assert!(dir.is_symlink());
    fs::remove_file(&dir).unwrap();
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    reject("UnsafePath", false);
    assert_eq!(metadata(&dir).2, 0o755);
    fs::remove_dir(&dir).unwrap();
    let lock = home.0.join(".isds.lock");
    fs::create_dir(&lock).unwrap();
    reject("UnsafePath", true);
    fs::remove_dir(&lock).unwrap();
    fs::write(&record, b"preserve").unwrap();
    fs::set_permissions(&record, fs::Permissions::from_mode(0o600)).unwrap();
    let before = metadata(&record);
    reject("Conflict", true);
    assert_eq!(metadata(&record), before);
    assert_eq!(fs::read(&record).unwrap(), b"preserve");
    fs::remove_file(&record).unwrap();
    let (mut owner, id) = home.host("start");
    let path = home.socket(&id);
    for (path, mode) in [(&dir, 0o700), (&record, 0o600), (&path, 0o600)] {
        let (_, uid, actual) = metadata(path);
        assert_eq!((uid, actual), (local::uid(), mode));
    }
    fs::rename(&path, dir.join("old")).unwrap();
    let foreign = UnixListener::bind(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let before = metadata(&path);
    owner.go();
    owner.expect("drop");
    owner.expect("shutdown Err(Conflict)");
    owner.done();
    reject("Conflict", true);
    // Even a matching record cannot authorize deletion of a responsive socket.
    let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    json["socket"]["ino"] = before.0.into();
    fs::write(&record, json.to_string()).unwrap();
    reject("Conflict", true);
    assert_eq!(metadata(&path), before);
    let _client = UnixStream::connect(&path).unwrap();
    foreign.set_nonblocking(true).unwrap();
    foreign.accept().unwrap();
    assert_eq!(
        local::address(&home.0.join("x".repeat(200))).err(),
        Some(Error::UnsafePath)
    );
}

#[test]
fn changed_record_and_failed_publication_preserve_user_data() {
    for pause in ["", "bound"] {
        let home = Home::new();
        let mut owner = home.run("start", pause);
        if pause.is_empty() {
            owner.host();
        } else {
            for e in ["election", "bind", "bound"] {
                owner.expect(e);
            }
        }
        let record = home.dir().join("device");
        fs::write(&record, b"unrelated").unwrap();
        let before = metadata(&record);
        owner.go();
        if pause.is_empty() {
            owner.expect("drop");
            owner.expect("shutdown Err(Conflict)");
        } else {
            for e in ["open", "publish", "drop", "Conflict"] {
                owner.expect(e);
            }
        }
        owner.done();
        assert_eq!(metadata(&record), before);
        assert_eq!(fs::read(&record).unwrap(), b"unrelated");
        assert_eq!(fs::read_dir(home.dir()).unwrap().count(), 1);
        home.probe();
    }
}

#[test]
fn malformed_discovery_fields_never_authorize_recovery() {
    let home = Home::new();
    fs::DirBuilder::new()
        .mode(0o700)
        .create(home.dir())
        .unwrap();
    let path = home.dir().join("device");
    for fixture in [
        r#"{"format": {"isds-session-v1": null}, "source": {"device": null}, "instance": 12, "socket": [1, 2]}"#,
        r#"{"format":{"isds-session-v1":null},"source":"device","instance":12,"socket":{"dev":1,"ino":2}}"#,
        r#"{"format":"isds-session-v1","source":{"device":null},"instance":12,"socket":{"dev":1,"ino":2}}"#,
        r#"{"format":"isds-session-v1","source":"device","instance":12,"socket":[1,2]}"#,
        r#"{"format":"isds-session-v1","source":"device","instance":12,"socket":{"dev":1,"ino":2,"ino":3}}"#,
    ] {
        println!("discovery {fixture}");
        fs::write(&path, fixture).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let before = metadata(&path);
        let mut starter = home.run("start", "");
        starter.expect("election");
        starter.expect("Conflict");
        starter.done();
        let mut observer = home.run("attach", "");
        observer.expect("Conflict");
        observer.done();
        assert_eq!(metadata(&path), before);
        assert_eq!(fs::read_to_string(&path).unwrap(), fixture);
        assert_eq!(fs::read_dir(home.dir()).unwrap().count(), 1);
        home.probe();
    }
}
