mod common;
use common::*;
use isds_acquisition::*;
use isds_analysis::*;

#[test]
fn selects_channel_by_id_and_preserves_source_identity() {
    let frame = Frame::new(
        metadata(4),
        vec![
            channel(9, Samples::Volts(vec![-2.; 4])),
            channel(3, Samples::Volts(vec![5.; 4])),
        ],
    )
    .unwrap();
    for (id, expected) in [(3, 5.), (9, -2.)] {
        let m = measure(&frame, id, 1..4, Clipping::Clear).unwrap();
        assert_eq!(
            (m.capture, m.channel, m.interval),
            (frame.metadata().id, id, 1..4)
        );
        assert_eq!(m.statistics.mean, expected);
    }
    let mut sim = Simulator::new(12);
    sim.start(metadata(1200).requested).unwrap();
    let frame = sim.pull().unwrap();
    let pwm = measure(&frame, 1, 0..1200, Clipping::Unknown).unwrap();
    let rc = measure(&frame, 2, 0..1200, Clipping::Unknown).unwrap();
    assert_eq!(pwm.statistics.peak_to_peak, 3.3);
    assert!((1.0..3.3).contains(&rc.statistics.peak_to_peak));
    assert_eq!(pwm.capture, rc.capture);
    assert_eq!(rc.statistics.unit, Unit::Volts);
}

#[test]
fn missing_and_nonfinite_samples_fail_at_frame_boundary() {
    for (values, error) in [
        (vec![1.], FrameError::LengthMismatch),
        (vec![0., f64::NAN], FrameError::NonfiniteVoltage),
    ] {
        assert_eq!(
            Frame::new(metadata(2), vec![channel(1, Samples::Volts(values))]),
            Err(error)
        );
    }
}

#[test]
fn rejects_invalid_selections_and_clipping_without_affecting_reuse() {
    use MeasurementError::*;
    let frame = volts(vec![0., 1., 2.]);
    for (id, range, reason) in [
        (2, 0..3, MissingChannel),
        (1, 1..1, EmptyInterval),
        (1, std::ops::Range { start: 2, end: 1 }, ReversedInterval),
        (1, 0..usize::MAX, OutOfBounds),
    ] {
        assert_eq!(measure(&frame, id, range, Clipping::Unknown), Err(reason));
    }
    assert_eq!(measure(&frame, 1, 0..3, Clipping::Clipped), Err(Clipped));
    let m = measure(&frame, 1, 0..3, Clipping::Unknown).unwrap();
    assert_eq!(m.quality.clipping, Clipping::Unknown);
    assert_eq!(m.statistics.mean, 1.);
}

#[test]
fn only_breaks_strictly_inside_the_interval_block_statistics() {
    let mut meta = metadata(8);
    meta.within = Continuity::Breaks(vec![1, 7]);
    let frame = Frame::new(
        meta,
        vec![channel(
            1,
            Samples::Volts(vec![0., 0., 1., 0., 1., 0., 1., 0.]),
        )],
    )
    .unwrap();
    for range in [0..7, 1..8] {
        assert_eq!(
            measure(&frame, 1, range, Clipping::Clear),
            Err(MeasurementError::Gap)
        );
    }
    let m = measure(&frame, 1, 1..7, Clipping::Clear).unwrap();
    assert_eq!(m.statistics.mean, 0.5);
    assert_eq!(m.pulse.unwrap().frequency_hz, 500_000.);
    assert!(!m.quality.continuity_unknown);
}

#[test]
fn raw_statistics_preserve_codes_and_independent_quality_flags() {
    let mut meta = metadata(4);
    meta.within = Continuity::Unknown;
    meta.applied = None;
    let frame = Frame::new(
        meta,
        vec![channel(1, Samples::AdcCodes(vec![0, 3, 4, 255]))],
    )
    .unwrap();
    let m = measure(&frame, 1, 1..3, Clipping::Unknown).unwrap();
    assert_eq!(m.pulse, Err(PulseUnavailable::RawCodes));
    assert_eq!(
        m.quality,
        Quality {
            clipping: Clipping::Unknown,
            rail_hit: false,
            continuity_unknown: true,
            clock_unconfirmed: true
        }
    );
    assert_eq!(
        m.statistics,
        Statistics {
            unit: Unit::AdcCodes,
            mean: 3.5,
            peak_to_peak: 1.,
            rms: 12.5_f64.sqrt()
        }
    );
    for range in [0..2, 2..4] {
        assert!(
            measure(&frame, 1, range, Clipping::Unknown)
                .unwrap()
                .quality
                .rail_hit
        );
    }
}

#[test]
fn only_confirmed_continuous_voltage_samples_support_timing() {
    let mut meta = metadata(4);
    meta.requested.rate_hz = 5_000_000;
    let pulse = |meta, samples| {
        let frame = Frame::new(meta, vec![channel(1, samples)]).unwrap();
        measure(&frame, 1, 0..4, Clipping::Unknown).unwrap().pulse
    };
    let values = Samples::Volts(vec![0., 1., 0., 1.]);
    assert_eq!(
        pulse(meta.clone(), values.clone()).unwrap().frequency_hz,
        500_000.
    );
    assert_eq!(
        pulse(meta.clone(), Samples::AdcCodes(vec![1, 2, 1, 2])),
        Err(PulseUnavailable::RawCodes)
    );
    meta.within = Continuity::Unknown;
    assert_eq!(
        pulse(meta.clone(), values.clone()),
        Err(PulseUnavailable::UnknownContinuity)
    );
    meta.within = Continuity::Continuous;
    meta.applied = None;
    assert_eq!(pulse(meta, values), Err(PulseUnavailable::UnconfirmedClock));
}

#[test]
fn distinguishes_one_sample_constant_and_unfinished_cycle() {
    let frame = volts(vec![0., 0., 1., 0.]);
    for (end, reason) in [
        (1, PulseUnavailable::InsufficientSamples),
        (2, PulseUnavailable::Flat),
        (4, PulseUnavailable::InsufficientEdges),
    ] {
        let m = measure(&frame, 1, 0..end, Clipping::Clear).unwrap();
        assert_eq!(m.pulse, Err(reason));
        assert_eq!(m.statistics.mean, if end == 4 { 0.25 } else { 0. });
    }
}

#[test]
fn large_finite_rms_survives_but_unrepresentable_span_fails() {
    let frame = volts(vec![-f64::MAX, 0., f64::MAX]);
    let m = measure(&frame, 1, 1..3, Clipping::Clear).unwrap();
    assert!((m.statistics.rms / f64::MAX - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-15);
    assert_eq!(
        measure(&frame, 1, 0..3, Clipping::Clear),
        Err(MeasurementError::NumericOverflow)
    );
}
