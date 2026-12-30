mod common;
use common::*;
use isds_acquisition::*;
use isds_analysis::{AnalysisError::*, Operation::*, *};

const LEFT: Input = Input {
    channel: 3,
    clipping: Clipping::Clear,
};
const RIGHT: Input = Input {
    channel: 9,
    clipping: Clipping::Unknown,
};

fn pair(meta: Metadata, left: Vec<f64>, right: Vec<f64>) -> Frame {
    Frame::new(
        meta,
        vec![
            channel(9, Samples::Volts(right)),
            channel(3, Samples::Volts(left)),
        ],
    )
    .unwrap()
}

#[test]
fn ordered_operands_keep_units_and_source_identity() {
    let mut meta = metadata(5);
    meta.requested.rate_hz = 4_000_000;
    let frame = pair(
        meta,
        vec![99., 2., -3., 0., 99.],
        vec![0., 4., -2., 0.5, 0.],
    );
    for (op, unit, expected) in [
        (Add, DerivedUnit::Volts, [6., -5., 0.5]),
        (Subtract, DerivedUnit::Volts, [-2., -1., -0.5]),
        (Multiply, DerivedUnit::VoltsSquared, [8., 6., 0.]),
        (Divide, DerivedUnit::Dimensionless, [0.5, 1.5, 0.]),
    ] {
        let trace = channel_math(&frame, LEFT, RIGHT, 1..4, op).unwrap();
        assert_eq!(trace.unit(), unit);
        assert_eq!(
            trace,
            DerivedTrace {
                capture: frame.metadata().id,
                left: LEFT,
                right: RIGHT,
                operation: op,
                interval: 1..4,
                rate_hz: 1_000_000,
                values: expected.to_vec()
            }
        );
    }
    assert_eq!(
        channel_math(&frame, RIGHT, LEFT, 1..4, Subtract)
            .unwrap()
            .values,
        [2., 1., 0.5]
    );
    assert_eq!(
        channel_math(&frame, RIGHT, LEFT, 1..2, Divide)
            .unwrap()
            .values,
        [2.]
    );
}

#[test]
fn invalid_selections_on_either_side_leave_frame_reusable() {
    let frame = pair(metadata(3), vec![1.; 3], vec![2.; 3]);
    for (bad, reason) in [
        (
            Input { channel: 4, ..LEFT },
            MeasurementError::MissingChannel,
        ),
        (
            Input {
                clipping: Clipping::Clipped,
                ..LEFT
            },
            MeasurementError::Clipped,
        ),
    ] {
        assert_eq!(cursor_difference(&frame, bad, 0, 2), Err(Selection(reason)));
        for (a, b) in [(bad, RIGHT), (RIGHT, bad)] {
            assert_eq!(
                channel_math(&frame, a, b, 0..3, Add),
                Err(Selection(reason))
            );
        }
    }
    for (range, reason) in [
        (1..1, MeasurementError::EmptyInterval),
        (
            std::ops::Range { start: 2, end: 1 },
            MeasurementError::ReversedInterval,
        ),
        (0..usize::MAX, MeasurementError::OutOfBounds),
    ] {
        assert_eq!(
            channel_math(&frame, LEFT, RIGHT, range, Add),
            Err(Selection(reason))
        );
    }
    assert_eq!(
        channel_math(&frame, LEFT, RIGHT, 0..3, Add).unwrap().values,
        [3.; 3]
    );
}

#[test]
fn both_operations_require_confirmed_timing_inside_the_selection() {
    let mut clock = metadata(5);
    clock.applied = None;
    let mut continuity = metadata(5);
    continuity.within = Continuity::Unknown;
    for (meta, reason) in [(clock, UnconfirmedClock), (continuity, UnknownContinuity)] {
        let frame = pair(meta, vec![1.; 5], vec![2.; 5]);
        assert_eq!(cursor_difference(&frame, LEFT, 1, 3), Err(reason));
        assert_eq!(channel_math(&frame, LEFT, RIGHT, 1..4, Add), Err(reason));
    }
    let mut meta = metadata(5);
    meta.within = Continuity::Breaks(vec![1, 4]);
    let frame = pair(meta, vec![1.; 5], vec![2.; 5]);
    for (a, b) in [(0, 3), (1, 4)] {
        let reason = Selection(MeasurementError::Gap);
        assert_eq!(cursor_difference(&frame, LEFT, b, a), Err(reason));
        assert_eq!(
            channel_math(&frame, LEFT, RIGHT, a..b + 1, Add),
            Err(reason)
        );
    }
    assert_eq!(
        cursor_difference(&frame, LEFT, 1, 3)
            .unwrap()
            .separation_seconds,
        2e-6
    );
    assert_eq!(
        channel_math(&frame, LEFT, RIGHT, 1..4, Add).unwrap().values,
        [3.; 3]
    );
}

#[test]
fn raw_channels_cannot_supply_voltages() {
    let frame = Frame::new(
        metadata(2),
        vec![
            channel(3, Samples::AdcCodes(vec![1, 2])),
            channel(9, Samples::Volts(vec![1., 2.])),
            channel(7, Samples::AdcCodes(vec![5, 6])),
        ],
    )
    .unwrap();
    let error = RawCodes { channel: 3 };
    assert_eq!(cursor_difference(&frame, LEFT, 0, 1), Err(error));
    for (a, b) in [
        (LEFT, RIGHT),
        (RIGHT, LEFT),
        (
            LEFT,
            Input {
                channel: 7,
                ..RIGHT
            },
        ),
    ] {
        assert_eq!(channel_math(&frame, a, b, 0..2, Multiply), Err(error));
    }
}

#[test]
fn first_invalid_result_reports_frame_index_and_permits_retry() {
    for zero in [0., -0.] {
        let frame = pair(metadata(4), vec![1.; 4], vec![0., 2., zero, 0.]);
        assert_eq!(
            channel_math(&frame, LEFT, RIGHT, 1..4, Divide),
            Err(DivisionByZero { index: 2 })
        );
        assert_eq!(
            channel_math(&frame, LEFT, RIGHT, 1..2, Divide)
                .unwrap()
                .values,
            [0.5]
        );
    }
    for (op, rhs) in [
        (Add, f64::MAX),
        (Subtract, -f64::MAX),
        (Multiply, 2.),
        (Divide, 0.5),
    ] {
        let frame = pair(metadata(3), vec![0., 1., f64::MAX], vec![1., 1., rhs]);
        assert_eq!(
            channel_math(&frame, LEFT, RIGHT, 1..3, op),
            Err(ArithmeticOverflow { index: 2 })
        );
        assert_eq!(
            channel_math(&frame, LEFT, RIGHT, 1..2, Add).unwrap().values,
            [2.]
        );
    }
}

#[test]
fn reducing_display_width_does_not_remove_the_source_spike() {
    let frame = pair(
        metadata(8),
        vec![0., 0., 8., 0., 0., 0., 0., 0.],
        vec![2.; 8],
    );
    let Samples::Volts(original) = &frame.channels()[1].samples else {
        unreachable!()
    };
    let observe = |width| {
        let display: Vec<_> = original
            .iter()
            .step_by(original.len() / width)
            .copied()
            .collect();
        assert_eq!(display.len(), width);
        assert_eq!(display.contains(&8.), width == 4);
        let cursor = cursor_difference(&frame, LEFT, 0, 2).unwrap();
        let trace = channel_math(&frame, LEFT, RIGHT, 0..8, Add).unwrap();
        assert_eq!(cursor.delta_volts, 8.);
        assert_eq!(trace.values, [2., 2., 10., 2., 2., 2., 2., 2.]);
        (cursor, trace)
    };
    assert_eq!(observe(2), observe(4));
}

#[test]
fn simulator_and_single_channel_frames_use_the_same_public_api() {
    let mut sim = Simulator::new(12);
    sim.start(metadata(400).requested).unwrap();
    let frame = sim.pull().unwrap();
    let pwm = Input { channel: 1, ..LEFT };
    let rc = Input {
        channel: 2,
        ..RIGHT
    };
    let cursor = cursor_difference(&frame, pwm, 159, 160).unwrap();
    assert_eq!(
        (cursor.delta_volts, cursor.separation_seconds),
        (-3.3, 1e-6)
    );
    let trace = channel_math(&frame, pwm, rc, 159..161, Multiply).unwrap();
    assert_eq!(trace.capture, cursor.capture);
    assert!(trace.values[0] > 0.);
    assert_eq!(trace.values[1], 0.);
    assert_eq!(
        cursor_difference(&volts(vec![3.3, 0.]), pwm, 0, 1)
            .unwrap()
            .delta_volts,
        cursor.delta_volts
    );
}
