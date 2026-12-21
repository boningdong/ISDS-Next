use super::*;
use isds_acquisition::Frame;
use isds_recording::Reader;
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::Barrier,
};

struct Recorder(Child);

impl Recorder {
    fn start(line: &str) -> Self {
        let child = cli(line)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        println!("pid={} {line}", child.id());
        Self(child)
    }

    fn signal(&self, signal: &str) {
        assert!(
            Command::new("/bin/kill")
                .args([signal, &self.0.id().to_string()])
                .status()
                .unwrap()
                .success()
        );
    }

    fn finish(mut self, status: i32) -> Value {
        until(|| self.0.try_wait().unwrap().is_some());
        let mut text = String::new();
        self.0
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        let mut errors = String::new();
        self.0
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut errors)
            .unwrap();
        println!("pid={} {text} stderr={errors}", self.0.id());
        assert_eq!(self.0.wait().unwrap().code(), Some(status));
        assert!(errors.is_empty());
        let v: Value = serde_json::from_str(&text).unwrap();
        v[if status == 0 { "result" } else { "error" }].clone()
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let prior = self.0.try_wait();
        if !matches!(prior, Ok(Some(_))) {
            let _ = self.0.kill();
        }
        let exit = self.0.wait();
        if let Some(mut out) = self.0.stdout.take() {
            let mut text = String::new();
            let _ = out.read_to_string(&mut text);
            let mut errors = String::new();
            if let Some(mut err) = self.0.stderr.take() {
                let _ = err.read_to_string(&mut errors);
            }
            eprintln!(
                "pid={} before cleanup={prior:?} exit={exit:?} stdout={text} stderr={errors}",
                self.0.id()
            );
        }
    }
}

fn progress(count: usize) {
    until(|| {
        fs::read_dir(".")
            .unwrap()
            .flatten()
            .filter(|e| {
                e.path().extension().is_some_and(|ext| ext == "partial")
                    && e.metadata().is_ok_and(|m| m.len() > 100)
            })
            .count()
            == count
    });
}

fn verified(path: &str) -> Vec<Frame> {
    let mut reader = Reader::open(fs::File::open(path).unwrap()).unwrap();
    let mut frames = vec![];
    while let Some(frame) = reader.next_frame().unwrap() {
        frames.push(frame);
    }
    let first = frames[0].metadata().id;
    for (i, f) in frames.iter().enumerate() {
        assert_eq!(f.metadata().id.session, first.session);
        assert_eq!(f.metadata().id.number, first.number + i as u64);
    }
    println!(
        "{path} verified EOF session={} first={} last={} count={}",
        first.session,
        first.number,
        frames.last().unwrap().metadata().id.number,
        frames.len()
    );
    frames
}

// Keep a single cursor on the owner's file. A temporary EOF during an append
// must not force repeated decoding of the full prefix while the writer catches up.
struct Staging {
    file: fs::File,
    deadline: Instant,
}

impl Read for Staging {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        loop {
            let n = self.file.read(bytes)?;
            if n != 0 || bytes.is_empty() || Instant::now() >= self.deadline {
                return Ok(n);
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
}

fn staged_files(count: usize) -> Vec<PathBuf> {
    progress(count);
    let staging: Vec<_> = fs::read_dir(".")
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "partial"))
        .collect();
    assert_eq!(staging.len(), count);
    staging
}

fn staged(path: &Path) -> Reader<Staging> {
    Reader::open(Staging {
        file: fs::File::open(path).unwrap(),
        deadline: Instant::now() + Duration::from_secs(5),
    })
    .unwrap()
}

// A file length alone can describe a partially written frame. Require a
// complete first capture from the new writer before changing its settings.
fn attached_first(owner: &Path) -> Frame {
    let path = staged_files(2).into_iter().find(|p| p != owner).unwrap();
    staged(&path).next_frame().unwrap().unwrap()
}

// SIGINT stops at this writer's last append, independently of other clients.
fn wait_for_owner_append(mut reader: Reader<Staging>, expected: &Frame) {
    let target = expected.metadata().id;
    for number in 1..=target.number {
        let frame = reader.next_frame().unwrap().unwrap();
        assert_eq!(frame.metadata().id.session, target.session);
        assert_eq!(frame.metadata().id.number, number);
        if number == target.number {
            assert_eq!(&frame, expected);
            println!("owner staged {target:?} {:?}", frame.metadata().requested);
        }
    }
}

#[test]
fn shared_interval() {
    if isolated("recording::shared_interval") {
        return;
    }
    // Keep the debug writers within the 32-frame retention window from
    // capture one. Pin only the sample count so rates can still change.
    let owner = Recorder::start("record --output main --samples 400");
    let path = staged_files(1).pop().unwrap();
    let staging = staged(&path);
    let mut ai = attach_shared(Source::Simulator, Role::Ai).unwrap();
    let _frozen = attach_shared(Source::Simulator, Role::Observer).unwrap();
    let state = ai.inspect().unwrap();
    let grant = ai.claim(&state).unwrap();
    assert_eq!(
        invoke("record --frames 1 --samples 2 --output conflict", 1)["code"],
        "settings_conflict"
    );
    assert!(!Path::new("conflict").exists());
    invoke("record --frames 1 --samples 400 --output constrained", 0);
    let attached = Recorder::start("record --output second --frames 12");
    let first = attached_first(&path);
    let original = ai.exact(first.metadata().id).unwrap();
    assert_eq!(first, original.frame);
    let new = Settings {
        rate_hz: 4_000_000,
        samples_per_channel: 400,
    };
    ai.configure(&grant, new).unwrap();
    let summary = attached.finish(0);
    assert_eq!(summary["mixed_settings"], true);
    assert_eq!(summary["stop_reason"], "limit");
    assert_eq!(summary["requested"]["rate_hz"], 1000000);
    assert_eq!(ai.inspect().unwrap().settings(), new);
    let pinned = Recorder::start("record --output pinned --rate 4000000");
    assert_eq!(attached_first(&path).metadata().requested, new);
    let basis = ai.inspect().unwrap();
    ai.configure(
        &basis,
        Settings {
            rate_hz: 8_000_000,
            ..new
        },
    )
    .unwrap();
    assert_eq!(pinned.finish(1)["code"], "settings_conflict");
    assert!(!Path::new("pinned").exists());
    let second = verified("second");
    let changed = second.last().unwrap();
    assert_eq!(changed.metadata().requested, new);
    wait_for_owner_append(staging, changed);
    owner.signal("-INT");
    assert_eq!(owner.finish(0)["mixed_settings"], true);
    let main = verified("main");
    assert_ne!(main[0].metadata().requested, new);
    for frame in &second {
        assert_eq!(frame, &main[frame.metadata().id.number as usize - 1]);
    }
    assert_eq!(second.len(), 12);
    assert!(second[0].metadata().id.number > 1);
    assert_eq!(second[0], original.frame);
    assert_eq!(
        invoke("replay --input second --frame 12", 0)["requested"]["rate_hz"],
        4000000
    );
}

#[test]
fn owner_and_attacher_save_matching_frames() {
    if isolated("recording::owner_and_attacher_save_matching_frames") {
        return;
    }
    let owner = Recorder::start("record --output main --samples 400");
    let path = staged_files(1).pop().unwrap();
    let staging = staged(&path);
    let mut observer = attach_shared(Source::Simulator, Role::Observer).unwrap();
    let second = Recorder::start("record --output second --frames 15");
    let first = attached_first(&path);
    let original = observer.exact(first.metadata().id).unwrap();
    assert_eq!(first, original.frame);
    invoke("configure --rate 4000000", 0);
    assert_eq!(second.finish(0)["mixed_settings"], true);
    let attached = verified("second");
    wait_for_owner_append(staging, attached.last().unwrap());
    owner.signal("-INT");
    let summary = owner.finish(0);
    assert_eq!(summary["mixed_settings"], true);
    assert_eq!(summary["stop_reason"], "user");
    let main = verified("main");
    assert_eq!(main[0].metadata().id.number, 1);
    assert_eq!(attached.len(), 15);
    assert_eq!(attached[0], original.frame);
    for frame in &attached {
        assert_eq!(frame, &main[frame.metadata().id.number as usize - 1]);
    }
    assert!(
        attached
            .iter()
            .any(|f| f.metadata().preceding == isds_acquisition::Boundary::Discontinuity)
    );
    for path in ["main", "second"] {
        let r = invoke(&format!("replay --input {path}"), 0);
        assert_eq!(
            r["capture_id"]["session"],
            original.frame.metadata().id.session.to_string()
        );
    }
}

#[test]
fn concurrent_starts() {
    if isolated("recording::concurrent_starts") {
        return;
    }
    let barrier = Barrier::new(3);
    let (one, two) = thread::scope(|scope| {
        let first = scope.spawn(|| {
            barrier.wait();
            Recorder::start("record --output one --frames 30 --samples 400")
        });
        let second = scope.spawn(|| {
            barrier.wait();
            Recorder::start("record --output two --frames 30 --samples 400")
        });
        barrier.wait();
        (first.join().unwrap(), second.join().unwrap())
    });
    let paths = staged_files(2);
    let live = invoke("capture", 0);
    let mut client = attach_shared(Source::Simulator, Role::Observer).unwrap();
    let id = client.identity();
    assert_eq!(live["capture_id"]["session"], id.instance.to_string());
    let mut starts = vec![];
    // Inspect only provisional first frames while both writers are still running.
    for path in paths {
        let frame = staged(&path).next_frame().unwrap().unwrap();
        assert_eq!(frame.metadata().id.session, id.instance);
        assert_eq!(frame, client.exact(frame.metadata().id).unwrap().frame);
        starts.push(frame.metadata().id.number);
    }
    starts.sort();
    assert_eq!(starts[0], 1);
    println!(
        "shared session={} first stored numbers={starts:?}",
        id.instance
    );
    assert!(client.wait_for_end(Duration::from_secs(5)).unwrap());
    for mut recorder in [one, two] {
        until(|| recorder.0.try_wait().unwrap().is_some());
        let code = recorder.0.wait().unwrap().code().unwrap();
        if code == 0 {
            let summary = recorder.finish(0);
            let frames = verified(summary["path"].as_str().unwrap());
            assert_eq!(frames.len(), 30);
            assert_eq!(frames[0].metadata().id.session, id.instance);
        } else {
            let failure = recorder.finish(1);
            assert!(matches!(
                failure["code"].as_str(),
                Some("session_ending" | "session_lost")
            ));
        }
    }
    assert!(Path::new("one").exists() || Path::new("two").exists());
}

#[test]
fn paused_writer_fails_after_eviction() {
    if isolated("recording::paused_writer_fails_after_eviction") {
        return;
    }
    let settings = Settings {
        rate_hz: 1_000_000,
        samples_per_channel: 1600,
    };
    let (host, mut client) = start_shared(Source::Simulator, settings, Role::Observer).unwrap();
    let writer = Recorder::start("record --output slow");
    progress(1);
    writer.signal("-STOP");
    let at = client.inspect().unwrap().latest;
    until(|| client.inspect().unwrap().oldest > at + 4);
    println!(
        "stalled at {at}, now oldest={}",
        client.inspect().unwrap().oldest
    );
    writer.signal("-CONT");
    assert_eq!(writer.finish(1)["code"], "capture_expired");
    assert_eq!(fs::read_dir(".").unwrap().count(), 0);
    assert!(client.latest().is_ok());
    host.unwrap().shutdown().unwrap();
}

#[test]
fn owner_exit_and_crash() {
    if isolated("recording::owner_exit_and_crash") {
        return;
    }
    for crash in [false, true] {
        let mut owner = Recorder::start("record --output main");
        progress(1);
        let mut observer = attach_shared(Source::Simulator, Role::Observer).unwrap();
        let id = observer.identity();
        let attached = Recorder::start("record --output attached");
        progress(2);
        if crash {
            owner.0.kill().unwrap();
            assert!(!owner.0.wait().unwrap().success());
            assert_eq!(
                observer.wait_for_end(Duration::from_secs(3)),
                Err(isds_session::Error::Lost)
            );
            assert!(!Path::new("main").exists());
        } else {
            owner.signal("-INT");
            owner.finish(0);
            assert!(observer.wait_for_end(Duration::from_secs(3)).unwrap());
            fs::remove_file("main").unwrap();
        }
        let error = attached.finish(1);
        assert!(matches!(
            error["code"].as_str(),
            Some("session_ending" | "session_lost" | "session_unavailable")
        ));
        assert!(!Path::new("attached").exists());
        assert_eq!(fs::read_dir(".").unwrap().count(), usize::from(crash));
        let name = if crash { "after-crash" } else { "after-exit" };
        invoke(&format!("record --output {name} --frames 1"), 0);
        assert_ne!(verified(name)[0].metadata().id.session, id.instance);
        fs::remove_file(name).unwrap();
    }
}
