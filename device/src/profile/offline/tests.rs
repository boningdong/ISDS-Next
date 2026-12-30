use super::*;

// Synthetic header and scale records. Opaque fields are padding, not observations.
pub(super) fn descriptor() -> [u8; 299] {
    let mut bytes = [0; 299];
    bytes[0] = 8;
    bytes[0x11..0x1e].copy_from_slice(b"ISDS205C(1.1)");
    bytes[0x24..0x2a].copy_from_slice(&[2, 2, 2, 0, 1, 5]);
    bytes[0x2a..0x3e].copy_from_slice(&[
        0, 15, 66, 64, 0, 61, 9, 0, 0, 122, 18, 0, 0, 244, 36, 0, 2, 220, 108, 0,
    ]);
    bytes[0x3e..0x50].copy_from_slice(&[
        8, 0, 255, 255, 254, 12, 0, 0, 1, 244, 2, 1, 9, 5, 46, 0, 0, 4,
    ]);
    let records = [
        [0, 110, 255, 255, 255, 245, 0, 0, 0, 17],
        [0, 110, 0, 0, 0, 23, 255, 255, 255, 227],
        [1, 9, 0, 0, 0, 31, 255, 255, 255, 219],
        [1, 4, 255, 255, 255, 213, 0, 0, 0, 47],
        [2, 18, 255, 255, 255, 203, 0, 0, 0, 59],
        [2, 8, 0, 0, 0, 61, 255, 255, 255, 189],
        [5, 46, 0, 0, 0, 71, 255, 255, 255, 183],
        [5, 20, 255, 255, 255, 177, 0, 0, 0, 83],
    ];
    bytes[0x50..0xa0].copy_from_slice(records.as_flattened());
    bytes
}

#[test]
fn independent_channel_records_keep_signed_corrections_in_coarse_order() {
    let mut bytes = descriptor();
    let scale = UnitScale::decode(&bytes).unwrap();
    assert_eq!((scale.low_mv, scale.high_mv), (-500, 500));
    assert_eq!(scale.coarse, [265, 1326]);
    let rows = scale
        .channels
        .each_ref()
        .map(|levels| levels.each_ref().map(|l| (l.fine, l.correction_mv)));
    assert_eq!(
        rows,
        [
            [
                (110, [-11, 17]),
                (265, [31, -37]),
                (530, [-53, 59]),
                (1326, [71, -73])
            ],
            [
                (110, [23, -29]),
                (260, [-43, 47]),
                (520, [61, -67]),
                (1300, [-79, 83])
            ],
        ]
    );
    for i in [0x23, 0x27, 0x28, 0x3f, 0x4d, 0x4e, 0xa0] {
        bytes[i] = 255;
    }
    bytes[0x24] |= 1;
    assert_eq!(UnitScale::decode(&bytes), Ok(scale));
}

#[test]
fn full_width_fields_survive_reordering_without_sorting_by_gain() {
    let mut bytes = descriptor();
    bytes[64..72].copy_from_slice(&[128, 0, 0, 0, 127, 255, 255, 255]);
    bytes[100..110].copy_from_slice(&[255, 255, 128, 0, 0, 0, 127, 255, 255, 255]);
    bytes[112..116].fill(0);
    bytes[80..120].rotate_left(20);
    let scale = UnitScale::decode(&bytes).unwrap();
    assert_eq!((scale.low_mv, scale.high_mv), (i32::MIN, i32::MAX));
    assert_eq!(scale.channels[0][0].fine, u16::MAX);
    assert_eq!(scale.channels[0][0].correction_mv, [i32::MIN, i32::MAX]);
    assert_eq!(scale.channels[1][0].correction_mv, [0, 47]);
    for channel in scale.channels {
        assert_eq!(channel[1].fine, 110);
    }
}

#[test]
fn malformed_descriptors_fail_without_affecting_later_decodes() {
    use Invalid::*;
    let bytes = descriptor();
    for len in 0..299 {
        assert_eq!(UnitScale::decode(&bytes[..len]), Err(Length));
    }
    assert_eq!(UnitScale::decode(&[0; 300]), Err(Length));
    for (start, replacement, error) in [
        (0, &[9][..], Profile),
        (17, b"X", Profile),
        (36, &[1], Section),
        (37, &[4], Section),
        (38, &[1], Section),
        (41, &[4], Profile),
        (42, &[1], Profile),
        (62, &[0], Width),
        (62, &[12], Width),
        (64, &[0; 8], Scale),
        (64, &[0, 0, 2, 0], Scale),
        (68, &[0; 4], Scale),
        (72, &[1], Profile),
        (73, &[0, 0], Profile),
        (75, &[5, 47], Profile),
        (79, &[3], Profile),
        (80, &[0, 111], WidePreset),
        (90, &[0, 109], WidePreset),
        (100, &[0, 110], WidePreset),
        (110, &[2, 8], DuplicateFine),
        (140, &[0, 0], WidePreset),
    ] {
        let mut bad = bytes;
        bad[start..start + replacement.len()].copy_from_slice(replacement);
        assert_eq!(UnitScale::decode(&bad), Err(error), "offset {start}");
    }
    let mut split = bytes;
    split[90..92].copy_from_slice(&[1, 4]);
    split[110..112].copy_from_slice(&[0, 110]);
    assert_eq!(UnitScale::decode(&split), Err(WidePreset));
    assert!(UnitScale::decode(&bytes).is_ok());
}

#[test]
fn raw_qualification_is_independent_of_scale_fields() {
    let mut raw: [u8; 299] = crate::tests::capture::descriptor().try_into().unwrap();
    assert!(super::super::decode(&raw).unwrap().1.is_some());
    assert_eq!(UnitScale::decode(&raw), Err(Invalid::Section));
    raw[36..39].copy_from_slice(&[2, 2, 2]);
    raw[62] = 8;
    assert!(super::super::decode(&raw).unwrap().1.is_some());
    assert_eq!(UnitScale::decode(&raw), Err(Invalid::Scale));
    raw[81] = 111;
    assert!(super::super::decode(&raw).unwrap().1.is_none());
}
