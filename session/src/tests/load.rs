use super::*;
use protocol::{message, read};
use std::io::Read;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

static HIGH: AtomicUsize = AtomicUsize::new(0);
static BLOCKED: AtomicUsize = AtomicUsize::new(0);
static PARTIAL: AtomicUsize = AtomicUsize::new(0);

pub fn constrain(stream: &UnixStream) {
    if matches!(
        std::env::var("MODE").as_deref(),
        Ok("load" | "baseline" | "live-load" | "live-baseline")
    ) {
        rustix::net::sockopt::set_socket_send_buffer_size(stream, 2048).unwrap();
    }
}
pub fn admitted(count: usize) {
    HIGH.fetch_max(count, SeqCst);
}
pub fn expired(writing: bool) {
    if writing { &BLOCKED } else { &PARTIAL }.fetch_add(1, SeqCst);
}

pub(super) fn usage() -> (f64, i64) {
    let mut data = std::mem::MaybeUninit::uninit();
    // SAFETY: getrusage initializes this output on success.
    let data = unsafe {
        assert_eq!(libc::getrusage(libc::RUSAGE_SELF, data.as_mut_ptr()), 0);
        data.assume_init()
    };
    let seconds = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 * 1e-6;
    let scale = if cfg!(target_vendor = "apple") {
        1
    } else {
        1024
    };
    (
        seconds(data.ru_utime) + seconds(data.ru_stime),
        data.ru_maxrss as i64 * scale,
    )
}

fn socket(id: &str) -> UnixStream {
    let path = std::env::home_dir()
        .unwrap()
        .join(".isds")
        .join(format!("d{id}"));
    let stream = UnixStream::connect(path).unwrap();
    stream.set_read_timeout(Some(WATCH)).unwrap();
    stream.set_write_timeout(Some(WATCH)).unwrap();
    stream
}

fn connected(id: &str) -> UnixStream {
    let mut peer = socket(id);
    peer.write_all(&message(id, "hello")).unwrap();
    assert_eq!(read(&mut peer)["kind"], "ready");
    peer
}

fn nonreader(id: &str) -> UnixStream {
    let mut stalled = connected(id);
    stalled.set_nonblocking(true).unwrap();
    let requests = message(id, "status").repeat(4096);
    assert!(stalled.write(&requests).unwrap() > 4096);
    stalled
}

pub(super) fn run(load: bool) {
    let Session::Host(host) = start_or_attach(Source::Device, |_, _| Ok(())).unwrap() else {
        panic!()
    };
    let id = format!("{:016x}", host.identity().instance);
    let mut clients = [
        attach(Source::Device).unwrap(),
        attach(Source::Device).unwrap(),
    ];
    let mut held = vec![];
    let mut trickles = vec![];
    let mut churn = 0;
    let start = Instant::now();
    if load {
        for _ in 0..3 {
            let mut peer = connected(&id);
            peer.write_all(&[0]).unwrap();
            trickles.push(thread::spawn(move || {
                for b in [0, 1, 0, 1, 2, 3, 4, 5, 6, 7] {
                    thread::sleep(Duration::from_millis(220));
                    if peer.write_all(&[b]).is_err() {
                        break;
                    }
                }
            }));
            held.push(nonreader(&id));
        }
        let mut extra = socket(&id);
        match extra.read(&mut [0]) {
            Ok(0) => (),
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => (),
            result => panic!("excess peer still connected: {result:?}"),
        }
    }
    let cpu = usage().0;
    let begin = Instant::now();
    let mut worst = Duration::ZERO;
    for _ in 0..100 {
        for client in &mut clients {
            let since = Instant::now();
            assert_eq!(client.status().unwrap(), host.identity());
            worst = worst.max(since.elapsed());
        }
    }
    let elapsed = begin.elapsed();
    let (after, rss) = usage();
    let high = HIGH.load(SeqCst);
    assert_eq!(high, if load { 8 } else { 2 });
    if load {
        for handle in trickles {
            handle.join().unwrap();
        }
        assert_eq!(BLOCKED.load(SeqCst), 3);
        assert_eq!(PARTIAL.load(SeqCst), 3);
        held.clear();
        for _ in 0..32 {
            let mut fresh = attach(Source::Device).unwrap();
            fresh.status().unwrap();
            churn += 1;
        }
        event("churn complete");
        held.push(nonreader(&id));
        // Drive enough fair turns to fill the deliberately small send buffer.
        for _ in 0..64 {
            clients[0].status().unwrap();
        }
    }
    let shutdown = Instant::now();
    host.shutdown().unwrap();
    assert!(shutdown.elapsed() < Duration::from_millis(3000));
    for client in &mut clients {
        assert!(client.wait_for_end(TIMEOUT).unwrap());
    }
    event(&format!(
        "metrics load={load} high={high} blocked={} partial={} churn={churn} exchanges=200 wall_ms={:.3} worst_ms={:.3} cpu_s={:.6} peak_rss_bytes={rss} shutdown_ms={:.3} total_ms={:.3}",
        BLOCKED.load(SeqCst),
        PARTIAL.load(SeqCst),
        elapsed.as_secs_f64() * 1e3,
        worst.as_secs_f64() * 1e3,
        after - cpu,
        shutdown.elapsed().as_secs_f64() * 1e3,
        start.elapsed().as_secs_f64() * 1e3
    ));
}

#[test]
fn matched_status_workloads_with_and_without_saturation() {
    for _ in 0..3 {
        for mode in ["baseline", "load"] {
            let home = Home::new();
            let mut child = home.run(mode, "");
            for e in ["election", "bind", "publish"] {
                child.expect(e);
            }
            if mode == "load" {
                child.expect("churn complete");
            }
            assert!(child.next().starts_with("metrics "));
            child.done();
        }
    }
}
