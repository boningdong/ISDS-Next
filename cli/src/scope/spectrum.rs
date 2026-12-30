use super::{
    cells::*,
    display,
    style::{DIVIDER, MEASUREMENT_LABEL, Section},
    view::{SPANS_KHZ, Snapshot, View},
};
use isds_analysis::{Input, Spectrum, SpectrumBin, SpectrumError, spectrum};

pub struct Channel {
    fft: Spectrum,
    fundamental: Option<f64>,
    indices: [Option<usize>; 3],
}
pub type Channels = [Result<Channel, SpectrumError>; 2];

pub fn analyze(snapshot: &Snapshot) -> Channels {
    std::array::from_fn(|i| {
        let transform = if snapshot.estimated() {
            isds_analysis::nominal_spectrum
        } else {
            spectrum
        };
        let fft = transform(
            snapshot.signal(),
            Input {
                channel: i as u8 + 1,
                clipping: isds_analysis::Clipping::Unknown,
            },
            0..snapshot.settings.samples_per_channel,
        )?;
        let fundamental = snapshot.readings[i]
            .as_ref()
            .and_then(|r| r.pulse.ok())
            .map(|p| p.frequency_hz);
        let indices = harmonics(fundamental, fft.rate_hz, fft.interval.len());
        Ok(Channel {
            fft,
            fundamental,
            indices,
        })
    })
}

fn harmonics(frequency: Option<f64>, rate: u32, n: usize) -> [Option<usize>; 3] {
    let mut previous = 0;
    [1., 2., 3.].map(|order| {
        let hz = frequency? * order;
        if hz > f64::from(rate) / 2. {
            return None;
        }
        let index = (hz * n as f64 / f64::from(rate)).round() as usize;
        // For odd N, rounding a Nyquist tie up exceeds the last one-sided bin.
        if index <= previous || index > n / 2 {
            return None;
        }
        previous = index;
        Some(index)
    })
}

impl Channel {
    fn values(&self) -> [String; 4] {
        let mut result = std::array::from_fn(|_| "—".to_owned());
        if let Some(hz) = self.fundamental {
            result[0] = format!("{:.2} kHz", hz / 1000.);
        }
        for (field, index) in result[1..].iter_mut().zip(self.indices) {
            if let Some(db) = index.and_then(|i| self.fft.bins.get(i)?.peak_dbv) {
                *field = format!("{db:.1} dBV");
            }
        }
        result
    }

    fn visible(&self, span_hz: f64) -> impl Iterator<Item = (&SpectrumBin, f64)> {
        self.fft
            .bins
            .iter()
            .skip(1)
            .take_while(move |b| b.frequency_hz <= span_hz)
            .filter_map(|b| b.peak_dbv.filter(|db| *db >= -70.).map(|db| (b, db)))
    }
}

pub fn draw(s: &mut Screen, v: &View, width: usize, height: usize) {
    let mut chart = Screen::new(((width - 4) as u16, (height - 2) as u16));
    let span = SPANS_KHZ[v.span];
    let color = TRACE[v.target];
    s.frame(
        Some(Section::Spectrum),
        [0, 1, width, height],
        "Spectrum",
        TEXT,
        false,
    );
    let Some(snap) = v.snapshot() else {
        s.text(2, 3, DIM, "Waiting for the first capture");
        return;
    };
    if v.indexed() {
        s.text(2, 3, TEXT, "FFT unavailable · raw ADC codes");
        display::context(s, v, 2, 5);
        return;
    }
    let Some(channels) = v.spectra() else {
        return;
    };
    if v.adjustable() && snap.settings != v.settings {
        chart.text(
            width - 22,
            0,
            DIM,
            &format!("Shown: {} MSa/s", snap.settings.rate_hz / 1_000_000),
        );
    }
    match &channels[v.target] {
        Ok(channel) => plot(&mut chart, channel, color, width - 4, height - 8, span),
        Err(_) => chart.text(0, 1, TEXT, "FFT unavailable for this capture"),
    }
    let y = height - 5;
    chart.text(0, y - 1, DIVIDER, &"─".repeat(width - 4));
    let stride = (width - 12) / 4;
    for (j, label) in ["Channel", "Fundamental", "Peak", "Harmonic 2", "Harmonic 3"]
        .into_iter()
        .enumerate()
    {
        let x = if j == 0 { 0 } else { 9 + (j - 1) * stride };
        chart.text(x, y, MEASUREMENT_LABEL, label);
        for (i, channel) in channels.iter().enumerate() {
            if j == 0 {
                chart.text(x, y + 1 + i, TRACE[i], if i == 0 { "CH1" } else { "CH2" });
            } else {
                chart.text(
                    x,
                    y + 1 + i,
                    TEXT,
                    &channel
                        .as_ref()
                        .map_or_else(|_| "—".into(), |c| c.values()[j - 1].clone()),
                );
            }
        }
    }
    s.inset(2, 2, chart);
}

pub(super) fn bin_spacing(settings: super::Settings) -> String {
    let hz = settings.rate_hz as f64 / settings.samples_per_channel as f64;
    // The sidebar has 12 cells between the window name and the unit.
    let fixed = format!("{hz:.5}");
    let value = fixed.trim_end_matches('0').trim_end_matches('.');
    if value.len() <= 12 {
        value.to_owned()
    } else {
        format!("{hz:.7e}")
    }
}

fn plot(s: &mut Screen, channel: &Channel, color: Ink, width: usize, bottom: usize, span: usize) {
    let (left, right, top) = (9, width - 3, 3);
    let dx = right - left;
    let dy = bottom - top;
    let grid = 0x2d4050;
    for i in (0..=8).step_by(if dy < 8 { 2 } else { 1 }) {
        let y = top + (dy * i + 4) / 8;
        s.text(0, y, DIM, &format!("{:>3} dBV", 10 - 10 * i as i32));
        for x in left..=right {
            s.put(x, y, grid, '─')
        }
    }
    for i in 0..=10 {
        let x = left + (dx * i + 5) / 10;
        for y in top..=bottom {
            s.put(x, y, grid, '┊')
        }
        if i % 2 == 0 {
            let label = format!("{} kHz", span * i / 10);
            s.text(
                (x - label.len() / 2).clamp(left, right + 1 - label.len()),
                bottom + 1,
                DIM,
                &label,
            );
        }
    }
    let span_hz = span as f64 * 1000.;
    let column =
        |bin: &SpectrumBin| left + (bin.frequency_hz / span_hz * dx as f64).round() as usize;
    let mut strongest: Option<&SpectrumBin> = None;
    let mut reference = None;
    // Stems share a baseline, so overpainting the same column preserves its maximum.
    for (bin, db) in channel.visible(span_hz) {
        let x = column(bin);
        let y = top + ((10. - db).max(0.) / 80. * dy as f64).round() as usize;
        for row in y..=bottom {
            s.put(x, row, color, '┃')
        }
        if Some(bin.index) == channel.indices[0] {
            reference = Some(bin)
        }
        if strongest.is_none_or(|b| b.peak_volts < bin.peak_volts) {
            strongest = Some(bin)
        }
    }
    if let Some(bin) = reference.or(strongest) {
        let kind = if reference.is_some() { "F0" } else { "Peak" };
        let label = format!("{kind} {:.3} kHz", bin.frequency_hz / 1000.);
        let x = column(bin);
        s.text(
            (x - label.len() / 2).clamp(left, right + 1 - label.len()),
            top - 2,
            color,
            &label,
        );
        s.put(x, top - 1, color, '▼');
    } else {
        s.text(left, top - 2, DIM, "No visible AC peak");
    }
}

#[cfg(test)]
mod tests;
