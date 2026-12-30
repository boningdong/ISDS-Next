use isds_acquisition::*;
use isds_recording::{Error, Reader, Writer, select};
use std::io::{self, Read};
use std::num::NonZeroU64;
use std::time::Duration;

// Hand-packed little-endian fields; checksums from Python zlib.crc32.
fn golden() -> Vec<u8> {
    let hex = concat!(
        "495344535245430a0100",
        "017c00000001ffffffffffffffff00000000000000800200000003000000010400000002000000",
        "010800000000000000010700000000000000090000000202010000000100000002000000",
        "0902000000c2b50101000000670100000063000000ff",
        "0200000000000100000000000000000100000000000000800100000000000000f4941e40",
        "02080000000100000000000000a9858ea5"
    );
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

fn fixture() -> Frame {
    let m = Metadata {
        id: CaptureId {
            origin: Origin::Device,
            session: u64::MAX,
            number: 1 << 63,
        },
        requested: Settings {
            rate_hz: 2,
            samples_per_channel: 3,
        },
        applied: Some(Settings {
            rate_hz: 4,
            samples_per_channel: 2,
        }),
        first_index: Some(8),
        host_elapsed: Some(Duration::new(7, 9)),
        preceding: Boundary::Discontinuity,
        within: Continuity::Breaks(vec![1]),
    };
    Frame::new(
        m,
        vec![
            Channel {
                id: 9,
                label: "µ".into(),
                requested: Some(InputSettings {
                    gain: "g".into(),
                    coupling: "c".into(),
                }),
                applied: None,
                samples: Samples::AdcCodes(vec![0, 255]),
            },
            Channel {
                id: 2,
                label: String::new(),
                requested: None,
                applied: Some(InputSettings {
                    gain: String::new(),
                    coupling: String::new(),
                }),
                samples: Samples::Volts(vec![-0., f64::from_bits(1)]),
            },
        ],
    )
    .unwrap()
}

fn round_trip(frames: &[Frame]) -> Vec<u8> {
    let mut writer = Writer::begin(vec![]).unwrap();
    for frame in frames {
        writer.append(frame).unwrap();
    }
    let (bytes, n) = writer.finish().unwrap();
    assert_eq!(n as usize, frames.len());
    let mut reader = Reader::open(bytes.as_slice()).unwrap();
    for expected in frames {
        let actual = reader.next_frame().unwrap().unwrap();
        assert_eq!(&actual, expected);
        for (a, b) in actual.channels().iter().zip(expected.channels()) {
            if let (Samples::Volts(v), Samples::Volts(w)) = (&a.samples, &b.samples) {
                assert!(v.iter().zip(w).all(|(x, y)| x.to_bits() == y.to_bits()));
            }
        }
    }
    assert_eq!(reader.validate().unwrap(), n);
    bytes
}

#[test]
fn selection_uses_ordinal_and_preserves_the_original_frame() {
    let first = fixture();
    let mut file = isds_recording::Indexed::open(io::Cursor::new(golden())).unwrap();
    assert_eq!(file.scan(|frame| assert_eq!(frame, &first)).unwrap(), None);
    assert_eq!(file.scan(|_| unreachable!()).unwrap(), Some(1));
    assert_eq!(file.advance(1).unwrap().as_ref(), Some(&first));
    let one = select(&golden()[..], NonZeroU64::MIN).unwrap();
    assert_eq!(one.total, 1);
    assert_eq!(one.frame.as_ref(), Some(&first));
    let Samples::Volts(values) = &one.frame.as_ref().unwrap().channels()[1].samples else {
        panic!("missing volts");
    };
    assert_eq!(
        values.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
        [1 << 63, 1]
    );
    let mut m = first.metadata().clone();
    m.id.number += 1;
    m.applied = None;
    m.requested.samples_per_channel = 2;
    m.first_index = None;
    m.host_elapsed = None;
    m.within = Continuity::Unknown;
    let mut channels = first.channels().to_vec();
    channels.reverse();
    channels[0].applied = None;
    channels[1].requested = None;
    let second = Frame::new(m.clone(), channels.clone()).unwrap();
    m.id.number += 1;
    m.requested.rate_hz = 88;
    let frames = [first, second, Frame::new(m, channels).unwrap()];
    let bytes = round_trip(&frames);
    for n in [1, 3, 2, 1, 4] {
        let ordinal = NonZeroU64::new(n).unwrap();
        let selected = select(&bytes[..], ordinal).unwrap();
        assert_eq!(selected.ordinal, ordinal);
        assert_eq!(selected.total, 3);
        assert_eq!(selected.frame.as_ref(), frames.get(n as usize - 1));
    }
}

#[test]
fn selection_requires_eof_and_releases_input_on_failure() {
    struct Fault<'a>(&'a std::cell::Cell<bool>);
    impl Read for Fault<'_> {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("injected"))
        }
    }
    impl Drop for Fault<'_> {
        fn drop(&mut self) {
            self.0.set(true);
        }
    }
    for n in [NonZeroU64::MIN, NonZeroU64::MAX] {
        let dropped = std::cell::Cell::new(false);
        let bytes = golden();
        assert!(matches!(
            select(bytes.as_slice().chain(Fault(&dropped)), n),
            Err(Error::Io(_))
        ));
        assert!(dropped.get());
        assert!(matches!(select(&bytes[..143], n), Err(Error::Incomplete)));
        assert_eq!(select(&bytes[..], n).unwrap().total, 1);
    }
}

#[test]
fn independent_bytes_and_exact_values() {
    assert_eq!(round_trip(&[fixture()]), golden());
    let bytes = golden();
    let mut reader = Reader::open(bytes.as_slice()).unwrap();
    assert_eq!(reader.next_frame().unwrap(), Some(fixture()));
    assert_eq!(reader.validate().unwrap(), 1);
}

#[test]
fn raw_and_reconfigured_simulator() {
    use isds_device::{CaptureSettings, RawCapture, UnverifiedInputs};
    let raw = RawCapture {
        scales: None,
        settings: CaptureSettings::default(),
        unverified_inputs: UnverifiedInputs {
            requested_gain: "wide",
            requested_coupling: "DC",
        },
        elapsed: Duration::new(0, 123),
        adc_codes: [7, 255].repeat(16384),
    }
    .into_frame(8, 44)
    .unwrap();
    assert_eq!(raw.metadata().applied, None);
    assert_eq!(raw.metadata().within, Continuity::Unknown);
    for (ch, code) in raw.channels().iter().zip([7, 255]) {
        assert_eq!(ch.samples, Samples::AdcCodes(vec![code; 16384]));
    }
    round_trip(&[raw]);
    let mut sim = Simulator::new(6);
    let mut settings = Settings {
        rate_hz: 1_000_000,
        samples_per_channel: 400,
    };
    sim.start(settings).unwrap();
    let first = sim.pull().unwrap();
    assert_eq!(
        first.channels()[0].samples,
        Samples::Volts([vec![3.3; 160], vec![0.; 240]].concat())
    );
    settings.samples_per_channel = 65536;
    sim.configure(settings).unwrap();
    let second = sim.pull().unwrap();
    sim.stop().unwrap();
    sim.start(settings).unwrap();
    round_trip(&[first, second, sim.pull().unwrap()]);
    sim.stop().unwrap();
}

// Bitwise oracle independent of the table implementation.
fn repair(record: &mut [u8]) {
    let (bytes, stored) = record.split_at_mut(record.len() - 4);
    let mut crc = u32::MAX;
    for &byte in bytes.iter() {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb88320
            } else {
                crc >> 1
            };
        }
    }
    stored.copy_from_slice(&(!crc).to_le_bytes());
}

fn check(bytes: &[u8]) -> Result<u64, Error> {
    Reader::open(bytes)?.validate()
}

#[test]
fn every_prefix_and_bad_envelopes() {
    let g = golden();
    for i in 0..g.len() {
        assert!(matches!(check(&g[..i]), Err(Error::Incomplete)), "{i}");
    }
    for i in [0, 10, 35, 142, 145, 159] {
        let mut b = g.clone();
        b[i] ^= 1;
        assert!(check(&b).is_err());
    }
    let mut b = g.clone();
    b[8] = 2;
    assert!(matches!(check(&b[..10]), Err(Error::UnsupportedVersion(2))));
    b = g.clone();
    b[11..15].fill(255);
    assert!(matches!(check(&b[..15]), Err(Error::Limit)));
    b = g.clone();
    b[148] = 2;
    repair(&mut b[143..]);
    assert!(matches!(check(&b), Err(Error::Invalid)));
    for tail in [&g[143..], &[0][..]] {
        assert!(matches!(
            check(&[&g[..], tail].concat()),
            Err(Error::Invalid)
        ));
    }
    let mut reader = Reader::open(&g[..100]).unwrap();
    assert!(matches!(reader.next_frame(), Err(Error::Incomplete)));
    assert!(matches!(reader.next_frame(), Err(Error::Failed)));
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("injected"))
        }
    }
    for i in [0, 14, 100, g.len()] {
        assert!(matches!(
            Reader::open(g[..i].chain(Broken)).and_then(Reader::validate),
            Err(Error::Io(_))
        ));
    }
}

#[test]
fn semantic_mutations_with_valid_checksums() {
    for (offset, bytes) in [
        (0, &[2][..]),
        (17, &[0]),
        (25, &[2]),
        (30, &[128]),
        (35, &[255; 8]),
        (52, &1_000_000_000u32.to_le_bytes()),
        (56, &[4]),
        (57, &[3]),
        (62, &[0]),
        (66, &[1]),
        (75, &[255]),
        (92, &[9]),
        (107, &[2]),
        (108, &f64::INFINITY.to_le_bytes()),
    ] {
        let mut b = golden();
        b[15 + offset..15 + offset + bytes.len()].copy_from_slice(bytes);
        repair(&mut b[10..143]);
        assert!(matches!(check(&b), Err(Error::Invalid)), "{offset}");
    }
    for (offset, n) in [
        (21, 65537u32),
        (30, 65537),
        (58, 65536),
        (66, 256),
        (71, 4097),
    ] {
        let mut b = golden();
        b[15 + offset..19 + offset].copy_from_slice(&n.to_le_bytes());
        repair(&mut b[10..143]);
        assert!(matches!(check(&b), Err(Error::Limit)), "{offset}");
    }
}

#[test]
fn consecutive_single_session_and_poisoned_writer() {
    let g = golden();
    for offset in [0, 1, 9, 10] {
        let mut b = [&g[..143], &g[10..]].concat();
        b[157] = 1;
        b[148 + offset] ^= 1;
        b[281] = 2;
        repair(&mut b[143..276]);
        repair(&mut b[276..]);
        assert!(matches!(check(&b), Err(Error::Invalid)));
    }
    let mut w = Writer::begin(vec![]).unwrap();
    w.append(&fixture()).unwrap();
    assert!(matches!(w.append(&fixture()), Err(Error::Invalid)));
    assert!(matches!(w.append(&fixture()), Err(Error::Failed)));
    assert!(matches!(w.finish(), Err(Error::Failed)));
    assert!(matches!(
        Writer::begin(vec![]).unwrap().finish(),
        Err(Error::Invalid)
    ));
}

#[test]
fn maximum_channels_strings_and_exact_payload_boundary() {
    let mut m = fixture().metadata().clone();
    m.applied = None;
    m.host_elapsed = None;
    m.first_index = None;
    m.within = Continuity::Unknown;
    let channel = |id| Channel {
        id,
        label: String::new(),
        requested: None,
        applied: None,
        samples: Samples::AdcCodes(vec![0; 3]),
    };
    round_trip(&[Frame::new(m.clone(), (1..=255).map(channel).collect()).unwrap()]);
    m.requested.samples_per_channel = 65536;
    let mut channels: Vec<_> = (1..=38)
        .map(|id| Channel {
            samples: if id <= 31 {
                Samples::Volts(vec![1.; 65536])
            } else {
                Samples::AdcCodes(vec![0; 65536])
            },
            ..channel(id)
        })
        .collect();
    // 34 metadata bytes, 8 overhead per channel and 255 * 65536 sample bytes.
    let mut padding = 65536 - 34 - 38 * 8;
    for ch in &mut channels {
        ch.label = "a".repeat(padding.min(4096));
        padding -= ch.label.len();
    }
    let exact = Frame::new(m.clone(), channels.clone()).unwrap();
    assert_eq!(round_trip(&[exact]).len(), 16 * 1024 * 1024 + 36);
    for index in [37, 0] {
        channels[index].label.push('x');
        let frame = Frame::new(m.clone(), channels.clone()).unwrap();
        assert!(matches!(
            Writer::begin(vec![]).unwrap().append(&frame),
            Err(Error::Limit)
        ));
    }
}
