use super::Event;
use crate::{Continuity, Frame, Samples};
use std::ops::Range;

#[derive(Debug, PartialEq, Eq)]
pub enum PlacementError {
    EmptyWindow,
    InvalidPercent,
    UnmatchedEvent,
    UnknownContinuity,
}

#[derive(Clone, Copy, Debug)]
pub struct Position {
    pub percent: u8,
}

impl Default for Position {
    fn default() -> Self {
        Self { percent: 50 }
    }
}

/// All channels use the same source interval and destination slots.
#[derive(Debug)]
pub struct Window<'a> {
    frame: &'a Frame,
    zero: usize,
    source: Range<usize>,
    offset: usize,
}

impl Window<'_> {
    pub fn samples(&self) -> Range<usize> {
        self.source.clone()
    }

    pub fn slots(&self) -> Range<usize> {
        self.offset..self.offset + self.source.len()
    }

    pub fn zero_slot(&self) -> usize {
        self.offset + (self.zero - self.source.start)
    }

    /// Signed sample intervals and samples per second for a visible source index.
    pub fn relative_seconds(&self, index: usize) -> Option<(i128, u32)> {
        if !self.source.contains(&index) {
            return None;
        }
        let (intervals, rate) = self
            .frame
            .elapsed_seconds(index.min(self.zero), index.max(self.zero))?;
        let signed = if index < self.zero {
            -(intervals as i128)
        } else {
            intervals as i128
        };
        Some((signed, rate))
    }
}

impl Position {
    /// Place the confirming sample at the nearest requested slot, rounding ties up.
    /// Slots outside the returned range stay blank, including across gaps.
    pub fn place(
        self,
        event: Event,
        frame: &Frame,
        width: usize,
    ) -> Result<Window<'_>, PlacementError> {
        if self.percent > 100 {
            return Err(PlacementError::InvalidPercent);
        }
        let last = width.checked_sub(1).ok_or(PlacementError::EmptyWindow)?;
        let slot = ((last as u128 * u128::from(self.percent) + 50) / 100) as usize;
        let meta = frame.metadata();
        let zero = event.index;
        let count = meta.applied.unwrap_or(meta.requested).samples_per_channel;
        if meta.id != event.capture
            || zero >= count
            || !frame
                .channels()
                .iter()
                .any(|c| c.id == event.config.source && matches!(c.samples, Samples::Volts(_)))
        {
            return Err(PlacementError::UnmatchedEvent);
        }

        let span = match &meta.within {
            Continuity::Unknown => return Err(PlacementError::UnknownContinuity),
            Continuity::Continuous => 0..count,
            Continuity::Breaks(breaks) => {
                let split = breaks.partition_point(|&i| i <= zero);
                let start = breaks[..split].last().copied().unwrap_or(0);
                start..breaks.get(split).copied().unwrap_or(count)
            }
        };
        let before = slot.min(zero - span.start);
        let after = (last - slot).min(span.end - zero - 1);
        Ok(Window {
            frame,
            zero,
            source: zero - before..zero + after + 1,
            offset: slot - before,
        })
    }
}
