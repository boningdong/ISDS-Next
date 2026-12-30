use isds_acquisition::*;

fn volts(frame: &Frame, channel: usize) -> &[f64] {
    let Samples::Volts(values) = &frame.channels()[channel].samples else {
        panic!("expected volts")
    };
    values
}

#[test]
fn exact_pwm_and_independent_rc_recurrence_at_all_rates() {
    for mhz in [1usize, 4, 8, 16, 48] {
        let period = 400 * mhz;
        let high = 160 * mhz;
        let mut sim = Simulator::new(9);
        let settings = Settings {
            rate_hz: mhz as u32 * 1_000_000,
            samples_per_channel: 2 * period,
        };
        sim.start(settings).unwrap();
        let frame = sim.pull().unwrap();
        assert_eq!(frame.metadata().applied, Some(settings));
        let pwm = volts(&frame, 0);
        let rc = volts(&frame, 1);
        let transitions = pwm.windows(2).filter(|p| p[0] != p[1]).count();
        let highs = pwm.iter().filter(|&&v| v == 3.3).count();
        assert_eq!((transitions, highs), (3, 2 * high));
        assert_eq!(&pwm[high - 1..=high], &[3.3, 0.]);
        assert_eq!(&pwm[period - 1..=period], &[0., 3.3]);
        let decay = (-1.0 / (135.0 * mhz as f64)).exp();
        let mut v = 0.0;
        let mut max_error = 0.0_f64;
        for i in 0..22 * period {
            let input = if i % period < high { 3.3 } else { 0. };
            if i >= 20 * period {
                let j = i - 20 * period;
                assert_eq!(pwm[j], input);
                max_error = max_error.max((rc[j] - v).abs());
            }
            v = input + (v - input) * decay;
        }
        let trough = rc.iter().copied().reduce(f64::min).unwrap();
        let peak = rc.iter().copied().reduce(f64::max).unwrap();
        println!(
            "{mhz} MSa/s phase=0 n={} highs={highs} edges={transitions} min={trough} max={peak} V max_error={max_error:e} V tolerance=1e-9 V",
            pwm.len()
        );
        assert!(max_error < 1e-9);
        assert!((trough - 0.40834482114).abs() < 1e-9);
        assert!((peak - 2.41605118602).abs() < 1e-9);
        // A one-bit difference can turn an exact trigger touch into a crossing.
        let expected_peak = 3.3 * (1. - (-160_f64 / 135.).exp()) / (1. - (-400_f64 / 135.).exp());
        assert_eq!(rc[high], expected_peak);
        assert_eq!(rc[0], expected_peak * (-240_f64 / 135.).exp());

        let mut split = Simulator::new(10);
        split
            .start(Settings {
                samples_per_channel: period - 3,
                ..settings
            })
            .unwrap();
        let first = split.pull().unwrap();
        split
            .configure(Settings {
                samples_per_channel: period + 3,
                ..settings
            })
            .unwrap();
        let second = split.pull().unwrap();
        for ch in 0..2 {
            assert_eq!(volts(&first, ch), &volts(&frame, ch)[..period - 3]);
            assert_eq!(volts(&second, ch), &volts(&frame, ch)[period - 3..]);
        }
    }
}
