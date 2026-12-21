mod common;
use common::*;
use isds_acquisition::*;
use isds_analysis::*;

const INPUT: Input = Input {
    channel: 1,
    clipping: Clipping::Unknown,
};

#[test]
fn absolute_time_and_signed_voltage_follow_the_applied_clock() {
    let mut meta = metadata(6);
    meta.requested.rate_hz = 5_000_000;
    let frame = Frame::new(
        meta,
        vec![channel(1, Samples::Volts(vec![3., -2., 0., 1., 2., 3.]))],
    )
    .unwrap();
    for (a, b, delta) in [(1, 5, 5.), (5, 1, -5.)] {
        let result = cursor_difference(&frame, INPUT, a, b).unwrap();
        assert_eq!(
            (
                result.capture,
                result.input,
                result.a,
                result.b,
                result.rate_hz
            ),
            (frame.metadata().id, INPUT, a, b, 1_000_000)
        );
        assert_eq!(result.delta_volts, delta);
        assert!((result.separation_seconds - 4e-6).abs() <= 1e-15);
        let Reciprocal::Hertz(hz) = result.reciprocal else {
            panic!("distinct cursors")
        };
        assert!((hz - 250_000.).abs() <= 1e-8);
    }
}

#[test]
fn equal_voltages_and_coincident_indices_have_different_timing() {
    let frame = volts(vec![2., 2.]);
    for (b, seconds, reciprocal) in [
        (0, 0., Reciprocal::Coincident),
        (1, 1e-6, Reciprocal::Hertz(1_000_000.)),
    ] {
        let result = cursor_difference(&frame, INPUT, 0, b).unwrap();
        assert_eq!(
            (
                result.delta_volts,
                result.separation_seconds,
                result.reciprocal
            ),
            (0., seconds, reciprocal)
        );
    }
}

#[test]
fn extreme_indices_and_unrepresentable_voltage_are_rejected() {
    let frame = volts(vec![-f64::MAX, f64::MAX]);
    for (a, b, reason) in [
        (usize::MAX, 0, MeasurementError::OutOfBounds),
        (0, 2, MeasurementError::OutOfBounds),
        (0, 1, MeasurementError::NumericOverflow),
    ] {
        assert_eq!(
            cursor_difference(&frame, INPUT, a, b),
            Err(AnalysisError::Selection(reason))
        );
    }
    assert_eq!(
        cursor_difference(&frame, INPUT, 1, 1).unwrap().delta_volts,
        0.
    );
}
