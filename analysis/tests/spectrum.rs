mod common;
use common::*;
use isds_acquisition::*;
use isds_analysis::*;
use std::f64::consts::TAU;

const CH1: Input = Input {
    channel: 1,
    clipping: Clipping::Clear,
};

fn analyze(values: Vec<f64>) -> Spectrum {
    let n = values.len();
    spectrum(&volts(values), CH1, 0..n).unwrap()
}

fn strongest_ac(result: &Spectrum) -> &SpectrumBin {
    result.bins[1..]
        .iter()
        .max_by(|a, b| a.peak_volts.total_cmp(&b.peak_volts))
        .unwrap()
}

#[test]
fn nominal_estimates_use_only_one_frames_requested_clock_and_respect_gaps() {
    let values: Vec<_> = (0..400)
        .map(|i| 1. + 2. * (TAU * i as f64 / 100.).sin())
        .collect();
    let mut meta = metadata(values.len());
    meta.applied = None;
    meta.within = Continuity::Unknown;
    let frame = Frame::new(
        meta.clone(),
        vec![channel(1, Samples::Volts(values.clone()))],
    )
    .unwrap();
    assert!(spectrum(&frame, CH1, 0..400).is_err());
    assert!(cursor_difference(&frame, CH1, 0, 25).is_err());
    let m = nominal_measure(&frame, 1, 0..400, Clipping::Unknown).unwrap();
    assert!(m.quality.clock_unconfirmed && m.quality.continuity_unknown);
    assert!((m.pulse.unwrap().frequency_hz - 10000.).abs() < 1e-9);
    let fft = nominal_spectrum(&frame, CH1, 0..400).unwrap();
    let peak = strongest_ac(&fft);
    assert_eq!(peak.frequency_hz, 10000.);
    assert!((peak.peak_volts - projection(&values, 4)).abs() < 1e-9);
    let cursors = nominal_cursor_difference(&frame, CH1, 25, 0).unwrap();
    assert_eq!(cursors.delta_volts, -2.);
    assert_eq!(cursors.separation_seconds, 25e-6);
    meta.within = Continuity::Breaks(vec![25]);
    let split = Frame::new(meta, vec![channel(1, Samples::Volts(values))]).unwrap();
    assert!(nominal_spectrum(&split, CH1, 0..400).is_err());
    assert!(nominal_measure(&split, 1, 0..400, Clipping::Unknown).is_err());
    assert!(nominal_cursor_difference(&split, CH1, 0, 25).is_err());
}

#[test]
fn centered_sine_and_endpoints_have_distinct_scaling() {
    let result = analyze(
        (0..400)
            .map(|i| {
                let alternating = if i % 2 == 0 { 0.5 } else { -0.5 };
                -0.25 + 2.0 * (TAU * i as f64 / 400.).sin() + alternating
            })
            .collect(),
    );
    assert_eq!(result.bins.len(), 201);
    let peak = strongest_ac(&result);
    assert_eq!(peak.index, 1);
    let mut residual = 0.0_f64;
    for (k, bin) in result.bins.iter().enumerate() {
        assert_eq!(bin.index, k);
        assert!((bin.frequency_hz - k as f64 * 2500.).abs() <= 1e-8);
        let expected = match k {
            0 => 0.25,
            1 => 2.,
            200 => 0.5,
            _ => 0.,
        };
        let error = (bin.peak_volts - expected).abs();
        assert!(error <= 1e-10);
        if expected == 0. {
            residual = residual.max(error)
        } else {
            let db = 20. * expected.log10();
            println!(
                "{bin:?} expected {expected} V {db} dBV; errors {error:e} V, {:e} dB",
                bin.peak_dbv.unwrap() - db
            );
            assert!((bin.peak_dbv.unwrap() - db).abs() <= 1e-7);
        }
    }
    println!("max residual {residual:e} V");
}

#[test]
fn silence_constant_and_two_samples() {
    for bin in analyze(vec![0.; 17]).bins {
        assert_eq!((bin.peak_volts, bin.peak_dbv), (0., None));
    }
    let constant = analyze(vec![-3.; 16]);
    assert_eq!(constant.bins[0].peak_volts, 3.);
    assert!(constant.bins[1..].iter().all(|b| b.peak_volts <= 1e-10));
    let pair = analyze(vec![3., 1.]);
    assert_eq!(pair.bins.len(), 2);
    assert_eq!(pair.bins[0].peak_volts, 2.);
    assert_eq!(pair.bins[1].frequency_hz, 500_000.);
    assert_eq!(pair.bins[1].peak_dbv, Some(0.));
}

// Project directly onto real basis functions, independently of the FFT.
fn projection(x: &[f64], k: usize) -> f64 {
    let n = x.len() as f64;
    if k == 0 {
        return x.iter().sum::<f64>().abs() / n;
    }
    if k * 2 == x.len() {
        return x
            .as_chunks::<2>()
            .0
            .iter()
            .map(|[a, b]| a - b)
            .sum::<f64>()
            .abs()
            / n;
    }
    let (mut sine, mut cosine) = (0., 0.);
    for (i, value) in x.iter().enumerate() {
        let phase = TAU * (k * i) as f64 / n;
        sine += value * phase.sin();
        cosine += value * phase.cos();
    }
    (2. * sine / n).hypot(2. * cosine / n)
}

#[test]
fn off_bin_leakage_and_highest_odd_bin_match_projections() {
    for (n, cycles, amplitude, phase, peak) in [
        (63, 7.35, 1.2, 0.3, 7),
        (100, 7.35, 1.2, 0.3, 7),
        (63, 31., 1., 0., 31),
    ] {
        let x: Vec<_> = (0..n)
            .map(|i| amplitude * (TAU * cycles * i as f64 / n as f64 + phase).cos())
            .collect();
        let result = analyze(x.clone());
        assert_eq!(result.bins.len(), n / 2 + 1);
        assert_eq!(strongest_ac(&result).index, peak);
        if peak == 7 {
            for k in [6, 8] {
                assert!(result.bins[k].peak_volts > 0.01);
            }
        }
        let (mut volts_error, mut db_error, mut hz_error) = (0_f64, 0_f64, 0_f64);
        for (k, b) in result.bins.iter().enumerate() {
            assert_eq!(b.index, k);
            let expected = projection(&x, k);
            assert!(b.peak_volts.is_finite() && b.peak_volts >= 0. && b.frequency_hz.is_finite());
            assert_eq!(b.peak_dbv.is_some(), b.peak_volts > 0.);
            assert!(b.peak_dbv.is_none_or(f64::is_finite));
            volts_error = volts_error.max((b.peak_volts - expected).abs());
            hz_error = hz_error.max((b.frequency_hz - (k * 1_000_000) as f64 / n as f64).abs());
            if expected >= 1e-6 {
                db_error = db_error.max((b.peak_dbv.unwrap() - 20. * expected.log10()).abs());
            }
        }
        println!(
            "N={n} {cycles} cycles expected k={peak} {} V observed {:?}; max errors {volts_error:e} V {db_error:e} dB {hz_error:e} Hz",
            projection(&x, peak),
            strongest_ac(&result)
        );
        assert!(volts_error <= 1e-10 && db_error <= 1e-7 && hz_error <= 1e-8);
    }
}

#[test]
fn full_resolution_selection_ignores_display_and_surroundings() {
    let input = Input {
        channel: 9,
        clipping: Clipping::Unknown,
    };
    let make = |outside, inside| {
        let mut meta = metadata(6);
        meta.requested.rate_hz = 4_000_000;
        meta.within = Continuity::Breaks(vec![1, 5]);
        Frame::new(
            meta,
            vec![
                channel(1, Samples::Volts(vec![42.; 6])),
                channel(
                    9,
                    Samples::Volts(vec![outside, 1., inside, -1., 0., outside]),
                ),
            ],
        )
        .unwrap()
    };
    let frame = make(8., 0.);
    let run = |f: &Frame| spectrum(f, input, 1..5).unwrap();
    let original = run(&frame);
    assert_eq!(original.capture, frame.metadata().id);
    assert_eq!(original.input, input);
    assert_eq!(original.interval, 1..5);
    assert_eq!(original.rate_hz, 1_000_000);
    assert_eq!(original.bins, analyze(vec![1., 0., -1., 0.]).bins);
    assert_eq!(original.bins[1].frequency_hz, 250_000.);
    let Samples::Volts(x) = &frame.channels()[1].samples else {
        panic!()
    };
    let coarse: Vec<_> = x.iter().step_by(3).copied().collect();
    let zoom = &x[2..4];
    assert_ne!(coarse, zoom);
    assert_eq!(run(&frame), original);
    assert_eq!(run(&make(-99., 0.)), original);
    assert_ne!(run(&make(8., 3.)).bins, original.bins);
    assert_eq!(frame, make(8., 0.));
    println!("{original:?}");
}

#[test]
fn simulator_pwm_has_expected_ac_peak() {
    let mut source = Simulator::new(5);
    source
        .start(Settings {
            rate_hz: 1_000_000,
            samples_per_channel: 1600,
        })
        .unwrap();
    let result = spectrum(&source.pull().unwrap(), CH1, 0..1600).unwrap();
    println!("simulator {:?}", strongest_ac(&result));
    assert_eq!(strongest_ac(&result).frequency_hz, 2500.);
}

#[test]
fn invalid_selection_and_uncertain_timing_reject_then_recover() {
    use MeasurementError::*;
    use SpectrumError::Input as Invalid;
    let frame = volts(vec![1.; 4]);
    let missing = Input { channel: 2, ..CH1 };
    let clipped = Input {
        clipping: Clipping::Clipped,
        ..CH1
    };
    for (input, range, error) in [
        (missing, 0..4, MissingChannel),
        (CH1, 1..1, EmptyInterval),
        (CH1, std::ops::Range { start: 3, end: 1 }, ReversedInterval),
        (CH1, 0..5, OutOfBounds),
        (clipped, 0..4, Clipped),
    ] {
        let observed = spectrum(&frame, input, range);
        println!("expected {error:?}, observed {observed:?}");
        assert_eq!(observed, Err(Invalid(AnalysisError::Selection(error))));
    }
    assert_eq!(spectrum(&frame, CH1, 1..2), Err(SpectrumError::TooShort));
    let raw = Frame::new(metadata(4), vec![channel(1, Samples::AdcCodes(vec![5; 4]))]).unwrap();
    assert_eq!(
        spectrum(&raw, CH1, 0..4),
        Err(Invalid(AnalysisError::RawCodes { channel: 1 }))
    );
    let mut unknown = metadata(4);
    unknown.within = Continuity::Unknown;
    let mut gap = metadata(4);
    gap.within = Continuity::Breaks(vec![2]);
    let mut unconfirmed = metadata(4);
    unconfirmed.applied = None;
    for (meta, error) in [
        (unknown, AnalysisError::UnknownContinuity),
        (gap, AnalysisError::Selection(Gap)),
        (unconfirmed, AnalysisError::UnconfirmedClock),
    ] {
        let bad = Frame::new(meta, frame.channels().to_vec()).unwrap();
        let observed = spectrum(&bad, CH1, 0..4);
        println!("expected {error:?}, observed {observed:?}");
        assert_eq!(observed, Err(Invalid(error)));
    }
    assert_eq!(spectrum(&frame, CH1, 0..4).unwrap().input, CH1);
}

#[test]
fn scaling_protects_finite_dc_and_rejects_overflowing_ac() {
    let m = f64::MAX;
    let frame = volts([m, m, -m, -m].repeat(4));
    assert_eq!(
        spectrum(&frame, CH1, 0..16),
        Err(SpectrumError::NumericOverflow)
    );
    let result = analyze(vec![m; 17]);
    assert!((result.bins[0].peak_volts / m - 1.).abs() <= 1e-12);
    assert!(
        result
            .bins
            .iter()
            .all(|b| b.peak_volts.is_finite() && b.peak_dbv.is_none_or(f64::is_finite))
    );
    let alternating = analyze([m, 0.].repeat(8));
    for k in [0, 8] {
        assert!((alternating.bins[k].peak_volts / m - 0.5).abs() <= 1e-12);
    }
}
