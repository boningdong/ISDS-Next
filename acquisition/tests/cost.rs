use isds_acquisition::*;
use std::time::Instant;

fn run(count: usize, pulls: usize) {
    let mut sim = Simulator::new(2);
    sim.start(Settings {
        rate_hz: 1_000_000,
        samples_per_channel: count,
    })
    .unwrap();
    let start = Instant::now();
    for number in 1..=pulls {
        let frame = sim.pull().unwrap();
        assert_eq!(frame.metadata().id.number, number as u64);
        assert_eq!(
            frame.metadata().first_index,
            Some(((number - 1) * count) as u64)
        );
        assert_eq!(frame.channels().len(), 2);
        for ch in frame.channels() {
            let Samples::Volts(values) = &ch.samples else {
                panic!("expected volts")
            };
            assert_eq!((values.len(), values.capacity()), (count, count));
            std::hint::black_box(values);
        }
    }
    let elapsed = start.elapsed();
    sim.stop().unwrap();
    println!(
        "frames={pulls} samples/channel/frame={count} total={} payload_bytes/frame={} source_bytes={} elapsed={elapsed:?} us/frame={:.3}",
        count * 2 * pulls,
        count * 16,
        std::mem::size_of_val(&sim),
        elapsed.as_secs_f64() * 1e6 / pulls as f64
    );
}

#[test]
fn bounded_payload() {
    run(1, 1);
    run(65_536, 1);
    assert_eq!(
        Simulator::new(2).start(Settings {
            rate_hz: 1_000_000,
            samples_per_channel: 65_537
        }),
        Err(SourceError::InvalidCount)
    );
}

#[test]
#[ignore = "release measurement: set SAMPLES and PULLS"]
fn measure_pulls() {
    let parameter = |key| std::env::var(key).unwrap().parse::<usize>().unwrap();
    run(parameter("SAMPLES"), parameter("PULLS"));
}
