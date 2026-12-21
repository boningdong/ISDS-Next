use super::*;
use crate::shared::state::metrics::{HIGH_BYTES, HIGH_COUNT};
use isds_acquisition::{Samples, Settings};
use std::sync::atomic::Ordering::SeqCst;
mod acquisition;
mod schema;

const FULL: Settings = Settings {
    rate_hz: 1_000_000,
    samples_per_channel: 65536,
};

fn until(mut test: impl FnMut() -> bool) {
    let end = Instant::now() + WATCH;
    while !test() {
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(2));
    }
}

pub(super) fn run(mode: &str) {
    match mode {
        "live-load" | "live-baseline" => performance(mode == "live-load"),
        "live-control" | "live-ai" => acquisition::control(mode == "live-ai"),
        "live-schema" => schema::server(),
        "live-device" | "live-sim" => acquisition::compete(mode == "live-sim"),
        "live-faults" => acquisition::faults(),
        "live-conflict" | "live-transport-conflict" => {
            acquisition::shutdown_conflict(mode == "live-transport-conflict")
        }
        "live-settings" => simulator_settings(),
        _ => panic!("unknown mode"),
    }
}

fn simulator_settings() {
    let source = Source::Simulator;
    let (host, mut ai) = start_shared(source, FULL, Role::Ai).unwrap();
    let mut human = attach_shared(source, Role::Operator).unwrap();
    let initial = ai.inspect().unwrap();
    assert_eq!(
        initial.capabilities.rates_hz,
        [1_000_000, 4_000_000, 8_000_000, 16_000_000, 48_000_000]
    );
    assert_eq!(
        (
            initial.capabilities.min_samples,
            initial.capabilities.max_samples
        ),
        (1, 65536)
    );
    let grant = ai.claim(&initial).unwrap();
    let before = human.inspect().unwrap();
    let updated = Settings {
        rate_hz: 4_000_000,
        samples_per_channel: 1,
    };
    let accepted = ai.configure(&grant, updated).unwrap();
    assert_eq!(accepted.revision, 2);
    assert_eq!(
        human.configure(&before, FULL),
        Err(SharedError::Rejected(Rejection::Denied))
    );
    until(|| human.inspect().unwrap().latest_revision == 2);
    let capture = human.latest().unwrap();
    assert_eq!(capture.frame.metadata().applied, Some(updated));
    assert_eq!(capture.frame.channels().len(), 2);
    let shown = human.inspect().unwrap();
    assert_eq!(shown.controller, grant.peer);
    let reclaimed = human.reclaim(&shown).unwrap();
    assert_eq!(
        ai.configure(&accepted, FULL),
        Err(SharedError::Rejected(Rejection::StaleControl))
    );
    let restored = human.configure(&reclaimed, FULL).unwrap();
    until(|| ai.inspect().unwrap().latest_revision == restored.revision);
    assert_eq!(ai.latest().unwrap().frame.metadata().applied, Some(FULL));
    event(&format!(
        "AI {} revision 2: 4000000/1; human revision 3: 1000000/65536",
        grant.peer
    ));
    drop(host);
}

#[test]
fn ai_and_operator_apply_simulator_limits_to_subsequent_pulls() {
    let home = Home::new();
    let mut p = home.run("live-settings", "");
    for label in ["election", "bind", "publish"] {
        p.expect(label);
    }
    assert!(p.next().starts_with("AI "));
    p.done();
}

fn stalled(id: Identity) -> UnixStream {
    let path = std::env::home_dir()
        .unwrap()
        .join(format!(".isds/s{:016x}", id.instance));
    let mut peer = UnixStream::connect(path).unwrap();
    peer.set_read_timeout(Some(WATCH)).unwrap();
    let send = |peer: &mut UnixStream, json: serde_json::Value| {
        peer.write_all(&protocol::frame(json.to_string().as_bytes()))
            .unwrap();
        protocol::read(peer)
    };
    let mut json = serde_json::json!({"version":1,"instance":format!("{:016x}",id.instance),"source":"simulator","kind":"hello"});
    assert_eq!(send(&mut peer, json.clone())["kind"], "ready");
    json["kind"] = "shared".into();
    json["shared"] = serde_json::json!({"api":1,"payload":{"request":{"join":{"role":"ai"}}}});
    let reply = send(&mut peer, json.clone());
    let state = &reply["shared"]["payload"]["reply"]["outcome"]["state"];
    let epoch = state["epoch"].as_u64().unwrap();
    json["shared"]["payload"]["request"] = serde_json::json!({"claim":{"epoch":epoch}});
    let reply = send(&mut peer, json.clone());
    assert_eq!(
        reply["shared"]["payload"]["reply"]["outcome"]["state"]["controller"],
        state["peer"]
    );
    json["shared"]["payload"]["request"] = serde_json::json!({"latest":{}});
    let reply = send(&mut peer, json);
    assert!(
        reply["shared"]["payload"]["reply"]["outcome"]["capture"]["bytes"]
            .as_u64()
            .unwrap()
            > 1_048_576
    );
    peer
}

fn performance(load: bool) {
    let (owner, mut first) = start_shared(Source::Simulator, FULL, Role::Operator).unwrap();
    let host = owner.unwrap();
    let mut second = attach_shared(Source::Simulator, Role::Observer).unwrap();
    until(|| first.inspect().unwrap().latest > 0);
    let initial = first.inspect().unwrap().latest;
    let mut slow = load.then(|| stalled(host.identity()));
    if load {
        let before = first.inspect().unwrap();
        assert_ne!(before.controller, 0);
        let reclaim = Instant::now();
        assert_eq!(first.reclaim(&before).unwrap().controller, 0);
        assert!(reclaim.elapsed() < TIMEOUT);
    }
    let cpu = load::usage().0;
    let start = Instant::now();
    let mut worst = Duration::ZERO;
    let mut previous = initial;
    let mut pairs = 0;
    let mut exchanges = 0;
    let mut rss = vec![];
    for second_index in 1..=10 {
        while start.elapsed() < Duration::from_secs(second_index) {
            let now = Instant::now();
            let a = first.latest().unwrap();
            let id = a.frame.metadata().id;
            let b = second.exact(id).unwrap();
            exchanges += 1;
            worst = worst.max(now.elapsed());
            assert_eq!(a.frame, b.frame);
            assert_eq!(
                a.frame.metadata().first_index,
                Some((id.number - 1) * 65536)
            );
            assert_eq!(
                a.frame.metadata().within,
                isds_acquisition::Continuity::Continuous
            );
            assert_eq!(a.frame.channels().len(), 2);
            assert!(matches!(&a.frame.channels()[0].samples,Samples::Volts(v) if v.len()==65536));
            if id.number != previous {
                pairs += 1;
                previous = id.number;
            }
            thread::sleep(Duration::from_millis(10));
        }
        if second_index == 1 {
            assert!(previous > initial);
            if load {
                slow = Some(stalled(host.identity()));
            }
        }
        if load && second_index == 4 {
            assert_eq!(first.inspect().unwrap().controller, 0);
        }
        rss.push(load::usage().1);
        event(&format!("second={second_index} latest={previous}"));
    }
    assert!(worst < TIMEOUT);
    assert_eq!(HIGH_COUNT.load(SeqCst), 31);
    assert!(HIGH_BYTES.load(SeqCst) > 31 << 20);
    let end = first.inspect().unwrap();
    assert!(end.oldest > initial);
    assert!(matches!(
        first.exact(host.identity().capture_id(initial)),
        Err(SharedError::Rejected(Rejection::Expired))
    ));
    let elapsed = start.elapsed();
    let used = load::usage().0 - cpu;
    if load {
        slow = Some(stalled(host.identity()));
    }
    let shutdown = Instant::now();
    let report = host.shutdown().unwrap();
    assert!(report.failure.is_none() && !report.panicked);
    assert!(second.wait_for_end(TIMEOUT).unwrap());
    assert!(shutdown.elapsed() < Duration::from_millis(3000));
    drop(slow);
    event(&format!(
        "metrics load={load} seconds={:.3} pulls={} read_pairs={exchanges} delivered_unique_pairs={pairs} unread={} max_pair_ms={:.3} cpu_s={used:.4} peak_rss_bytes_by_second={rss:?} high_frames={} high_bytes={} shutdown_ms={:.3}",
        elapsed.as_secs_f64(),
        end.latest - initial,
        end.latest - initial - pairs,
        worst.as_secs_f64() * 1e3,
        HIGH_COUNT.load(SeqCst),
        HIGH_BYTES.load(SeqCst),
        shutdown.elapsed().as_secs_f64() * 1e3
    ));
}

#[test]
#[ignore = "matched release workload; run with --release --ignored"]
fn matched_full_frame_load() {
    for _ in 0..2 {
        for mode in ["live-baseline", "live-load"] {
            let home = Home::new();
            let mut p = home.run(mode, "");
            for label in ["election", "bind", "publish"] {
                p.expect(label);
            }
            for n in 1..=10 {
                assert!(p.next().starts_with(&format!("second={n} ")));
            }
            assert!(p.next().starts_with("metrics "));
            p.done();
        }
    }
}
