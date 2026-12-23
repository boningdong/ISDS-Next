use super::*;

fn call(
    connection: &mut Connection,
    request: Request,
    start: Instant,
    ms: u64,
) -> std::result::Result<Snapshot, Rejection> {
    let (reply, _) = connection
        .dispatch(request, || start + Duration::from_millis(ms))
        .unwrap();
    match reply.outcome {
        Outcome::State(snapshot) => {
            println!(
                "{ms}ms {:?} controller={} epoch={} revision={}",
                reply.op, snapshot.controller, snapshot.epoch, snapshot.revision
            );
            Ok(snapshot)
        }
        Outcome::Rejected(Refusal { reason: r }) => {
            println!("{ms}ms {:?} {r:?}", reply.op);
            Err(r)
        }
        _ => panic!(),
    }
}

#[test]
fn lease_expires_at_deadline_only_successful_mutation_refreshes() {
    let settings = Settings {
        rate_hz: 2000,
        samples_per_channel: 8,
    };
    let caps = Capabilities {
        channels: vec![9],
        rates_hz: vec![2000],
        min_samples: 1,
        max_samples: 8,
    };
    let hub = State::new(26, caps, settings);
    let mut ai = Connection::new(hub);
    let start = Instant::now();
    let mut send = |request, ms| call(&mut ai, request, start, ms);
    let inspect = || Request::Inspect(Empty {});
    let claim = |epoch| Request::Claim(Epoch { epoch });
    let change = |epoch, rate_hz| {
        Request::Configure(Change {
            epoch,
            revision: 1,
            rate_hz,
            samples_per_channel: 1,
        })
    };
    let initial = send(Request::Join(Join { role: Role::Ai }), 0).unwrap();
    let grant = send(claim(initial.epoch), 0).unwrap();
    assert_eq!(send(claim(grant.epoch), 24000), Err(Rejection::Denied));
    assert_eq!(
        send(change(grant.epoch, 1), 28000),
        Err(Rejection::UnsupportedSettings)
    );
    assert_eq!(send(inspect(), 29999).unwrap().controller, grant.peer);
    let expired = send(inspect(), 30000).unwrap();
    assert_eq!(expired.controller, 0);
    assert_eq!(
        send(change(grant.epoch, 2000), 30001),
        Err(Rejection::StaleControl)
    );
    let again = send(claim(expired.epoch), 31000).unwrap();
    let accepted = send(change(again.epoch, 2000), 50000).unwrap();
    assert_eq!(accepted.revision, 2);
    assert_eq!(send(inspect(), 79999).unwrap().controller, grant.peer);
    assert_eq!(send(inspect(), 80000).unwrap().controller, 0);
}

#[test]
fn eviction_does_not_mutate_a_pinned_reply() {
    let settings = Settings {
        rate_hz: 2000,
        samples_per_channel: 8,
    };
    let caps = Capabilities {
        channels: vec![9],
        rates_hz: vec![2000],
        min_samples: 1,
        max_samples: 8,
    };
    let hub = State::new(26, caps, settings);
    let mut state = lock(&hub);
    state.publish(1, 1, Arc::from([42]), None);
    let mut pinned = None;
    state.read(1, &mut pinned, false).unwrap();
    for number in 2..=33 {
        state.publish(number, 1, Arc::from([0]), None);
    }
    assert_eq!(state.snapshot.oldest, 2);
    assert!(matches!(
        state.read(1, &mut None, false),
        Err(Rejection::Expired)
    ));
    assert_eq!(pinned.unwrap().as_ref(), &[42]);
}
