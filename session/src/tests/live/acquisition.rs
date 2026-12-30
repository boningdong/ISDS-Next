use super::*;
use crate::shared::{start_with, worker::Input};
use isds_acquisition::{
    Boundary, Channel, Continuity, Frame, InputSettings, Metadata, Source as Pull, SourceError,
};
use isds_device::{DeviceSource, UnverifiedInputs};
use std::sync::{Arc, Barrier};

fn device(id: Identity, failure: Option<isds_device::Error>) -> Input {
    let mut failure = failure;
    let mut number = 0;
    let (source, failures) = DeviceSource::new(id.instance, move |settings| {
        if let Some(error) = failure.take() {
            return Err(error);
        }
        number += 1;
        Ok(RawCapture {
            scales: Some(
                [isds_acquisition::VoltageScale {
                    step_v: 0.05,
                    at_zero_v: -1. - f64::from(number % 4),
                }; 2],
            ),
            settings,
            elapsed: Duration::from_nanos(123456789),
            unverified_inputs: UnverifiedInputs {
                requested_gain: "wide",
                requested_coupling: "DC",
            },
            adc_codes: (0..16384).flat_map(|i| [i as u8, 255 - i as u8]).collect(),
        })
    });
    Input {
        minimum: source.settings().samples_per_channel,
        source: Box::new(source),
        failures: Some(failures),
    }
}

const PRESET: Settings = Settings {
    rate_hz: 1_000_000,
    samples_per_channel: 16384,
};

pub(super) fn compete(sim: bool) {
    let (host, mut client) = if sim {
        start_shared(Source::Simulator, FULL, Role::Operator)
    } else {
        start_with(Source::Device, PRESET, Role::Operator, |id, guard| {
            assert!(guard.lock().unwrap().device().is_some());
            event("open");
            device(id, None)
        })
    }
    .unwrap();
    let id = client.identity();
    until(|| client.inspect().unwrap().latest >= 2);
    let mut state = client.inspect().unwrap();
    let mut writer = isds_recording::Writer::begin(Vec::new()).unwrap();
    for n in 1..=2 {
        let result = client.exact(id.capture_id(n)).unwrap();
        let f = &result.frame;
        assert!(f.scales().is_none());
        if !sim {
            let shown = client.display(Some(id.capture_id(n))).unwrap();
            assert_eq!(shown.frame.channels(), f.channels());
            assert_eq!(shown.frame.scales().unwrap()[1].at_zero_v, -1. - n as f64);
            let latest = client.display(None).unwrap();
            assert_eq!(
                latest.frame.scales().unwrap()[0].at_zero_v,
                -1. - (latest.frame.metadata().id.number % 4) as f64
            );
        }
        assert_eq!(f.metadata().id, id.capture_id(n));
        assert_eq!(result.revision, 1);
        if sim {
            assert_eq!(f.metadata().requested, FULL);
            assert_eq!(f.metadata().applied, Some(FULL));
            assert_eq!(f.metadata().first_index, Some((n - 1) * 65536));
            let Samples::Volts(v) = &f.channels()[0].samples else {
                panic!()
            };
            for (i, sample) in v.iter().enumerate() {
                let expected: f64 = if ((n - 1) * 65536 + i as u64) % 400 < 160 {
                    3.3
                } else {
                    0.
                };
                assert_eq!(sample.to_bits(), expected.to_bits());
            }
        } else {
            assert_eq!(state.capabilities.min_samples, 16384);
            assert_eq!(state.capabilities.max_samples, 16384);
            assert_eq!(
                state.capabilities.rates_hz,
                [1_000_000, 4_000_000, 8_000_000, 16_000_000, 48_000_000]
            );
            assert_eq!(
                client.configure(
                    &state,
                    Settings {
                        samples_per_channel: 16383,
                        ..PRESET
                    }
                ),
                Err(SharedError::Rejected(Rejection::UnsupportedSettings))
            );
            assert_eq!(
                *f.metadata(),
                Metadata {
                    id: id.capture_id(n),
                    requested: PRESET,
                    applied: None,
                    first_index: None,
                    host_elapsed: Some(Duration::from_nanos(123456789)),
                    preceding: Boundary::Unknown,
                    within: Continuity::Unknown
                }
            );
            for (index, ch) in f.channels().iter().enumerate() {
                assert_eq!(ch.id, index as u8 + 1);
                assert_eq!(ch.label, format!("CH{}", ch.id));
                assert_eq!(
                    ch.requested,
                    Some(InputSettings {
                        gain: "wide".into(),
                        coupling: "DC".into()
                    })
                );
                assert!(ch.applied.is_none());
                let Samples::AdcCodes(v) = &ch.samples else {
                    panic!()
                };
                assert_eq!(v.len(), 16384);
                for (i, sample) in v.iter().enumerate() {
                    assert_eq!(*sample, if index == 0 { i as u8 } else { 255 - i as u8 });
                }
            }
        }
        writer.append(f).unwrap();
    }
    let (bytes, count) = writer.finish().unwrap();
    assert_eq!(count, 2);
    let mut replay = isds_recording::Reader::open(&bytes[..]).unwrap();
    for n in 1..=2 {
        assert_eq!(
            replay.next_frame().unwrap().unwrap(),
            client.exact(id.capture_id(n)).unwrap().frame
        );
    }
    assert!(replay.next_frame().unwrap().is_none());
    state = client.inspect().unwrap();
    event(&format!(
        "{} {:016x} captures=1,2 replay=2 samples={} pulls={}",
        if host.is_some() { "winner" } else { "reader" },
        id.instance,
        state.samples_per_channel,
        state.latest
    ));
    command();
    if let Some(host) = host {
        let report = host.shutdown().unwrap();
        assert!(report.failure.is_none() && report.cleanup.is_none() && !report.panicked);
        event("joined");
    } else {
        event(&format!("end {:?}", client.wait_for_end(WATCH)));
    }
}

#[test]
fn simultaneous_live_owners_share_full_frames_and_recover_after_crash() {
    for (mode, crash) in [
        ("live-sim", false),
        ("live-device", false),
        ("live-device", true),
    ] {
        let home = Home::new();
        let mut a = home.spawn(mode, "");
        let mut b = home.spawn(mode, "");
        if crash {
            b.go();
            a.go();
        } else {
            a.go();
            b.go();
        }
        a.expect("election");
        b.expect("election");
        let first = a.next();
        let (mut host, mut reader, read) = if first == "bind" {
            let read = b.next();
            (a, b, read)
        } else {
            b.expect("bind");
            (b, a, first)
        };
        if mode == "live-device" {
            host.expect("open");
            let mut direct = home.run("direct", "");
            direct.expect("Busy");
            direct.done();
        }
        host.expect("publish");
        let winner = host.next();
        let id = winner.split_whitespace().nth(1).unwrap();
        assert!(winner.starts_with("winner "));
        assert!(read.starts_with(&format!("reader {id} ")));
        assert_eq!(
            fs::read_dir(home.dir()).unwrap().count(),
            if mode == "live-device" { 2 } else { 3 }
        );
        if crash {
            host.kill();
            reader.go();
            reader.expect("end Err(Lost)");
            reader.done();
            let mut fresh = home.run(mode, "");
            for e in ["election", "bind", "open", "publish"] {
                fresh.expect(e);
            }
            let next = fresh.next();
            assert!(next.starts_with("winner ") && !next.contains(id));
            host = fresh;
        }
        host.go();
        host.expect("joined");
        host.done();
        if !crash {
            reader.go();
            reader.expect("end Ok(true)");
            reader.done();
        }
        if mode == "live-device" {
            home.vacant();
            home.probe();
        }
    }
}

struct Gated {
    id: Identity,
    number: u64,
    settings: Settings,
    ready: mpsc::Sender<u64>,
    resume: Receiver<()>,
}

pub(super) const SMALL: Settings = Settings {
    rate_hz: 4000,
    samples_per_channel: 4,
};

pub(super) fn fixture(id: Identity, number: u64, settings: Settings) -> Frame {
    Frame::new(
        Metadata {
            id: id.capture_id(number),
            requested: settings,
            applied: Some(settings),
            first_index: Some(42),
            host_elapsed: None,
            preceding: Boundary::Discontinuity,
            within: Continuity::Breaks(vec![1, 3]),
        },
        vec![Channel {
            id: 9,
            label: "test".into(),
            requested: None,
            applied: Some(InputSettings {
                gain: "x2".into(),
                coupling: "AC".into(),
            }),
            samples: Samples::Volts(vec![-0., 1.25, -2., f64::MIN_POSITIVE]),
        }],
    )
    .unwrap()
}

impl Pull for Gated {
    fn capabilities(&self) -> isds_acquisition::Capabilities<'_> {
        isds_acquisition::Capabilities {
            channels: &[9],
            rates_hz: &[4000, 8000],
            max_samples_per_channel: 4,
        }
    }
    fn start(&mut self, settings: Settings) -> std::result::Result<(), SourceError> {
        assert_eq!(settings, SMALL);
        Ok(())
    }
    fn configure(&mut self, settings: Settings) -> std::result::Result<(), SourceError> {
        assert_eq!(self.number, 1);
        assert_eq!(settings.rate_hz, 8000);
        self.settings = settings;
        Ok(())
    }
    fn pull(&mut self) -> std::result::Result<Frame, SourceError> {
        self.number += 1;
        self.ready.send(self.number).unwrap();
        if self.number <= 3 {
            self.resume.recv_timeout(WATCH).unwrap();
        }
        Ok(fixture(self.id, self.number, self.settings))
    }
    fn stop(&mut self) -> std::result::Result<(), SourceError> {
        Ok(())
    }
}

fn denied(r: Rejection) -> std::result::Result<Snapshot, SharedError> {
    Err(SharedError::Rejected(r))
}

pub(super) fn control(ai_first: bool) {
    let (ready, rx) = mpsc::channel();
    let (tx, resume) = mpsc::channel();
    let source = Source::Simulator;
    let (host, local) = start_with(
        source,
        SMALL,
        if ai_first { Role::Ai } else { Role::Operator },
        |id, _| Input {
            minimum: 1,
            failures: None,
            source: Box::new(Gated {
                id,
                number: 0,
                settings: SMALL,
                ready,
                resume,
            }),
        },
    )
    .unwrap();
    let host = host.unwrap();
    let id = host.identity();
    let (mut human, mut ai) = if ai_first {
        (attach_shared(source, Role::Operator).unwrap(), local)
    } else {
        (local, attach_shared(source, Role::Ai).unwrap())
    };
    let mut other = attach_shared(source, Role::Ai).unwrap();
    let mut observer = attach_shared(source, Role::Observer).unwrap();
    assert_eq!(rx.recv_timeout(WATCH).unwrap(), 1);
    let old = human.inspect().unwrap();
    assert_eq!(old.capabilities.channels, [9]);
    assert_eq!(old.capabilities.rates_hz, [4000, 8000]);
    assert!(matches!(
        human.latest(),
        Err(SharedError::Rejected(Rejection::Unavailable))
    ));
    let basis = ai.inspect().unwrap();
    let other_basis = other.inspect().unwrap();
    let barrier = Arc::new(Barrier::new(2));
    let gate = barrier.clone();
    let race = thread::spawn(move || {
        gate.wait();
        let result = other.claim(&other_basis);
        (other, result)
    });
    barrier.wait();
    let first = ai.claim(&basis);
    let (mut other, second) = race.join().unwrap();
    let grant = match (first, second) {
        (Ok(g), Err(SharedError::Rejected(Rejection::StaleControl))) => g,
        (Err(SharedError::Rejected(Rejection::StaleControl)), Ok(g)) => {
            std::mem::swap(&mut ai, &mut other);
            g
        }
        _ => panic!(),
    };
    let busy = human.inspect().unwrap();
    assert_eq!(busy.controller, grant.peer);
    let wrong = other.inspect().unwrap();
    assert_eq!(other.configure(&wrong, SMALL), denied(Rejection::Denied));
    assert_eq!(other.reclaim(&wrong), denied(Rejection::Denied));
    assert_eq!(human.configure(&busy, SMALL), denied(Rejection::Denied));
    let view = observer.inspect().unwrap();
    assert_eq!(observer.reclaim(&view), denied(Rejection::Denied));
    assert_eq!(observer.configure(&view, SMALL), denied(Rejection::Denied));
    let free = human.reclaim(&busy).unwrap();
    assert_eq!(free.revision, old.revision);
    assert_eq!(
        human.configure(&old, SMALL),
        denied(Rejection::StaleControl)
    );
    assert_eq!(ai.configure(&grant, SMALL), denied(Rejection::StaleControl));
    let basis = ai.inspect().unwrap();
    let next = ai.claim(&basis).unwrap();
    assert_eq!(ai.configure(&grant, SMALL), denied(Rejection::StaleControl));
    let released = ai.release(&next).unwrap();
    let disconnected = ai.claim(&released).unwrap();
    drop(ai);
    until(|| human.inspect().unwrap().controller == 0);
    let mut replacement = attach_shared(source, Role::Ai).unwrap();
    assert_eq!(
        replacement.configure(&disconnected, SMALL),
        denied(Rejection::Foreign)
    );
    let current = human.inspect().unwrap();
    for (rate_hz, samples_per_channel) in [(4000, 0), (4000, 5), (1, 4)] {
        assert_eq!(
            human.configure(
                &current,
                Settings {
                    rate_hz,
                    samples_per_channel
                }
            ),
            denied(Rejection::UnsupportedSettings)
        );
    }
    let updated = Settings {
        rate_hz: 8000,
        ..SMALL
    };
    let mut rival = attach_shared(source, Role::Operator).unwrap();
    let basis = rival.inspect().unwrap();
    let barrier = Arc::new(Barrier::new(2));
    let gate = barrier.clone();
    let race = thread::spawn(move || {
        gate.wait();
        rival.configure(&basis, updated)
    });
    barrier.wait();
    let one = human.configure(&current, updated);
    let two = race.join().unwrap();
    assert!(
        (one.is_ok() && two == denied(Rejection::StaleRevision))
            || (two.is_ok() && one == denied(Rejection::StaleRevision))
    );
    let pending = human.inspect().unwrap();
    assert!(pending.pending);
    assert_eq!(
        human.configure(&pending, updated),
        denied(Rejection::Pending)
    );
    event(&format!(
        "held pull controller={} epoch={} reclaim={} stale_control denied revision={} pending={}",
        grant.peer, grant.epoch, free.epoch, pending.revision, pending.pending
    ));
    tx.send(()).unwrap();
    assert_eq!(rx.recv_timeout(WATCH).unwrap(), 2);
    let first = observer.latest().unwrap();
    assert_eq!(first.frame, fixture(id, 1, SMALL));
    let Samples::Volts(v) = &first.frame.channels()[0].samples else {
        panic!()
    };
    assert_eq!(v[0].to_bits(), (-0f64).to_bits());
    assert_eq!(first.revision, 1);
    assert_eq!(human.inspect().unwrap().latest_revision, 1);
    let fresh = replacement.inspect().unwrap();
    let control = replacement.claim(&fresh).unwrap();
    assert_eq!(human.latest().unwrap().frame, first.frame);
    assert!(matches!(
        other.exact(id.capture_id(2)),
        Err(SharedError::Rejected(Rejection::Unavailable))
    ));
    replacement.release(&control).unwrap();
    tx.send(()).unwrap();
    assert_eq!(rx.recv_timeout(WATCH).unwrap(), 3);
    let latest = human.latest().unwrap();
    assert_eq!(latest.revision, 2);
    assert_eq!(latest.frame, fixture(id, 2, updated));
    assert_eq!(human.exact(id.capture_id(1)).unwrap().frame, first.frame);
    tx.send(()).unwrap();
    until(|| human.inspect().unwrap().oldest > 1);
    assert!(matches!(
        human.exact(id.capture_id(1)),
        Err(SharedError::Rejected(Rejection::Expired))
    ));
    assert_eq!(first.frame, fixture(id, 1, SMALL));
    assert_eq!(HIGH_COUNT.load(SeqCst), 32);
    let last = human.inspect().unwrap();
    event(&format!(
        "frames=1:4000Hz/rev1,2:8000Hz/rev2 expired=1 oldest={} latest={}",
        last.oldest, last.latest
    ));
    drop(host);
    assert!(human.wait_for_end(WATCH).unwrap());
    let (host, mut fresh) = start_shared(source, FULL, Role::Operator).unwrap();
    assert_ne!(fresh.identity(), id);
    assert_eq!(fresh.configure(&last, FULL), denied(Rejection::Foreign));
    assert!(matches!(
        fresh.exact(id.capture_id(1)),
        Err(SharedError::Rejected(Rejection::Foreign))
    ));
    drop(host);
}

#[test]
fn either_host_role_obeys_the_same_authority_and_frame_order() {
    for mode in ["live-ai", "live-control"] {
        let home = Home::new();
        let mut p = home.run(mode, "");
        for e in ["election", "bind", "publish"] {
            p.expect(e);
        }
        assert!(p.next().starts_with("held pull "));
        assert!(p.next().starts_with("frames="));
        for e in ["election", "bind", "publish"] {
            p.expect(e);
        }
        p.done();
    }
}

pub(super) fn faults() {
    use isds_device::Error as D;
    let source = Source::Device;
    for (failure, expected) in [
        (D::Timeout, Fault::Timeout),
        (D::ShortTransfer, Fault::ShortTransfer),
        (
            D::Cleanup(Box::new(D::Disconnected), Box::new(D::Timeout)),
            Fault::Disconnected,
        ),
    ] {
        let (host, mut client) = start_with(source, PRESET, Role::Operator, |id, _| {
            device(id, Some(failure))
        })
        .unwrap();
        until(|| client.inspect().unwrap().fault == expected);
        let state = client.inspect().unwrap();
        assert_eq!(state.latest, 0);
        assert_eq!(client.configure(&state, PRESET), denied(Rejection::Failed));
        assert!(matches!(
            client.latest(),
            Err(SharedError::Rejected(Rejection::Failed))
        ));
        let report = host.unwrap().shutdown().unwrap();
        assert!(report.failure.is_some() && report.detail.is_some());
        event(&format!("fault {expected:?} {report:?}"));
    }
    let (host, mut c) = start_with(source, PRESET, Role::Operator, |id, _| {
        let (source, failures) =
            DeviceSource::new(id.instance, |_| panic!("injected worker panic"));
        Input {
            minimum: 16384,
            source: Box::new(source),
            failures: Some(failures),
        }
    })
    .unwrap();
    until(|| c.inspect().unwrap().fault == Fault::Worker);
    assert!(host.unwrap().shutdown().unwrap().panicked);
    event("worker panic reported");
    let invalid = start_with(source, FULL, Role::Operator, |id, _| device(id, None));
    assert!(matches!(invalid, Err(Error::UnsupportedSettings)));
    let (host, mut c) =
        start_with(source, PRESET, Role::Operator, |id, _| device(id, None)).unwrap();
    until(|| c.inspect().unwrap().latest > 0);
    assert_eq!(c.exact(c.identity().capture_id(1)).unwrap().revision, 1);
    drop(host);
}

#[test]
fn device_failures_release_the_guard_for_explicit_restart() {
    let home = Home::new();
    let mut p = home.run("live-faults", "");
    for e in ["Timeout", "ShortTransfer", "Disconnected"] {
        for label in ["election", "bind", "publish"] {
            p.expect(label);
        }
        assert!(p.next().starts_with(&format!("fault {e}")));
    }
    for label in [
        "election",
        "bind",
        "publish",
        "worker panic reported",
        "election",
        "bind",
        "election",
        "bind",
        "publish",
    ] {
        p.expect(label);
    }
    p.done();
    home.vacant();
    home.probe();
}

pub(super) fn shutdown_conflict(transport_error: bool) {
    use isds_device::{CaptureFailure, Error as D};
    let (failure, expected) = if transport_error {
        (
            D::Cleanup(Box::new(D::Disconnected), Box::new(D::Timeout)),
            Fault::Disconnected,
        )
    } else {
        (D::Timeout, Fault::Timeout)
    };
    let (host, mut client) = start_with(Source::Device, PRESET, Role::Operator, |id, _| {
        device(id, Some(failure))
    })
    .unwrap();
    until(|| client.inspect().unwrap().fault == expected);
    event("fault observed");
    command();
    let errors = host.unwrap().shutdown().unwrap_err();
    event(&format!("shutdown {errors:?}"));
    assert!(client.wait_for_end(WATCH).unwrap());
    assert_eq!(errors.endpoint, Some(Error::Conflict));
    assert_eq!(errors.transport, transport_error.then_some(Error::Io));
    let report = errors.worker.unwrap();
    assert!(!report.panicked);
    if transport_error {
        assert_eq!(report.failure, Some(SourceError::CaptureFailed));
        assert!(
            matches!(report.detail, Some(CaptureFailure::Device(D::Cleanup(primary, cleanup)))
            if *primary == D::Disconnected && *cleanup == D::Timeout)
        );
    } else {
        assert_eq!(report.failure, Some(SourceError::Timeout));
        assert!(matches!(
            report.detail,
            Some(CaptureFailure::Device(D::Timeout))
        ));
    }
    event("guard released");
    command();
}

#[test]
fn explicit_shutdown_retains_capture_and_cleanup_failures_and_releases_ownership() {
    for mode in ["live-conflict", "live-transport-conflict"] {
        let home = Home::new();
        let mut owner = home.run(mode, "");
        for label in ["election", "bind", "publish", "fault observed"] {
            owner.expect(label);
        }
        let mut contender = home.run("direct", "");
        contender.expect("Busy");
        contender.done();
        let record = home.dir().join("device");
        fs::write(&record, b"foreign discovery data").unwrap();
        let before = metadata(&record);
        owner.go();
        assert!(owner.next().starts_with("shutdown ShutdownError"));
        owner.expect("guard released");
        assert_eq!(metadata(&record), before);
        assert_eq!(fs::read(&record).unwrap(), b"foreign discovery data");
        assert_eq!(fs::read_dir(home.dir()).unwrap().count(), 1);
        // Keep the former owner alive so process exit cannot release a leaked guard.
        home.probe();
        owner.go();
        owner.done();
    }
}
