use super::{Invalid, Level, UnitScale};

/// A diagnostic choice alone establishes neither coverage nor applied settings.
#[derive(Debug, PartialEq)]
pub(super) struct Selection {
    pub(super) coarse: usize,
    pub(super) level: usize,
    pub(super) coarse_word: u16,
    pub(super) fine_word: u16,
    pub(super) coarse_fallback: bool,
    pub(super) fine_fallback: bool,
}

impl UnitScale {
    pub(super) fn select(
        &self,
        channel: usize,
        min_mv: i32,
        max_mv: i32,
        divisor: i32,
    ) -> Result<Selection, Invalid> {
        let levels = self.channels.get(channel).ok_or(Invalid::Channel)?;
        if min_mv >= max_mv {
            return Err(Invalid::Bounds);
        }
        if !matches!(divisor, 1 | 10) {
            return Err(Invalid::Divisor);
        }
        let peak_mv = i64::from(min_mv).abs().max(i64::from(max_mv).abs());
        // Synthetic policy in connector mV, checked before any rounding.
        if peak_mv > 5000 * i64::from(divisor) {
            return Err(Invalid::ConnectorPeak);
        }
        let peak_v = peak_mv as f64 / 1000.0 / f64::from(divisor);
        Ok(self.diagnose(levels, peak_v))
    }

    // Positive connector peak in volts. Keep the binary64 operation order at ties.
    fn diagnose(&self, levels: &[Level; 4], peak_v: f64) -> Selection {
        let (low, high) = self.endpoints_v();
        let first = f64::from(levels[0].fine);
        let matched_coarse = self
            .coarse
            .iter()
            .position(|&gain| high / first * f64::from(gain) * 0.8 >= peak_v);
        let coarse = matched_coarse.unwrap_or(self.coarse.len() - 1);
        let coarse_word = self.coarse[coarse];
        let limit = (high - low) / 2.0 / (peak_v / (f64::from(coarse_word) / 100.0));
        let matched_level = levels
            .iter()
            .rposition(|l| f64::from(l.fine) / 100.0 <= limit);
        let level = matched_level.unwrap_or(0);
        Selection {
            coarse,
            level,
            coarse_word,
            fine_word: levels[level].fine,
            coarse_fallback: matched_coarse.is_none(),
            fine_fallback: matched_level.is_none(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::offline::tests::descriptor;

    #[test]
    fn all_integer_peaks_match_independent_intervals_and_fallback_reasons() {
        let scale = UnitScale::decode(&descriptor()).unwrap();
        // First integer mV in each interval from 110*m <= 400*G and m*D <= 500*G.
        let starts = [
            [1, 100, 251, 501, 964, 1251, 2502],
            [1, 102, 255, 510, 964, 1276, 2551],
        ];
        let stages = [(0, 3), (0, 2), (0, 1), (0, 0), (1, 2), (1, 1), (1, 0)];
        let fines = [[110, 265, 530, 1326], [110, 260, 520, 1300]];
        for channel in 0..2 {
            let mut previous = None;
            for mv in 1..=7000 {
                let index = starts[channel].partition_point(|&start| start <= mv) - 1;
                let (coarse, level) = stages[index];
                let choice = scale.diagnose(&scale.channels[channel], f64::from(mv) / 1000.0);
                assert_eq!(
                    choice,
                    Selection {
                        coarse,
                        level,
                        coarse_word: [265, 1326][coarse],
                        fine_word: fines[channel][level],
                        coarse_fallback: mv >= 4822,
                        fine_fallback: mv >= 6028,
                    },
                    "channel {channel}, {mv} mV"
                );
                if previous.as_ref() != Some(&choice) {
                    println!("channel {channel} from {mv} mV: {choice:?}");
                }
                let request = scale.select(channel, -mv, mv, 1);
                if mv <= 5000 {
                    assert_eq!(request.as_ref(), Ok(&choice));
                } else {
                    assert_eq!(request, Err(Invalid::ConnectorPeak));
                }
                previous = Some(choice);
            }
        }
    }

    #[test]
    fn selector_accepts_coarse_equality_and_uses_descriptor_order() {
        let mut variant = UnitScale::decode(&descriptor()).unwrap();
        // Selector-only variant outside the decoder's supported preset.
        variant.coarse[0] = 250;
        for channel in 0..2 {
            variant.channels[channel][0].fine = 125;
            for (mv, expected) in [(799, (0, 0)), (800, (0, 0)), (801, (1, 2))] {
                let s = variant.select(channel, -mv, mv, 1).unwrap();
                assert_eq!((s.coarse, s.level), expected);
            }
        }
        let mut bytes = descriptor();
        bytes[80..120].rotate_left(20);
        let reordered = UnitScale::decode(&bytes).unwrap();
        let s = reordered.select(0, -500, 500, 1).unwrap();
        assert_eq!((s.coarse, s.level, s.fine_word), (1, 3, 1326));
        let s = reordered.select(0, -1000, 1000, 1).unwrap();
        assert_eq!((s.coarse, s.level, s.fine_word), (1, 2, 530));
        let s = reordered.select(0, -300, 300, 1).unwrap();
        assert_eq!((s.coarse, s.level, s.fine_word), (0, 1, 110));
    }

    #[test]
    fn larger_magnitude_and_exact_connector_limit_control_eligibility() {
        let scale = UnitScale::decode(&descriptor()).unwrap();
        for channel in 0..2 {
            let s = scale.select(channel, -1000, 100, 1).unwrap();
            assert_eq!((s.coarse, s.level), (1, 2));
            assert_eq!(scale.select(channel, -100, 1000, 1), Ok(s));
            assert_eq!(
                scale.select(channel, -5000, 5000, 10),
                scale.select(channel, -500, 500, 1)
            );
            for (divisor, limit) in [(1, 5000), (10, 50000)] {
                let s = scale.select(channel, -limit, limit, divisor).unwrap();
                assert!(s.coarse_fallback && !s.fine_fallback);
                for (min, max) in [(-limit - 1, 1), (0, limit + 1), (i32::MIN, i32::MAX)] {
                    assert_eq!(
                        scale.select(channel, min, max, divisor),
                        Err(Invalid::ConnectorPeak)
                    );
                }
            }
        }
        for divisor in [-1, 0, 2, i32::MAX] {
            assert_eq!(scale.select(0, -1, 1, divisor), Err(Invalid::Divisor));
        }
        for (min, max) in [(0, 0), (1, 1), (10, -10)] {
            assert_eq!(scale.select(0, min, max, 1), Err(Invalid::Bounds));
        }
        assert_eq!(scale.select(2, -1, 1, 1), Err(Invalid::Channel));
        assert!(scale.select(0, -1, 1, 1).is_ok());
    }
}
