use isds_acquisition::{Boundary, CaptureId, Continuity, Origin, Samples, Settings};
use isds_device::{CaptureSettings, ConversionError, RawCapture, UnverifiedInputs};
use std::time::Duration;

fn fixture() -> RawCapture {
    let mut codes = Vec::new();
    for i in 0..16_384 {
        codes.push((i % 256) as u8);
        codes.push((255 - (i * 7) % 256) as u8);
    }
    RawCapture {
        scales: None,
        settings: CaptureSettings {
            channels: vec![1, 2],
            rate_hz: 1_000_000,
            samples_per_channel: 16_384,
        },
        unverified_inputs: UnverifiedInputs {
            requested_gain: "fixture gain",
            requested_coupling: "fixture coupling",
        },
        elapsed: Duration::from_micros(23_456),
        adc_codes: codes,
    }
}

#[test]
fn invalid_or_mismatched_scale_leaves_both_channels_raw() {
    use isds_acquisition::VoltageScale;
    let good = VoltageScale {
        step_v: 0.04,
        at_zero_v: -5.,
    };
    let mut raw = fixture();
    raw.scales = Some([good; 2]);
    assert!(raw.into_frame(1, 1).unwrap().scales().is_none());
    for step_v in [f64::NAN, f64::INFINITY, -1., 0., 0.001, 1000.] {
        let mut raw = fixture();
        raw.unverified_inputs = UnverifiedInputs {
            requested_gain: "wide",
            requested_coupling: "DC",
        };
        raw.scales = Some([good, VoltageScale { step_v, ..good }]);
        assert!(raw.into_frame(1, 1).unwrap().scales().is_none());
    }
}

#[test]
fn preserves_all_adc_codes_and_requests_without_confirming_settings() {
    let frame = fixture().into_frame(42, 8).unwrap();
    let m = frame.metadata();
    println!("{m:?}");
    assert_eq!(
        m.id,
        CaptureId {
            origin: Origin::Device,
            session: 42,
            number: 8
        }
    );
    assert_eq!(
        m.requested,
        Settings {
            rate_hz: 1_000_000,
            samples_per_channel: 16_384
        }
    );
    assert_eq!(m.applied, None);
    assert_eq!(m.host_elapsed, Some(Duration::from_micros(23_456)));
    assert_eq!(m.first_index, None);
    assert_eq!(m.preceding, Boundary::Unknown);
    assert_eq!(m.within, Continuity::Unknown);
    assert_eq!(frame.elapsed_seconds(0, 1), None);
    assert_eq!(frame.channels().len(), 2);
    for (i, ch) in frame.channels().iter().enumerate() {
        assert_eq!(ch.id, i as u8 + 1);
        assert_eq!(ch.label, ["CH1", "CH2"][i]);
        assert_eq!(ch.applied, None);
        let request = ch.requested.as_ref().unwrap();
        assert_eq!(request.gain, "fixture gain");
        assert_eq!(request.coupling, "fixture coupling");
        let Samples::AdcCodes(codes) = &ch.samples else {
            panic!("expected raw ADC codes")
        };
        assert_eq!(codes.len(), 16_384);
        let mut expected = [0_u8, 255][i];
        for &code in codes {
            assert_eq!(code, expected);
            expected = expected.wrapping_add([1, 249][i]);
        }
        println!("CH{} matched all {} codes", ch.id, codes.len());
    }
}

#[test]
fn malformed_captures_fail_before_splitting_and_next_conversion_succeeds() {
    use ConversionError::*;
    for received in [32_767, 32_769] {
        let mut raw = fixture();
        raw.adc_codes.resize(received, 0);
        assert_eq!(
            raw.into_frame(1, 1),
            Err(LengthMismatch {
                expected: 32_768,
                received
            })
        );
    }
    for channels in [vec![], vec![1, 1], vec![2, 1], vec![1]] {
        let mut raw = fixture();
        raw.settings.channels = channels;
        assert_eq!(raw.into_frame(1, 1), Err(UnsupportedSettings));
    }
    let mut raw = fixture();
    raw.settings.rate_hz = 2_000_000;
    assert_eq!(raw.into_frame(1, 1), Err(UnsupportedSettings));
    let mut raw = fixture();
    raw.settings.samples_per_channel = usize::MAX;
    assert_eq!(raw.into_frame(1, 1), Err(Overflow));
    let mut raw = fixture();
    raw.settings.samples_per_channel = 0;
    assert_eq!(raw.into_frame(1, 1), Err(UnsupportedSettings));
    assert!(fixture().into_frame(1, 2).is_ok());
}
