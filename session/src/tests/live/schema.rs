use super::*;
use serde_json::{Value, json};
use std::io::Read;
use std::net::Shutdown;

fn packet(id: &str, payload: Value) -> Value {
    json!({"version":1,"kind":"shared","instance":id,"source":"simulator","shared":{"api":1,"payload":payload}})
}

fn exchange(stream: &mut UnixStream, body: &str) -> Value {
    stream.write_all(&protocol::frame(body.as_bytes())).unwrap();
    protocol::read(stream)
}

fn closed(stream: &mut UnixStream) {
    match stream.read(&mut [0]) {
        Ok(0) => (),
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => (),
        other => panic!("expected closed peer, got {other:?}"),
    }
}

pub(super) fn server() {
    let (host, mut owner) = start_shared(Source::Simulator, FULL, Role::Operator).unwrap();
    let id = format!("{:016x}", host.as_ref().unwrap().identity().instance);
    let path = std::env::home_dir().unwrap().join(format!(".isds/s{id}"));
    let base=packet(&id,json!({"request":{"configure":{"epoch":1,"revision":1,"rate_hz":4000000,"samples_per_channel":42}}})).to_string();
    let config = r#"{"epoch":1,"rate_hz":4000000,"revision":1,"samples_per_channel":42}"#;
    let cases = [
        (base.replace(config, "[1,4000000,1,42]"), "malformed"),
        (
            base.replace("\"epoch\":1", "\"epoch\":1,\"epoch\":1"),
            "malformed",
        ),
        (base.replace("\"epoch\":1", "\"epoch\":null"), "malformed"),
        (
            base.replace("\"api\":1", "\"api\":1,\"api\":1"),
            "malformed",
        ),
        (
            base.replace("\"version\":1", "\"version\":1,\"version\":1"),
            "malformed",
        ),
        (
            base.replace("\"version\":1", "\"version\":1,\"error\":null"),
            "malformed",
        ),
        (
            base.replace(
                "\"source\":\"simulator\"",
                "\"source\":{\"simulator\":null}",
            ),
            "malformed",
        ),
        (
            base.replace("\"kind\":\"shared\"", "\"kind\":{\"shared\":null}"),
            "malformed",
        ),
        (
            base.replace("\"revision\":1", "\"revision\":1,\"extra\":0"),
            "malformed",
        ),
        (base.replace("\"configure\"", "\"invalid\""), "malformed"),
        (base.replace("\"api\":1", "\"api\":2"), "incompatible"),
        (base.replace(&id, "wrong"), "incompatible"),
    ];
    for (body, expected) in cases {
        assert_ne!(body, base);
        let mut stream = UnixStream::connect(&path).unwrap();
        stream.set_read_timeout(Some(WATCH)).unwrap();
        let hello = json!({"version":1,"kind":"hello","source":"simulator","instance":id});
        assert_eq!(exchange(&mut stream, &hello.to_string())["kind"], "ready");
        let join = packet(&id, json!({"request":{"join":{"role":"operator"}}}));
        assert_eq!(exchange(&mut stream, &join.to_string())["kind"], "shared");
        let reply = exchange(&mut stream, &body);
        assert_eq!(reply["error"], expected);
        closed(&mut stream);
        assert_eq!(owner.inspect().unwrap().revision, 1);
        event(&format!("invalid {body} -> {expected}"));
    }
}

#[test]
fn malformed_shared_writes_do_not_commit() {
    let home = Home::new();
    let mut p = home.run("live-schema", "");
    for e in ["election", "bind", "publish"] {
        p.expect(e);
    }
    for _ in 0..12 {
        assert!(p.next().starts_with("invalid "));
    }
    p.done();
}

#[test]
fn bad_replies_close_the_connection_before_returning_a_capture() {
    let id = "000000000000001a";
    let identity = Identity {
        source: Source::Simulator,
        instance: 26,
    };
    let capabilities =
        json!({"channels":[1,2],"min_samples":1,"max_samples":65536,"rates_hz":[1000000]});
    let state = json!({"capabilities":capabilities,"instance":26,"peer":2,"epoch":1,"controller":0,"revision":1,"pending":false,"rate_hz":1000000,"samples_per_channel":4,"oldest":0,"latest":0,"latest_revision":0,"fault":"running"});
    let join = packet(id, json!({"reply":{"op":"join","outcome":{"state":state}}})).to_string();
    let header = packet(
        id,
        json!({"reply":{"op":"latest","outcome":{"capture":{"number":1,"revision":1,"bytes":15}}}}),
    )
    .to_string();
    let rejected = packet(
        id,
        json!({"reply":{"op":"latest","outcome":{"rejected":{"reason":{"expired":null}}}}}),
    )
    .to_string();
    let mut cases = vec![
        (rejected, vec![], Error::Malformed),
        (
            header.replace("\"latest\"", "\"exact\""),
            vec![],
            Error::Malformed,
        ),
        (
            header.replace("\"bytes\":15", "\"bytes\":15,\"bytes\":15"),
            vec![],
            Error::Malformed,
        ),
        (
            header.replace("\"bytes\":15", "\"bytes\":2097153"),
            vec![],
            Error::Malformed,
        ),
        (
            header.replace("\"bytes\":15", "\"bytes\":null"),
            vec![],
            Error::Malformed,
        ),
        (
            header.replace("\"revision\":1", "\"extra\":1,\"revision\":1"),
            vec![],
            Error::Malformed,
        ),
        (header.replace(id, "wrong"), vec![], Error::Incompatible),
        (
            header.replace("\"api\":1", "\"api\":2"),
            vec![],
            Error::Incompatible,
        ),
        (
            header.clone(),
            b"ISDSREC\n\x01\0\x01\0\0\0\x01".to_vec(),
            Error::Malformed,
        ),
        (header.clone(), vec![0; 2], Error::Lost),
    ];
    let frame = acquisition::fixture(identity, 2, acquisition::SMALL);
    let mut writer = isds_recording::Writer::begin(Vec::new()).unwrap();
    writer.append(&frame).unwrap();
    let (mut bytes, _) = writer.finish().unwrap();
    let full = header.replace("\"bytes\":15", &format!("\"bytes\":{}", bytes.len()));
    cases.push((full.clone(), bytes.clone(), Error::Malformed));
    bytes[16] ^= 1;
    cases.push((
        full.replace("\"number\":1", "\"number\":2"),
        bytes,
        Error::Malformed,
    ));
    for (body, bytes, expected) in cases {
        println!("{body} actual_bytes={} expected={expected:?}", bytes.len());
        let (caller, mut fake) = UnixStream::pair().unwrap();
        caller.set_nonblocking(true).unwrap();
        fake.set_read_timeout(Some(WATCH)).unwrap();
        let join = join.clone();
        let sender = thread::spawn(move || {
            assert_eq!(protocol::read(&mut fake)["kind"], "hello");
            let ready = json!({"version":1,"kind":"ready","source":"simulator","instance":id});
            fake.write_all(&protocol::frame(ready.to_string().as_bytes()))
                .unwrap();
            assert_eq!(protocol::read(&mut fake)["kind"], "shared");
            fake.write_all(&protocol::frame(join.as_bytes())).unwrap();
            assert_eq!(protocol::read(&mut fake)["kind"], "shared");
            let mut out = protocol::frame(body.as_bytes());
            out.extend(bytes);
            fake.write_all(&out).unwrap();
            fake.shutdown(Shutdown::Write).unwrap();
            closed(&mut fake);
        });
        let client = Client::hello(caller, identity, Instant::now() + WATCH).unwrap();
        let mut shared = SharedClient::join(client, Role::Observer).unwrap();
        assert_eq!(
            shared.latest().unwrap_err(),
            SharedError::Transport(expected)
        );
        sender.join().unwrap();
    }
}
