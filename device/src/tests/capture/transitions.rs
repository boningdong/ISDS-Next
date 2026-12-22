//! Synthetic revision 08 inputs. No calibration records or physical stimulus.
use super::*;
use crate::profile::{
    Invalid,
    transition::{Request, resolve},
};
use isds_acquisition::{
    Boundary, Continuity, Frame, Origin, Samples as Data, Settings, Source, SourceError,
};

mod adapter;
mod delivery;
mod failures;
use adapter::Scripted;

fn preset() -> Settings {
    Settings {
        rate_hz: 1_000_000,
        samples_per_channel: 16_384,
    }
}

fn fixture() -> Vec<u8> {
    let mut bytes = descriptor();
    bytes[36..39].copy_from_slice(&[2, 2, 2]);
    bytes[62] = 8;
    bytes[64..68].copy_from_slice(&(-500i32).to_be_bytes());
    bytes[68..72].copy_from_slice(&500i32.to_be_bytes());
    for (record, fine) in bytes[80..160]
        .as_chunks_mut::<10>()
        .0
        .iter_mut()
        .zip([110u16, 110, 200, 220, 400, 440, 800, 880])
    {
        record[..2].copy_from_slice(&fine.to_be_bytes());
    }
    bytes
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Range {
    A,
    B,
    Fine,
}
use Range::*;

fn requests(pair: [Range; 2]) -> [Request; 2] {
    std::array::from_fn(|i| {
        let peak = match pair[i] {
            A => 300,
            B => 1100,
            Fine => 600,
        };
        let divisor = if i == 0 { 1 } else { 10 };
        Request {
            channel: i as u8 + 1,
            min_mv: -peak * divisor,
            max_mv: 250 * divisor,
            divisor,
        }
    })
}

// Independent literal expectations (coarse and fine little-endian payloads,
// requested label, rounded low/high ADC codes). A ±200 mV input on a synthetic
// ±500 mV scale gives 127.5 ± 51 * fine/coarse, before nearest-code rounding.
fn expected(range: Range, i: usize) -> ([u8; 2], [u8; 2], &'static str, [u8; 2]) {
    match (range, i) {
        (A, 0) => ([9, 1], [144, 1], "265/400", [51, 204]),
        (A, 1) => ([9, 1], [184, 1], "265/440", [43, 212]),
        (B, 0) => ([46, 5], [144, 1], "1326/400", [112, 143]),
        (B, 1) => ([46, 5], [184, 1], "1326/440", [111, 144]),
        (Fine, 0) => ([9, 1], [200, 0], "265/200", [89, 166]),
        (Fine, 1) => ([9, 1], [220, 0], "265/220", [85, 170]),
        _ => unreachable!(),
    }
}

fn handshake(bytes: Vec<u8>) -> Script {
    let mut script = Script::handshake(bytes[..91].to_vec());
    script.0.insert(6, In(bytes[91..].to_vec()));
    script
}

fn setup(pair: [Range; 2]) -> Script {
    let mut script = handshake(fixture());
    // Preserve the existing literal setup script except for the four gain writes.
    let mut setup = Script::setup();
    for (i, range) in pair.into_iter().enumerate() {
        let (coarse, fine, ..) = expected(range, i);
        for (index, word) in [(18, coarse), (22, fine)] {
            let Out(bytes) = &mut setup.0[index + i * 2] else {
                unreachable!()
            };
            bytes[7..].copy_from_slice(&word);
        }
    }
    script.0.extend(setup.0.into_iter().skip(8));
    script
}

fn capture(pair: [Range; 2]) -> Script {
    let mut script = setup(pair);
    let mut wire = vec![0; 36_864];
    for (i, range) in pair.into_iter().enumerate() {
        let levels = expected(range, i).3;
        for n in 0..16_384 {
            wire[2 * (1028 + n) + i] = levels[n / 8192];
        }
    }
    script
        .0
        .extend(wire.chunks(511).map(|chunk| Samples(chunk.to_vec())));
    script.stops();
    script
}

fn check_frame(frame: &Frame, pair: [Range; 2], session: u64, number: u64) {
    assert!(delivery::consistent(frame, session, number, pair));
    let meta = frame.metadata();
    assert_eq!(meta.id.origin, Origin::Simulated);
    assert_eq!((meta.id.session, meta.id.number), (session, number));
    assert_eq!(meta.requested, preset());
    assert_eq!(meta.applied, None);
    assert_eq!(meta.first_index, None);
    assert!(meta.host_elapsed.unwrap() > Duration::ZERO);
    assert_eq!(meta.preceding, Boundary::Unknown);
    assert_eq!(meta.within, Continuity::Unknown);
    assert_eq!(frame.channels().len(), 2);
    for (i, ch) in frame.channels().iter().enumerate() {
        let (_, _, label, levels) = expected(pair[i], i);
        assert_eq!(usize::from(ch.id), i + 1);
        let input = ch.requested.as_ref().unwrap();
        assert_eq!(input.gain, label);
        assert_eq!(input.coupling, "DC");
        assert_eq!(ch.applied, None);
        let Data::AdcCodes(codes) = &ch.samples else {
            panic!("expected ADC codes")
        };
        assert_eq!(codes.len(), 16_384);
        assert!(
            codes
                .iter()
                .enumerate()
                .all(|(n, &code)| code == levels[n / 8192])
        );
    }
}

#[test]
fn paired_admission_rejects_either_invalid_side_without_setup() {
    let mut source = Scripted::new(1, |_, _| panic!("unexpected port"));
    for i in 0..2 {
        for (min, max, divisor, reason) in [
            (1, 1, 1, Invalid::Bounds),
            (2, 1, 1, Invalid::Bounds),
            (-1, 1, 0, Invalid::Divisor),
            (-5001, 1, 1, Invalid::ConnectorPeak),
            (-5000, 1, 1, Invalid::CoarseFallback),
        ] {
            let mut pair = requests([A, B]);
            pair[i] = Request {
                min_mv: min,
                max_mv: max,
                divisor,
                ..pair[i]
            };
            assert_eq!(source.change(pair), Err(SourceError::InvalidCount));
            assert_eq!(source.rejection, Some(reason));
        }
        let mut pair = requests([A, B]);
        pair[i].channel = 2 - i as u8;
        assert!(source.change(pair).is_err());
        assert_eq!(source.rejection, Some(Invalid::Channel));
    }
    for (offset, value, reason) in [
        (62, 7, Invalid::Width),
        (64, 0, Invalid::Scale),
        (101, 110, Invalid::WidePreset),
    ] {
        source.descriptor = fixture();
        source.descriptor[offset] = value;
        assert!(source.change(requests([A, A])).is_err());
        assert_eq!(source.rejection, Some(reason));
    }
    source.descriptor = fixture();
    source.descriptor.copy_within(100..102, 120);
    assert!(source.change(requests([A, A])).is_err());
    assert_eq!(source.rejection, Some(Invalid::DuplicateFine));
    source.descriptor = fixture();
    source.descriptor[64..68].copy_from_slice(&(-1i32).to_be_bytes());
    let mut pair = requests([A, A]);
    pair[1].min_mv = -9000;
    assert!(source.change(pair).is_err());
    assert_eq!(source.rejection, Some(Invalid::FineFallback));
    for (settings, error) in [
        (
            Settings {
                rate_hz: 4_000_000,
                ..preset()
            },
            SourceError::UnsupportedRate,
        ),
        (
            Settings {
                samples_per_channel: 1,
                ..preset()
            },
            SourceError::InvalidCount,
        ),
    ] {
        assert_eq!(
            source
                .staging
                .clone()
                .submit(pair, || source.start(settings)),
            Err(error)
        );
        assert!(source.staging.empty());
    }
    assert_eq!(source.generation, 0);
    assert!(source.plan.is_none());
    assert_eq!(source.pull(), Err(SourceError::Stopped));
    assert_eq!(source.configure(preset()), Err(SourceError::Stopped));
}

#[test]
fn descriptor_order_and_fine_threshold_control_both_stages() {
    // At G=265, the fine threshold is floor(132500 / fine) connector mV.
    for (mv, words) in [(330, [400, 220]), (331, [400, 220]), (332, [200, 220])] {
        let mut pair = requests([A, A]);
        for req in &mut pair {
            req.min_mv = -mv * req.divisor;
        }
        let inputs = resolve(&fixture(), pair).unwrap();
        assert_eq!(inputs.map(|p| p.fine_word), words);
        assert_eq!(inputs.map(|p| p.coarse), [0, 0]);
        assert_eq!(inputs.map(|p| p.level), [if mv <= 331 { 2 } else { 1 }, 1]);
    }
    let mut reordered = fixture();
    reordered[100..140].rotate_left(20);
    let inputs = resolve(&reordered, requests([A, B])).unwrap();
    assert_eq!(
        inputs.map(|p| (p.coarse, p.level, p.coarse_word, p.fine_word)),
        [(0, 2, 265, 200), (1, 2, 1326, 220)]
    );
}

#[test]
fn reapply_change_return_restart_and_change_both() {
    for driven in 0..2 {
        let mut changed = [A, A];
        changed[driven] = B;
        let sequence = [
            [A, A],
            [A, A],
            [A, A],
            changed,
            [A, A],
            changed,
            [Fine, Fine],
            [A, A],
        ];
        let mut source = Scripted::new(7, move |generation, number| {
            assert_eq!(generation, [1, 1, 2, 3, 4, 5, 6, 7][number as usize - 1]);
            (capture(sequence[number as usize - 1]), Ok(()))
        });
        for (n, pair) in sequence.into_iter().enumerate() {
            if n == 1 {
                let before = source.plan;
                let mut invalid = requests([B, B]);
                invalid[driven].divisor = 3;
                assert_eq!(source.change(invalid), Err(SourceError::InvalidCount));
                assert_eq!(source.rejection, Some(Invalid::Divisor));
                assert_eq!(source.plan, before);
            } else {
                if n == 5 {
                    source.stop().unwrap();
                    assert_eq!(source.pull(), Err(SourceError::Stopped));
                }
                source.change(requests(pair)).unwrap();
            }
            assert_eq!(source.plan.unwrap().map(|p| p.request), requests(pair));
            check_frame(&source.pull().unwrap(), pair, 7, n as u64 + 1);
            assert_eq!(
                source.audit.phases,
                [
                    "scope start",
                    "channel enable",
                    "channel enable",
                    "sample rate",
                    "coarse gain",
                    "coarse gain",
                    "fine gain",
                    "fine gain",
                    "DC coupling",
                    "DC coupling",
                    "capture requested",
                    "sample transfer complete",
                    "attempt CH2 off",
                    "CH2 off",
                    "attempt CH1 off",
                    "CH1 off"
                ]
            );
        }
        source.stop().unwrap();
    }
}
