use super::*;
use serde_json::{Value, json};
use std::io::Read;

pub(super) fn frame(body: &[u8]) -> Vec<u8> {
    let mut bytes = (body.len() as u32).to_be_bytes().to_vec();
    bytes.extend_from_slice(body);
    bytes
}

pub(super) fn message(id: &str, kind: &str) -> Vec<u8> {
    frame(
        format!(r#"{{"version":1,"source":"device","instance":"{id}","kind":"{kind}"}}"#)
            .as_bytes(),
    )
}

pub(super) fn read(stream: &mut UnixStream) -> Value {
    let mut header = [0; 4];
    stream.read_exact(&mut header).unwrap();
    let size = u32::from_be_bytes(header);
    assert!((1..=65536).contains(&size));
    let mut body = vec![0; size as usize];
    stream.read_exact(&mut body).unwrap();
    serde_json::from_slice(&body).unwrap()
}

pub(super) fn raw(home: &Home, id: &str) -> UnixStream {
    let stream = UnixStream::connect(home.socket(id)).unwrap();
    stream.set_read_timeout(Some(WATCH)).unwrap();
    stream.set_write_timeout(Some(WATCH)).unwrap();
    stream
}

fn failure(id: &str, error: Value) -> Vec<u8> {
    let body = json!({
        "version": 1, "source": "device", "instance": id, "kind": "failure", "error": error
    });
    frame(body.to_string().as_bytes())
}

fn invalid(id: &str, kind: &str) -> Vec<(Vec<u8>, Error)> {
    let text = String::from_utf8(message(id, kind)[4..].to_vec()).unwrap();
    let wrong_kind = json!({
        "version": 1, "source": "device", "instance": id, "kind": {(kind): null}
    });
    let wrong_source = json!({
        "version": 1, "source": {"device": null}, "instance": id, "kind": kind
    });
    vec![
        (frame(wrong_kind.to_string().as_bytes()), Error::Malformed),
        (frame(wrong_source.to_string().as_bytes()), Error::Malformed),
        (failure(id, json!({"busy": null})), Error::Malformed),
        (failure(id, Value::Null), Error::Malformed),
        (vec![0; 4], Error::Malformed),
        (65537u32.to_be_bytes().to_vec(), Error::Malformed),
        (u32::MAX.to_be_bytes().to_vec(), Error::Malformed),
        (frame(&[0xff]), Error::Malformed),
        (frame(b"{}"), Error::Malformed),
        (
            frame(format!(r#"[1,"device","{id}","{kind}"]"#).as_bytes()),
            Error::Malformed,
        ),
        (
            frame(
                text.replace("\"version\":1", "\"version\":1,\"extra\":0")
                    .as_bytes(),
            ),
            Error::Malformed,
        ),
        (message(id, "mystery"), Error::Malformed),
        (
            frame(text.replace("\"version\":1", "\"version\":2").as_bytes()),
            Error::Incompatible,
        ),
        (
            frame(text.replace("device", "simulator").as_bytes()),
            Error::Incompatible,
        ),
        (message("wrong", kind), Error::Incompatible),
    ]
}

fn maximum(id: &str, kind: &str) -> Vec<u8> {
    let mut body = message(id, kind)[4..].to_vec();
    body.resize(65536, b' ');
    frame(&body)
}

fn eof(stream: &mut UnixStream) {
    match stream.read(&mut [0]) {
        Ok(0) => (),
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => (),
        result => panic!("expected EOF: {result:?}"),
    }
}

#[test]
fn server_frames_are_bounded_and_bad_peers_are_isolated() {
    let home = Home::new();
    let (host, id) = home.host("start");
    let mut good = raw(&home, &id);
    let mut joined = maximum(&id, "hello");
    joined.extend(message(&id, "status"));
    good.write_all(&joined[..2]).unwrap();
    good.write_all(&joined[2..]).unwrap();
    assert_eq!(
        read(&mut good),
        json!({"version":1,"source":"device","instance":id,"kind":"ready"})
    );
    assert_eq!(read(&mut good)["kind"], "status");
    for (bytes, error) in invalid(&id, "hello") {
        let mut stream = raw(&home, &id);
        stream.write_all(&bytes).unwrap();
        let reply = read(&mut stream);
        println!("server {} bytes -> {reply}", bytes.len());
        assert_eq!(reply["kind"], "failure");
        assert_eq!(
            reply["error"],
            if error == Error::Malformed {
                "malformed"
            } else {
                "incompatible"
            }
        );
        eof(&mut stream);
    }
    for bytes in [vec![0, 0], vec![0, 0, 0, 4, 1], vec![]] {
        let mut stream = raw(&home, &id);
        stream.write_all(&bytes).unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        eof(&mut stream);
    }
    let mut broken = raw(&home, &id);
    broken.write_all(&message(&id, "hello")).unwrap();
    drop(broken);
    let mut stalled = raw(&home, &id);
    stalled.write_all(&[0]).unwrap();
    let start = Instant::now();
    eof(&mut stalled);
    assert!((Duration::from_millis(1800)..WATCH).contains(&start.elapsed()));
    good.write_all(&message(&id, "status")).unwrap();
    assert_eq!(read(&mut good)["kind"], "status");
    host.shutdown();
    assert_eq!(read(&mut good)["kind"], "ending");
    eof(&mut good);
}

#[test]
fn client_checks_independent_responses_and_deadlines() {
    let id = "000000000000001a";
    let identity = Identity {
        source: Source::Device,
        instance: 26,
    };
    let mut cases = invalid(id, "ready");
    cases.push((failure(id, json!("busy")), Error::Busy));
    cases.extend([
        (vec![], Error::Lost),
        (vec![0, 0], Error::Lost),
        (vec![0, 0, 0, 4, 1], Error::Lost),
    ]);
    for (bytes, error) in cases {
        let (caller, mut fake) = UnixStream::pair().unwrap();
        caller.set_nonblocking(true).unwrap();
        fake.set_read_timeout(Some(WATCH)).unwrap();
        fake.write_all(&bytes).unwrap();
        fake.shutdown(std::net::Shutdown::Write).unwrap();
        let actual = Client::hello(caller, identity, Instant::now() + WATCH).err();
        println!("client {} bytes -> {actual:?}", bytes.len());
        assert_eq!(actual, Some(error));
        assert_eq!(read(&mut fake)["kind"], "hello");
        eof(&mut fake);
    }
    let (caller, mut fake) = UnixStream::pair().unwrap();
    caller.set_nonblocking(true).unwrap();
    let sender = thread::spawn(move || {
        assert_eq!(read(&mut fake)["kind"], "hello");
        let mut joined = maximum(id, "ready");
        joined.extend(message(id, "ending"));
        fake.write_all(&joined[..1]).unwrap();
        fake.write_all(&joined[1..]).unwrap();
    });
    let mut client = Client::hello(caller, identity, Instant::now() + WATCH).unwrap();
    assert!(client.wait_for_end(WATCH).unwrap());
    sender.join().unwrap();
    let (caller, _silent) = UnixStream::pair().unwrap();
    caller.set_nonblocking(true).unwrap();
    assert_eq!(
        Client::hello(caller, identity, Instant::now() + TIMEOUT).err(),
        Some(Error::Timeout)
    );
}
