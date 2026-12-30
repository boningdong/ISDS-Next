//! Restricted executable only. One invocation, one stream, at most two source calls.
mod control;
#[cfg(isds_offline_fixture)]
pub(crate) mod fixture;
mod input;
mod publication;
use crate::Failure;
use control::{Control, now};
use input::Original;
use isds_acquisition::Frame;
use isds_device::{Error, RawCapture, observations};
use isds_session::{
    Identity,
    qualification::{self, Admission},
};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{Seek, Write},
    os::fd::FromRawFd,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU32, Ordering::SeqCst},
    },
    time::Duration,
};

// All transitions are conditional on the complete word (including terminal bits).
const START: u32 = 0;
const READY: u32 = 1;
const CHARGED: u32 = 2;
const DISPATCHED: u32 = 3;
const VERIFIED: u32 = 4;
const CONSUMING: u32 = 5;
const FINISHED: u32 = 6;
const LINKING: u32 = 7;
const CLOSED: u32 = 8;
const FAILED: u32 = 16;
static STATE: AtomicU32 = AtomicU32::new(START);
static RUN: OnceLock<Run> = OnceLock::new();
const _: () = {
    assert!(qualification::FIXTURE == cfg!(isds_offline_fixture));
    assert!(observations::FIXTURE == cfg!(isds_offline_fixture));
    assert!(isds_recording::FIXTURE == cfg!(isds_offline_fixture));
};
#[derive(serde::Serialize)]
struct Cause {
    phase: &'static str,
    code: &'static str,
    age_ns: Option<u64>,
    deadline_ns: Option<u64>,
}
static FIRST: OnceLock<Cause> = OnceLock::new();
const SIGNAL: u32 = 32;

pub fn interrupt() {
    // Signal context: only lock-free atomic operations. A prior cause still wins.
    STATE.fetch_or(FAILED | SIGNAL, SeqCst);
}
fn reject(cause: Cause) -> bool {
    if STATE.fetch_or(FAILED, SeqCst) & FAILED == 0 {
        // Only the winner writes. Read after worker and server joins.
        let _ = FIRST.set(cause);
    }
    false
}
fn failure(phase: &'static str, code: &'static str) -> bool {
    reject(Cause {
        phase,
        code,
        age_ns: None,
        deadline_ns: None,
    })
}
fn deny() -> bool {
    failure("state", "invalid transition")
}
fn transition(from: u32, to: u32) -> bool {
    STATE.compare_exchange(from, to, SeqCst, SeqCst).is_ok() || deny()
}
pub fn require(pass: bool) -> Result<(), Failure> {
    if pass {
        Ok(())
    } else {
        deny();
        Err(Failure::new("source_failed", "qualification failed"))
    }
}
pub fn run() -> &'static Run {
    RUN.get().expect("bootstrap precedes dispatch")
}

#[derive(Default, serde::Serialize)]
struct Ledger {
    charged: u8,
    suppressed: u8,
    dispatched: u8,
    success: u8,
    failure: u8,
    verified: u8,
    appended: u8,
}
struct State {
    control: Control,
    ledger: Ledger,
    original: Option<Original>,
    staging: Option<(u64, u64)>,
}
pub struct Run {
    state: Mutex<State>,
    diagnostics: Mutex<File>,
    record: bool,
}

pub fn start(args: &[String]) -> Option<()> {
    let command = args.first()?;
    let allowed = match command.as_str() {
        "identify" => "identify --json",
        "capture" => "capture --rate 1000000 --samples 16384 --json",
        "measure" => "measure --rate 1000000 --samples 16384 --channel 1 --json",
        "record" => "record --rate 1000000 --samples 16384 --frames 2 --output fresh.isds --json",
        _ => return None,
    };
    if !args.iter().map(String::as_str).eq(allowed.split(' ')) {
        return None;
    }
    crate::interrupt::install().ok()?;
    let socket = control::inherited("ISDS_CONTROL_FD")?;
    let fd = control::inherited("ISDS_DIAGNOSTIC_FD")?;
    if fd == socket {
        return None;
    }
    // SAFETY: distinct supervisor-owned file transferred once at exec.
    let file = unsafe { File::from_raw_fd(fd) };
    let metadata = file.metadata().ok()?;
    publication::identity(metadata.clone()).ok()?;
    if metadata.len() != 0 {
        return None;
    }
    let mut control = Control::open(command.clone(), socket)?;
    let marker = if cfg!(isds_offline_fixture) {
        "isds-scripted-v1"
    } else {
        "isds-guarded-v1"
    };
    if !control.ask("start", json!(marker), false) {
        return None;
    }
    RUN.set(Run {
        state: Mutex::new(State {
            control,
            ledger: Ledger::default(),
            original: None,
            staging: None,
        }),
        diagnostics: Mutex::new(file),
        record: command == "record",
    })
    .ok()?;
    qualification::install(run()).then_some(())
}

impl Run {
    fn log(&self, data: Value) {
        let result = self
            .diagnostics
            .lock()
            .map_err(|_| std::io::Error::other("diagnostic lock"))
            .and_then(|mut file| {
                let metadata = file.metadata()?;
                if metadata.len() != file.stream_position()? {
                    return Err(std::io::Error::other("diagnostic length changed"));
                }
                publication::identity(metadata)?;
                let row = format!("{}\n", json!([now(), data]));
                file.write_all(row.as_bytes())?;
                file.sync_data()
            });
        if result.is_err() {
            failure("diagnostics", "write failed");
        }
    }
    fn with(&self, f: impl FnOnce(&mut State) -> bool) -> bool {
        self.state.lock().is_ok_and(|mut s| f(&mut s)) || deny()
    }
    pub fn ready(&self, id: Identity) -> Result<(), Failure> {
        require(self.with(|s| {
            s.control.session = Some(id.instance);
            s.control.ask("ready", json!("observer"), false) && transition(START, READY)
        }))
    }
    fn issue(&self, number: u64, ready: &mut dyn FnMut(&mut dyn FnMut() -> bool) -> bool) -> bool {
        self.with(|s| {
            if number != u64::from(s.ledger.appended) + 1
                || number > if self.record { 2 } else { 1 }
                || s.ledger.charged != s.ledger.appended
            {
                return failure("source", "attempt budget or order");
            }
            s.control.number = number;
            observations::begin();
            if !s.control.ask("source", json!(s.ledger), true) {
                return false;
            }
            #[cfg(isds_offline_fixture)]
            fixture::pause("reply");
            let next = if self.record { CHARGED } else { DISPATCHED };
            if !ready(&mut || s.control.commit("charge", READY, next, true)) {
                return failure("charge", "worker not ready");
            }
            s.ledger.charged += 1;
            if !self.record {
                s.ledger.dispatched += 1;
            }
            true
        })
    }
    pub fn direct<T>(
        &self,
        call: impl FnOnce() -> Result<T, Error>,
        raw: impl FnOnce(&T) -> Option<&RawCapture>,
    ) -> Result<T, Error> {
        if !self.issue(1, &mut |commit| commit()) {
            return Err(Error::Interrupted);
        }
        let result = call();
        if !self.transaction(result.as_ref().ok().and_then(raw), result.as_ref().err())
            && result.is_ok()
        {
            return Err(Error::Interrupted);
        }
        result
    }
    fn transaction(&self, raw: Option<&RawCapture>, error: Option<&Error>) -> bool {
        let Some(segment) = observations::take() else {
            return failure("transaction", "missing observations");
        };
        self.with(|s| {
            if error.is_some() {
                s.ledger.failure += 1;
            } else {
                s.ledger.success += 1;
            }
            let trace = json!({
                "rows":segment.rows, "truncated":segment.truncated,
                "error":error.map(ToString::to_string), "ledger":s.ledger
            });
            self.log(trace.clone());
            s.original = raw.and_then(Original::from_raw);
            let data = json!({"trace":trace,"raw":s.original.as_ref().map(Original::evidence)});
            let accepted = s.control.ask("transaction", data, false);
            if segment.truncated || error.is_some() {
                return failure("transaction", "incomplete transaction");
            }
            if !accepted {
                return false;
            }
            if raw.is_none() {
                s.ledger.verified += 1;
                return s.control.progress() && transition(DISPATCHED, VERIFIED);
            }
            s.original.is_some() || failure("transaction", "invalid original")
        })
    }
    pub fn original(&self, frame: &Frame) -> bool {
        self.with(|s| {
            let session = *s.control.session.get_or_insert(frame.metadata().id.session);
            if !s
                .original
                .as_ref()
                .is_some_and(|raw| raw.matches(frame, session, s.control.number))
            {
                return failure("original", "frame mismatch");
            }
            if !s.control.ask("original", Value::Null, false) || !s.control.progress() {
                return false;
            }
            s.ledger.verified += 1;
            transition(DISPATCHED, VERIFIED)
        })
    }
    pub fn consume(&self, frame: &Frame, phase: &'static str) -> Result<(), Failure> {
        require(self.with(|s| {
            let Some(session) = s.control.session else {
                return false;
            };
            if !s
                .original
                .as_ref()
                .is_some_and(|raw| raw.matches(frame, session, s.control.number))
            {
                return failure(phase, "original mismatch");
            }
            s.control.ask(phase, Value::Null, true)
                && s.control.commit(phase, VERIFIED, CONSUMING, false)
        }))
    }
    pub fn appended(&self) -> Result<(), Failure> {
        require(self.with(|s| {
            s.ledger.appended += 1;
            let last = s.ledger.appended == 2;
            if last && !transition(CONSUMING, FINISHED | CLOSED) {
                return false;
            }
            self.log(json!({"append":s.ledger.appended}));
            #[cfg(isds_offline_fixture)]
            if last {
                fixture::pause("after append");
            }
            if !s.control.ask("appended", json!(s.ledger), false) {
                return false;
            }
            if last {
                s.control.progress()
            } else {
                transition(CONSUMING, READY)
            }
        }))
    }
    pub fn ending(&self, ok: bool) -> bool {
        if !ok {
            failure("command", "operation failed");
        }
        self.with(|s| {
            // All callers have returned or unwound and the worker is joined.
            s.ledger.suppressed = s.ledger.charged - s.ledger.dispatched;
            let unknown = s.ledger.dispatched - s.ledger.success - s.ledger.failure;
            self.log(json!({"end":s.ledger,"state":STATE.load(SeqCst),"unresolved":unknown}));
            let n = if self.record { 2 } else { 1 };
            let state = STATE.load(SeqCst);
            s.ledger.charged == n
                && s.ledger.success == n
                && s.ledger.verified == n
                && (if self.record {
                    state == LINKING | CLOSED && s.ledger.appended == 2
                } else {
                    matches!(state, VERIFIED | CONSUMING)
                })
                && s.control.ask("end", json!(s.ledger), false)
                && (self.record || s.control.progress())
        })
    }
    pub fn before_finish(&self) -> Result<(), Failure> {
        require(self.with(|s| {
            s.ledger.charged == 2
                && s.ledger.success == 2
                && s.ledger.verified == 2
                && s.ledger.appended == 2
                && STATE.load(SeqCst) == (FINISHED | CLOSED)
                && s.control.check_at("finish")
        }))
    }
    pub fn reported(&self) -> bool {
        self.event("reported");
        self.with(|s| s.control.ask("report", Value::Null, false))
    }
    pub fn output_failed(&self) {
        failure("report", "output failed");
        self.log_denial();
    }
    pub fn log_denial(&self) {
        let state = STATE.load(SeqCst);
        let signal = Cause {
            phase: [
                "start",
                "ready",
                "charged",
                "dispatched",
                "verified",
                "consuming",
                "finished",
                "linking",
            ][(state & 7) as usize],
            code: "SIGINT",
            age_ns: None,
            deadline_ns: None,
        };
        self.log(json!({"first_cause": FIRST.get().or_else(|| (state & SIGNAL != 0).then_some(&signal))}));
    }
}

impl Admission for Run {
    fn reserved(&self, lock: (u64, u64)) -> bool {
        self.event("reserved");
        self.with(|s| {
            s.control.ask("reserved", json!(lock), false)
                && (self.record || transition(START, READY))
        })
    }
    fn event(&self, name: &'static str) {
        self.log(json!(name));
        #[cfg(isds_offline_fixture)]
        fixture::pause(name);
    }
    fn fail(&self, reason: &'static str) {
        failure("session", reason);
        self.event(reason)
    }
    fn closing(&self) {
        STATE.fetch_or(CLOSED, SeqCst);
        self.event("stop");
    }
    fn charge(
        &self,
        id: Identity,
        number: u64,
        ready: &mut dyn FnMut(&mut dyn FnMut() -> bool) -> bool,
    ) -> bool {
        loop {
            let state = STATE.load(SeqCst);
            if state & (CLOSED | FAILED) != 0 {
                return false;
            }
            if state == READY {
                break;
            }
            if !self.with(|s| s.control.check_at("worker wait")) {
                return false;
            }
            std::thread::park_timeout(Duration::from_millis(2));
        }
        self.with(|s| s.control.session == Some(id.instance)) && self.issue(number, ready)
    }
    fn dispatch(&self) -> bool {
        self.with(|s| {
            if !s.control.commit("dispatch", CHARGED, DISPATCHED, true) {
                s.ledger.suppressed += 1;
                return false;
            }
            s.ledger.dispatched += 1;
            true
        })
    }
    fn returned(&self, raw: &Result<RawCapture, Error>) -> bool {
        self.transaction(raw.as_ref().ok(), raw.as_ref().err())
    }
    fn verified(&self, frame: &Frame) -> bool {
        self.original(frame)
    }
}
