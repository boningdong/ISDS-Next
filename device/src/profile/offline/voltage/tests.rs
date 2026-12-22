use super::*;
use crate::profile::offline::tests::descriptor;

#[test]
fn signed_connector_and_tip_volts_match_independent_rational_cases() {
    let scale = UnitScale::decode(&descriptor()).unwrap();
    // Exact connector fractions from rational interpolation in mV, then gain and offset.
    for (channel, peak, coarse, level, fractions) in [
        (
            0,
            5000,
            1,
            0,
            [(-66113, 11000), (-73, 11000), (447, 11000), (66487, 11000)],
        ),
        (
            0,
            500,
            0,
            1,
            [(-469, 1000), (1481, 51000), (1681, 51000), (531, 1000)],
        ),
        (
            1,
            5000,
            1,
            0,
            [(-66619, 11000), (-579, 11000), (-59, 11000), (65981, 11000)],
        ),
        (
            1,
            500,
            0,
            1,
            [(-898, 1625), (-14917, 331500), (-3398, 82875), (3033, 6500)],
        ),
    ] {
        let selection = scale.select(channel, -peak, peak, 1).unwrap();
        assert_eq!((selection.coarse, selection.level), (coarse, level));
        let stage = scale.synthetic_stage(channel, coarse, level).unwrap();
        for (code, (num, den)) in [0, 127, 128, 255].into_iter().zip(fractions) {
            let connector = f64::from(num) / f64::from(den);
            for factor in [1, 10] {
                let actual = stage.voltage(code, factor).unwrap();
                let expected = f64::from(num * factor) / f64::from(den);
                let error = (actual.tip_v - expected).abs();
                println!(
                    "ch={channel} peak_mV={peak} code={code} factor={factor} connector_V={:.17e} expected_tip_V={expected:.17e} tip_V={:.17e} error_V={error:e}",
                    actual.connector_v, actual.tip_v
                );
                assert!((actual.connector_v - connector).abs() <= 1e-13);
                assert!(error <= 1e-13 * f64::from(factor));
                assert_eq!(actual.at_rail, code == 0 || code == 255);
            }
        }
    }
}

#[test]
fn every_stage_uses_its_own_correction_at_the_asymmetric_zero_crossing() {
    let mut bytes = descriptor();
    // -400 to +620 mV spans 255 intervals of 4 mV: code 100 cancels the gain term.
    bytes[64..72].copy_from_slice(&[255, 255, 254, 112, 0, 0, 2, 108]);
    let scale = UnitScale::decode(&bytes).unwrap();
    let expected_mv = [
        [[-11, 31, -53, 71], [17, -37, 59, -73]],
        [[23, -43, 61, -79], [-29, 47, -67, 83]],
    ];
    for (channel, table) in expected_mv.into_iter().enumerate() {
        for (coarse, row) in table.into_iter().enumerate() {
            for (level, mv) in row.into_iter().enumerate() {
                let stage = scale.synthetic_stage(channel, coarse, level).unwrap();
                let result = stage.voltage(100, 10).unwrap();
                assert!((result.tip_v - f64::from(mv) / 100.0).abs() <= 1e-12);
            }
        }
    }
    let unity = scale.synthetic_stage(0, 0, 1).unwrap();
    assert!((unity.voltage(200, 1).unwrap().connector_v - 0.431).abs() <= 1e-13);
}

#[test]
fn sign_channel_stage_and_byte_order_changes_are_observable() {
    let mut bytes = descriptor();
    let read = |input: &[u8], channel, coarse, level, code| {
        UnitScale::decode(input)
            .unwrap()
            .synthetic_stage(channel, coarse, level)
            .unwrap()
            .voltage(code, 1)
            .unwrap()
            .connector_v
    };
    let original = read(&bytes, 0, 1, 0, 127);
    assert!((read(&bytes, 1, 1, 0, 127) - original + 0.046).abs() < 1e-13);
    assert!((read(&bytes, 0, 0, 1, 127) - original).abs() > 0.03);
    bytes[86..90].copy_from_slice(&[255, 255, 255, 239]);
    assert!((read(&bytes, 0, 1, 0, 127) - original + 0.034).abs() < 1e-13);
    bytes.swap(80, 81);
    assert_eq!(UnitScale::decode(&bytes), Err(Invalid::WidePreset));
    // Reverse a non-minimum word to keep the descriptor valid while changing slope.
    let mut bytes = descriptor();
    let span = |input: &[u8]| read(input, 0, 0, 1, 255) - read(input, 0, 0, 1, 0);
    assert!((span(&bytes) - 1.0).abs() < 1e-13);
    bytes.swap(100, 101);
    assert!((span(&bytes) - 265.0 / 2305.0).abs() < 1e-13);
}

#[test]
fn invalid_stage_and_factor_do_not_change_later_results() {
    let scale = UnitScale::decode(&descriptor()).unwrap();
    assert_eq!(scale.synthetic_stage(2, 0, 0), Err(Invalid::Channel));
    assert_eq!(scale.synthetic_stage(0, 2, 0), Err(Invalid::Coarse));
    assert_eq!(scale.synthetic_stage(1, 0, 4), Err(Invalid::Level));
    let stage = scale.synthetic_stage(0, 1, 0).unwrap();
    for factor in [-10, 0, 2, i32::MAX] {
        assert_eq!(stage.voltage(127, factor), Err(Invalid::TipFactor));
    }
    // The conversion boundary accepts only u8, so wider values require a checked fit.
    for sample in [-1, 256] {
        assert!(u8::try_from(sample).is_err());
    }
    assert!((stage.voltage(127, 10).unwrap().tip_v + 73.0 / 1100.0).abs() <= 1e-12);
}
