use super::{
    cells::*,
    display,
    input::Action,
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
        let fft = spectrum(
            &snapshot.frame,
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

pub fn draw(s: &mut Screen, v: &View, status: &str) {
    if v.indexed() {
        s.text(2, 2, TEXT, "FFT unavailable · raw ADC codes");
        s.text(
            2,
            4,
            DIM,
            "No calibrated voltage spectrum. Use Scope for code statistics.",
        );
        display::context(s, v, 2, 6);
        return;
    }
    let wide = s.w >= 108;
    let width = if wide { s.w - 36 } else { s.w };
    let table_y = s.h - if wide { 4 } else { 7 };
    let span = SPANS_KHZ[v.span];
    let color = TRACE[v.target];
    s.text(
        1,
        1,
        color,
        &format!("Spectrum · CH{}   {span} kHz span", v.target + 1),
    );
    s.text(32, 1, VIOLET, status);
    if let Some(a) = v.snapshot()
        && v.player.is_some()
    {
        s.text(
            width - 26,
            1,
            DIM,
            &format!("#{}", a.frame.metadata().id.number),
        );
    } else if let Some(a) = v.snapshot() {
        s.text(
            width - 20,
            1,
            DIM,
            &format!("Shown: {} MSa/s", a.settings.rate_hz / 1_000_000),
        );
    }
    controls(s, v, width, table_y + 3, span);
    let Some(channels) = v.spectra() else {
        s.text(2, 4, DIM, "Waiting for the first capture");
        return;
    };
    match &channels[v.target] {
        Ok(channel) => plot(s, channel, color, width, table_y - 2, span),
        Err(_) => s.text(2, 4, TEXT, "FFT unavailable for this capture"),
    }
    s.fill(0, table_y, width, PANEL);
    s.text(1, table_y, DIM, "Measurements");
    let columns = ["Fundamental", "Peak", "Harmonic 2", "Harmonic 3"];
    let stride = (width - 14) / 4;
    for (j, label) in columns.iter().enumerate() {
        s.text(14 + j * stride, table_y, DIM, label);
    }
    for (i, channel) in channels.iter().enumerate() {
        let y = table_y + 1 + i;
        s.text(1, y, TRACE[i], &format!("CH{}", i + 1));
        if let Ok(channel) = channel {
            for (j, value) in channel.values().iter().enumerate() {
                s.text(14 + j * stride, y, TEXT, value);
            }
        } else {
            s.text(14, y, DIM, "FFT unavailable")
        }
    }
}

fn controls(s: &mut Screen, v: &View, width: usize, below: usize, span: usize) {
    let wide = width < s.w;
    let (x, y) = if wide { (width + 2, 3) } else { (1, below) };
    for row in if wide { 1..s.h - 1 } else { below..s.h - 1 } {
        s.fill(
            if wide { width } else { 0 },
            row,
            if wide { 36 } else { s.w },
            PANEL,
        );
    }
    if wide {
        s.text(
            x,
            1,
            TEXT,
            if v.player.is_some() {
                "Recorded"
            } else {
                "Acquisition"
            },
        );
        s.text(x, 6, TEXT, "Channel");
        s.text(x, 11, TEXT, "Spectrum");
    }
    display::rate(s, v, x, y);
    s.text(x + 14, y, DIM, "Span");
    s.button(x + 19, y, TEXT, " − ", Action::Span(-1));
    s.text(x + 23, y, TEXT, &format!("{span} kHz"));
    s.button(x + 30, y, TEXT, " + ", Action::Span(1));
    let (cx, cy) = if wide { (x, 8) } else { (x + 39, y) };
    for (i, color) in TRACE.into_iter().enumerate() {
        let mark = if i == v.target { '▸' } else { ' ' };
        s.button(
            cx + 15 * i,
            cy,
            color,
            &format!("{mark} {} · CH{} ", i + 1, i + 1),
            Action::Target(i),
        );
    }
    let row = if wide { 13 } else { y + 1 };
    if v.player.is_some() && wide {
        display::context(s, v, x, row + 6);
    }
    if v.snapshot()
        .is_some_and(|a| a.frame.metadata().applied.is_none())
    {
        s.text(x, row, DIM, "Requested clock only · no FFT");
        return;
    }
    s.text(x, row, DIM, "Peak dBV re 1 V · DC omitted");
    if let Some(a) = v.snapshot() {
        let spacing = bin_spacing(a.settings);
        let (x, y) = if wide { (x, row + 2) } else { (x + 33, row) };
        s.text(x, y, DIM, &format!("Rectangular · {spacing} Hz/bin"));
    }
    s.text(
        x,
        if wide { row + 4 } else { row + 1 },
        DIM,
        "Clipping unverified",
    );
}

fn bin_spacing(settings: super::Settings) -> String {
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
    let (left, right, top) = (9, width - 3, 4);
    let dx = right - left;
    let dy = bottom - top;
    let grid = 0x2d4050;
    for i in 0..=8 {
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
