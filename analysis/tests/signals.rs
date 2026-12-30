mod common;
use common::volts;
use isds_acquisition::Samples;
use isds_analysis::*;

fn check(name: &str, actual: f64, expected: f64, limit: f64) {
    let error = (actual - expected).abs();
    println!("{name}: expected={expected} actual={actual} abs_error={error} limit={limit}");
    assert!(error <= limit, "{name}: {actual} vs {expected}");
}

fn reference(name: &str, samples: Vec<f64>, stats: [f64; 3], pulse: Option<[f64; 4]>) {
    println!(
        "{name}, {} samples, 1 MSa/s, continuous, ideal volts, no probe",
        samples.len()
    );
    let count = samples.len();
    let result = measure(&volts(samples), 1, 0..count, Clipping::Clear).unwrap();
    assert_eq!(result.statistics.unit, Unit::Volts);
    check("mean V", result.statistics.mean, stats[0], 1e-10);
    check("Vpp", result.statistics.peak_to_peak, stats[1], 1e-10);
    check("RMS V", result.statistics.rms, stats[2], 1e-10);
    let Some([hz, period, duty, high]) = pulse else {
        println!("DC pulse: {:?}", result.pulse);
        assert_eq!(result.pulse, Err(PulseUnavailable::Flat));
        return;
    };
    let [frequency_limit, time_limit, duty_limit] = if name == "sine" {
        [102., 1e-6, 0.016]
    } else {
        [1e-6, 1e-12, 1e-10]
    };
    let p = result.pulse.unwrap();
    check("frequency Hz", p.frequency_hz, hz, frequency_limit);
    check("period s", p.period_seconds, period, time_limit);
    check("duty fraction", p.duty, duty, duty_limit);
    check("high s", p.high_seconds, high, time_limit);
}

#[test]
fn ideal_waveforms_match_analytic_references() {
    reference("DC", vec![-2.; 100], [-2., 0., 2.], None);
    reference(
        "sine",
        (0..1000)
            .map(|i| 1. + 2. * (std::f64::consts::TAU * i as f64 / 100.).sin())
            .collect(),
        [1., 4., 3_f64.sqrt()],
        Some([10_000., 100e-6, 0.5, 50e-6]),
    );
    reference(
        "square",
        (0..400)
            .map(|i| if i % 40 < 20 { 1. } else { -1. })
            .collect(),
        [0., 2., 1.],
        Some([25_000., 40e-6, 0.5, 20e-6]),
    );
    reference(
        "PWM",
        (0..500)
            .map(|i| if i % 50 < 15 { 5. } else { 0. })
            .collect(),
        [1.5, 5., 7.5_f64.sqrt()],
        Some([20_000., 50e-6, 0.3, 15e-6]),
    );
}

#[test]
fn display_reduction_preserves_selection_and_only_complete_cycles_count() {
    // Inside the sentinels, rises at 2, 4 and 10 include equality at 1 V.
    // The two complete cycles spend 1 of 2 and 3 of 6 samples high.
    let frame = volts(vec![
        -99., 2., 0., 1., 0., 2., 2., 2., 0., 0., 0., 2., 0., 99.,
    ]);
    let selected = || measure(&frame, 1, 1..13, Clipping::Clear).unwrap();
    let original = selected();
    check(
        "selected mean V",
        original.statistics.mean,
        11. / 12.,
        1e-10,
    );
    check(
        "selected RMS V",
        original.statistics.rms,
        (21_f64 / 12.).sqrt(),
        1e-10,
    );
    assert_eq!(original.statistics.peak_to_peak, 2.);
    assert_eq!(
        original.pulse.unwrap(),
        Pulse {
            frequency_hz: 250_000.,
            period_seconds: 4e-6,
            duty: 0.5,
            high_seconds: 2e-6
        }
    );
    let Samples::Volts(v) = &frame.channels()[0].samples else {
        unreachable!()
    };
    for (width, expected) in [(2, vec![2., 2.]), (6, vec![2., 1., 2., 2., 0., 2.])] {
        let peaks: Vec<_> = v[1..13]
            .chunks(12 / width)
            .map(|chunk| chunk.iter().copied().fold(f64::NEG_INFINITY, f64::max))
            .collect();
        println!("width={width} peaks={peaks:?} selection={original:?}");
        assert_eq!(peaks, expected);
        assert_eq!(selected(), original);
    }
    let subrange = measure(&frame, 1, 5..8, Clipping::Clear).unwrap();
    assert_eq!(subrange.statistics.mean, 2.);
    assert_eq!(subrange.pulse, Err(PulseUnavailable::Flat));
}

#[test]
fn duty_weights_cycles_by_duration() {
    // High for 1/2 and 1/6: aggregate 2/8, not the mean of the fractions.
    let frame = volts(vec![0., 1., 0., 1., 0., 0., 0., 0., 0., 1.]);
    let result = measure(&frame, 1, 0..10, Clipping::Clear).unwrap();
    assert_eq!(
        result.pulse.unwrap(),
        Pulse {
            frequency_hz: 250_000.,
            period_seconds: 4e-6,
            duty: 0.25,
            high_seconds: 1e-6
        }
    );
}
