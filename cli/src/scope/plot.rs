use super::{
    cells::*,
    input::Action,
    view::{Layout, Snapshot, View},
};
use isds_acquisition::{Samples, trigger::Position};
use isds_analysis::{Clipping, CursorDifference, Input, Reciprocal, cursor_difference};
use std::ops::Range;

use ratatui::{buffer::Buffer, layout::Rect, widgets::Widget};

#[cfg(test)]
mod tests;

pub(super) struct Window {
    indices: Range<usize>,
    axis: TimeAxis,
    count: usize,
}

// Multiplying microseconds by Hz and a whole percentage gives units of
// 1/(1_000_000 * 100) sample intervals. Round only at the dot or cursor.
const INTERVAL: u64 = 1_000_000 * 100;

struct TimeAxis {
    zero: usize,
    span: u64,
    origin: u64,
}

impl TimeAxis {
    fn samples(zero: usize, intervals: usize, percent: u8) -> Self {
        let span = intervals as u64 * INTERVAL;
        Self {
            zero,
            span,
            origin: span / 100 * u64::from(percent),
        }
    }
    fn new(zero: usize, span_us: usize, rate_hz: u32, percent: u8) -> Self {
        let scale = span_us as u64 * u64::from(rate_hz);
        Self {
            zero,
            span: scale * 100,
            origin: scale * u64::from(percent),
        }
    }

    fn visible(&self, count: usize) -> Range<usize> {
        let before = (self.origin / INTERVAL) as usize;
        let after = ((self.span - self.origin) / INTERVAL) as usize;
        self.zero.saturating_sub(before)..(self.zero + after + 1).min(count)
    }

    fn dot(&self, index: usize, cols: usize) -> usize {
        // Visible sample times are in [0, span]. At 10 ms, u32::MAX Hz and
        // 512 columns, the scaled product remains below 2^63.
        let time = self.origin + index as u64 * INTERVAL - self.zero as u64 * INTERVAL;
        ((time * (2 * cols - 1) as u64 + self.span / 2) / self.span) as usize
    }
}

impl Window {
    fn codes(&self, view: &View, snap: &Snapshot) -> Option<(usize, usize, i16)> {
        let Samples::AdcCodes(codes) = snap.samples(view.target) else {
            return None;
        };
        let [a, b] = view.cursors.percent.map(|p| self.sample(p));
        let (a, b) = (a?, b?);
        Some((a, b, i16::from(codes[b]) - i16::from(codes[a])))
    }
    pub(super) fn code_cursors(&self, s: &mut Screen, view: &View, snap: &Snapshot, y: usize) {
        let active = ["A", "B"][view.cursors.active];
        let value = self
            .codes(view, snap)
            .map_or_else(|| "—".into(), |(a, b, d)| format!("A:{a} B:{b} Δ{d:+} ADC"));
        s.text(1, y, VIOLET, &format!("{active} {value}"));
    }
    fn sample(&self, percent: u8) -> Option<usize> {
        // The origin and each cursor independently select nearest slots, ties up.
        let nearest = |t: u64| ((t + INTERVAL / 2) / INTERVAL) as usize;
        let cursor = self.axis.span / 100 * u64::from(percent);
        let index = (self.axis.zero + nearest(cursor)).checked_sub(nearest(self.axis.origin))?;
        (index < self.count).then_some(index)
    }

    pub(super) fn difference(&self, view: &View, snap: &Snapshot) -> Option<CursorDifference> {
        let [a, b] = view.cursors.percent.map(|p| self.sample(p));
        let input = Input {
            channel: view.target as u8 + 1,
            clipping: Clipping::Unknown,
        };
        let compare = if snap.estimated() {
            isds_analysis::nominal_cursor_difference
        } else {
            cursor_difference
        };
        compare(snap.signal(), input, a?, b?).ok()
    }
}

pub(super) fn window(view: &View, snap: &Snapshot) -> Window {
    let count = snap.settings.samples_per_channel;
    let zero = snap.event.map_or(count / 2, |event| event.index);
    let axis = if snap.indexed() {
        TimeAxis::samples(zero, view.samples_per_div() * 10, view.percent)
    } else {
        TimeAxis::new(
            zero,
            view.time_us() * 10,
            snap.settings.rate_hz,
            view.percent,
        )
    };
    let mut indices = axis.visible(count);
    if let Some(event) = snap.event
        && !matches!(
            snap.frame.metadata().within,
            isds_acquisition::Continuity::Unknown
        )
    {
        // Also respect the detector's source window. Its rounded edge slots
        // can extend beyond the exact time span at fractional positions.
        let intervals = (axis.span / INTERVAL) as usize;
        let window = Position {
            percent: view.percent,
        }
        .place(event, snap.signal(), intervals + 1)
        .expect("validated continuous frame and event");
        let source = window.samples();
        indices.start = indices.start.max(source.start);
        indices.end = indices.end.min(source.end);
    }
    Window {
        indices,
        axis,
        count,
    }
}

pub fn cursor_bar(s: &mut Screen, view: &View, y: usize, difference: Option<CursorDifference>) {
    let active = ["A", "B"][view.cursors.active];
    let value = match difference {
        Some(d) => {
            let reciprocal = match d.reciprocal {
                Reciprocal::Hertz(hz) => format!("{:.3} kHz", hz / 1000.),
                Reciprocal::Coincident => "—".to_owned(),
            };
            format!("{:.0} µs   1/Δt {reciprocal}", d.separation_seconds * 1e6)
        }
        None => "—   1/Δt —".to_owned(),
    };
    s.text(1, y, VIOLET, &format!("{active}  Δt {value}"));
    if view.estimated()
        && let Some(d) = difference
    {
        s.text(
            36,
            y,
            TRACE[view.target],
            &format!("CH{} ΔV {:+.2} V", view.target + 1, d.delta_volts),
        );
    } else if view.player.is_none() {
        s.text(36, y, DIM, "Tab switch  Shift ←→ move");
    }
}

const OVERLAP: Ink = 0xfff4ed;

pub(super) fn overview(s: &mut Screen, view: &View, area: Rect) {
    let [x, y, w, h] = [area.x, area.y, area.width, area.height].map(usize::from);
    let Some(snap) = view.snapshot() else {
        s.text(x + 2, y + 2, DIM, "Waiting for the first capture");
        return;
    };
    let Window { indices, count, .. } = window(view, snap);
    let duration = count as f64 * 1000.0 / f64::from(snap.settings.rate_hz);
    let label = if snap.indexed() {
        format!(" {count} Sa ")
    } else if duration < 1.0 {
        format!(" {:.1} µs ", duration * 1000.)
    } else {
        format!(" {duration} ms ")
    };
    s.text(x + w - 2 - label.chars().count(), y, DIM, &label);
    let cols = w - 4;
    let left = x + 2;
    let top = y + h - 3;
    let axis = TimeAxis {
        zero: 0,
        origin: 0,
        span: count.saturating_sub(1).max(1) as u64 * INTERVAL,
    };
    // Map the same inclusive endpoint samples used by the detail traces.
    let edge = |index: usize| (index * cols + count / 2) / count;
    let start = edge(indices.start).min(cols - 1);
    let width = edge(indices.end).saturating_sub(start).max(1);
    for (i, color) in TRACE.into_iter().enumerate() {
        let row = top + i;
        let mut raster = vec![0; cols];
        let samples = snap.samples(i);
        let sample = |j: usize| match samples {
            Samples::Volts(v) => v[j],
            Samples::AdcCodes(v) => f64::from(v[j]),
        };
        let (lo, hi) = (0..count)
            .map(sample)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
                (a.min(v), b.max(v))
            });
        let mut segment = 0;
        for end in breaks(snap).iter().copied().chain([count]) {
            let fractions = (segment..end).map(|j| {
                if hi == lo {
                    0.5
                } else {
                    (hi - sample(j)) / (hi - lo)
                }
            });
            rasterize(&mut raster, fractions, segment, &axis, cols);
            segment = end;
        }
        BrailleTrace {
            raster,
            color,
            overlay: false,
        }
        .render(
            Rect::new(left as u16, row as u16, cols as u16, 1),
            &mut s.buffer,
        );
        s.fill(left + start, row, width, 0x405566);
        for c in 0..cols {
            if !(start..start + width).contains(&c) {
                s.buffer[((left + c) as u16, row as u16)].set_fg(rgb([0x99865a, 0x51868d][i]));
            }
        }
    }
}

fn breaks(snap: &Snapshot) -> &[usize] {
    match &snap.frame.metadata().within {
        isds_acquisition::Continuity::Breaks(b) => b,
        _ => &[],
    }
}
pub struct Area {
    width: usize,
    origin: usize,
    bottom: usize,
    lanes: [Range<usize>; 2],
    left: usize,

    top_rule: Option<usize>,
    time_rule: Option<usize>,
    pub split: Option<usize>,
    floating: bool,
}

impl Area {
    pub fn new(view: &View, width: usize, origin: usize, bottom: usize) -> Self {
        let mut start = origin + 1 + usize::from(view.cursors.visible);
        let mut end = bottom - 1;
        let inset = usize::from(view.layout == Layout::OnPlot);
        // Preserve two rows of Braille per lane at minimum size. On compact
        // screens the cursor letters can share the first grid row.
        let gap = 2 * usize::from(!view.overlay);
        if view.cursors.visible && end - start < 4 + gap + 2 * inset {
            start -= 1;
        }
        let room = (end - start).saturating_sub(4 + gap + 2 * inset);
        // Spend the first two spare rows on the traces before adding axis rules.
        let time_rule = (room >= 3).then_some(end - 1);
        end -= usize::from(time_rule.is_some());
        let top_rule = (view.overlay && room >= 4).then_some(start);
        start += usize::from(top_rule.is_some());
        // Reserve the label row inside each grid so even a clipped trace
        // cannot run behind its label. Keep short lanes usable on small TTYs.
        let floating = view.overlay && room >= 8;
        let label_rows = usize::from(floating);
        let mid = (start + end - gap) / 2;
        let lanes = if view.overlay {
            std::array::from_fn(|_| start + inset + label_rows..end - inset)
        } else {
            [
                start + label_rows..mid - inset,
                mid + gap + inset + label_rows..end,
            ]
        };
        Self {
            width,
            origin,
            bottom,
            lanes,
            left: 12,

            top_rule,
            time_rule,
            split: (gap == 2).then_some(mid),
            floating,
        }
    }
    fn axes(&self, s: &mut Screen, view: &View) {
        let overlay = view.overlay;
        use super::style::BORDER;
        let axis = self.left - 2;
        let top = self.top_rule.unwrap_or(if overlay {
            self.origin
        } else {
            self.lanes[0].start
        });
        let end = self.time_rule.unwrap_or(self.bottom - 1);
        for y in top..end {
            if overlay || self.lanes.iter().any(|lane| lane.contains(&y)) {
                s.put(axis, y, BORDER, '│');
            }
        }
        for (row, joint) in [(self.top_rule, '┌'), (self.time_rule, '└')] {
            if let Some(y) = row {
                s.text(axis, y, BORDER, &"─".repeat(self.width - axis - 1));
                s.put(axis, y, BORDER, joint);
            }
        }
        if !overlay {
            return;
        }
        for i in 0..2 {
            let y = if self.floating {
                self.lanes[i].start - 1
            } else {
                top
            };
            // Compact overlay has only ten columns before the time readout.
            let compact = self.top_rule.is_none() && overlay;
            let x = if compact {
                i * 5
            } else {
                self.left + 1 + i * 8
            };
            let width = if compact { 5 } else { 7 };
            Self::badge(s, view, i, x, y, width);
        }
    }
    fn badge(s: &mut Screen, view: &View, i: usize, x: usize, y: usize, width: usize) {
        let ink = TRACE[i];
        let inset = usize::from(view.appearance.title_shape.ends().is_some());
        if let Some((left, right)) = view.appearance.title_shape.ends() {
            s.put(x, y, ink, left);
            s.put(x + width - 1, y, ink, right);
        }
        let start = y * s.w + x + inset;
        for cell in &mut s.buffer.content[start..start + width - 2 * inset] {
            cell.set_bg(rgb(ink)).set_char(' ');
        }
        let label_x = x + (width - 3) / 2;
        s.text(label_x, y, BASE, if i == 0 { "CH1" } else { "CH2" });
        for cell in &mut s.buffer.content[y * s.w + label_x..y * s.w + label_x + 3] {
            cell.modifier.insert(ratatui::style::Modifier::BOLD);
        }
        s.targets.add(x, y, width, Action::Target(i));
    }
    pub fn readout_rows(&self, overlay: bool) -> [usize; 2] {
        if overlay {
            [
                self.lanes[0].start - 1 - usize::from(self.floating),
                self.lanes[0].end,
            ]
        } else {
            [
                self.lanes[0].end,
                self.lanes[1].start - 1 - usize::from(self.floating),
            ]
        }
    }
}

fn guides(s: &mut Screen, view: &View, cols: usize, area: &Area) {
    let positions = view
        .cursors
        .percent
        .map(|p| area.left + ((cols - 1) * usize::from(p) + 50) / 100);
    for (i, x) in positions.into_iter().enumerate() {
        let active = i == view.cursors.active;
        let ink = if active { TEXT } else { DIM };
        s.put(x, area.origin + 1, ink, ['A', 'B'][i]);
        for y in area.lanes[0].start..area.lanes[1].end {
            if !area.lanes.iter().any(|lane| lane.contains(&y)) {
                continue;
            }
            let cell = &mut s.buffer.content[y * s.w + x];
            if !TRACE.contains(&super::cells::ink(cell.fg))
                && cell.fg != rgb(OVERLAP)
                && cell.symbol() != "│"
            {
                cell.set_char(if active { '│' } else { '┆' })
                    .set_fg(rgb(ink));
            }
        }
    }
    if positions[0] == positions[1] {
        s.text(positions[0] - 1, area.origin + 1, TEXT, "A/B");
    }
}

pub fn draw(s: &mut Screen, view: &View, snap: &Snapshot, area: &Area) {
    let (width, bottom) = (area.width, area.bottom);
    let left = area.left;
    let cols = width - left - 5;
    let percent = usize::from(view.percent);
    let mid = left + ((cols - 1) * percent + 50) / 100;
    let span = view.time_us() * 10;
    let window = window(view, snap);
    let Window {
        ref indices,
        ref axis,
        count,
    } = window;
    let partial = if axis.origin > axis.zero as u64 * INTERVAL
        || axis.span - axis.origin > (count - 1 - axis.zero) as u64 * INTERVAL
    {
        " partial"
    } else {
        ""
    };
    let zero = if snap.event.is_some() {
        "edge"
    } else {
        "midpoint"
    };
    let label = if snap.indexed() {
        format!("{} Sa{partial}", view.samples_per_div() * 10)
    } else {
        format!("{span} µs{partial} · 0: {zero}")
    };
    let label_start = if area.top_rule.is_none() { left } else { 1 };
    let x = if mid > label.chars().count() + label_start {
        label_start
    } else {
        width - label.chars().count() - 1
    };
    {
        s.fill(x, area.origin, label.chars().count(), PANEL);
    }
    s.text(x, area.origin, DIM, &label);
    s.button(
        mid,
        area.origin,
        VIOLET,
        if snap.indexed() { "▼ mid" } else { "▼ 0 s" },
        Action::Origin {
            left,
            last: left + cols - 1,
        },
    );
    // The first label starts at its tick instead of extending into the
    // voltage gutter. Leave room for the longest time span at either end.
    let ticks: &[usize] = if cols < 71 {
        &[0, 3, 5, 7, 10]
    } else {
        &[0, 2, 4, 6, 8, 10]
    };
    for &n in ticks {
        let x = left + ((cols - 1) * n + 5) / 10;
        let t = (n as i32 * 10 - percent as i32) * view.time_us() as i32 / 10;
        let label = if snap.indexed() {
            let Some(index) = window.sample((n * 10) as u8) else {
                continue;
            };
            index.to_string()
        } else {
            format!("{t} µs")
        };

        let x = x - label.chars().count() / 2;
        s.text(x.max(left), bottom - 1, DIM, &label);
    }
    let divisions = view.divisions();
    let source = if !view.adjustable() {
        view.target
    } else {
        usize::from(view.config.source - 1)
    };
    for (i, color) in TRACE.into_iter().enumerate() {
        if view.overlay && i != source {
            continue;
        }
        let lane = &view.lanes[i];
        let top = area.lanes[i].start;
        let height = area.lanes[i].len();
        for row in 0..height {
            for n in 0..=10 {
                let col = left + ((cols - 1) * n + 5) / 10;
                s.put(col, top + row, GRID, '┊');
            }
        }
        for n in 0..=divisions {
            let row = top + ((height - 1) * n + divisions / 2) / divisions;
            let volts = lane.voltage(n as f64 / divisions as f64, divisions);
            for x in left..left + cols {
                s.put(x, row, GRID, '·');
            }
            if height > divisions || n % 2 == 0 {
                if view.raw(i) {
                    let code = 127.5
                        + (0.5 - n as f64 / divisions as f64 - lane.position() / divisions as f64)
                            * 255.;
                    s.text(0, row, color, &format!("{code:>5.0} ADC"));
                } else {
                    s.text(0, row, color, &format!("{volts:>7.2} V"));
                }
            }
        }
        for row in top..top + height {
            s.put(mid, row, VIOLET, '┊');
        }
        if view.adjustable() && i + 1 == usize::from(view.config.source) {
            let last = (height * 4 - 1) as f64;
            let level = lane.fraction(view.config.level_v, divisions) * last;
            let row = top + level.clamp(0., last) as usize / 4;
            let direction = if level < 0. {
                Some('↑')
            } else if level > last {
                Some('↓')
            } else {
                view.appearance.trigger_line.draw(s, left, row, cols);
                None
            };
            let drag = Action::Voltage {
                top,
                last: top + height - 1,
            };
            view.appearance
                .level_marker
                .draw(s, row, view.config.level_v, direction, drag);
        }
    }
    for (i, color) in TRACE.into_iter().enumerate() {
        let top = area.lanes[i].start;
        let height = area.lanes[i].len();
        let lane = &view.lanes[i];
        let samples = snap.samples(i);
        let mut raster = vec![0; cols * height];
        let breaks = breaks(snap);
        let mut start = indices.start;
        for end in breaks
            .iter()
            .copied()
            .filter(|e| indices.contains(e))
            .chain([indices.end])
        {
            let fractions = (start..end).map(|j| match samples {
                Samples::Volts(values) => lane.fraction(values[j], divisions),
                Samples::AdcCodes(codes) => {
                    1. - f64::from(codes[j]) / 255. - lane.position() / divisions as f64
                }
            });
            rasterize(&mut raster, fractions, start, axis, cols);
            start = end;
        }
        BrailleTrace {
            raster,
            color,
            overlay: view.overlay && i == 1,
        }
        .render(
            Rect::new(left as u16, top as u16, cols as u16, height as u16),
            &mut s.buffer,
        );
    }
    if view.cursors.visible {
        guides(s, view, cols, area);
    }
    {
        area.axes(s, view);
        if let Some(y) = area.time_rule {
            for &n in ticks {
                s.put(
                    left + ((cols - 1) * n + 5) / 10,
                    y,
                    super::style::BORDER,
                    '┬',
                );
            }
        }
    }
}

// Braille has two columns of four dots. Draw every sample, joining adjacent
// values vertically so even a one-sample excursion survives column reduction.
struct BrailleTrace {
    raster: Vec<u8>,
    color: Ink,
    overlay: bool,
}

impl Widget for BrailleTrace {
    fn render(self, area: Rect, buf: &mut Buffer) {
        for (pos, dots) in area.positions().zip(self.raster) {
            if dots == 0 {
                continue;
            }
            let Some(cell) = buf.cell_mut(pos) else {
                continue;
            };
            // A terminal cell has one foreground. Keep both sets of Braille dots.
            let (dots, color) = if self.overlay && cell.fg == rgb(TRACE[0]) {
                (dots | cell.symbol().chars().next().unwrap() as u8, OVERLAP)
            } else {
                (dots, self.color)
            };
            cell.set_char(char::from_u32(0x2800 + u32::from(dots)).unwrap())
                .set_fg(rgb(color));
        }
    }
}

fn rasterize(
    cells: &mut [u8],
    fractions: impl Iterator<Item = f64>,
    start: usize,
    axis: &TimeAxis,
    cols: usize,
) {
    let height = cells.len() / cols;
    let last = (height * 4 - 1) as i32;
    let mut previous = None;
    for (j, fraction) in fractions.enumerate() {
        let x = axis.dot(start + j, cols);
        let y = (fraction * f64::from(last)).round() as i32;
        let (px, py) = previous.unwrap_or((x, y));
        for col in px + 1..x {
            dot(cells, cols, col, py, last);
        }
        for row in py.min(y).max(0)..=py.max(y).min(last) {
            dot(cells, cols, x, row, last);
        }
        previous = Some((x, y));
    }
}

fn dot(cells: &mut [u8], cols: usize, x: usize, y: i32, last: i32) {
    if (0..=last).contains(&y) {
        let row = y as usize;
        cells[row / 4 * cols + x / 2] |= [[1, 2, 4, 64], [8, 16, 32, 128]][x % 2][row % 4];
    }
}

#[test]
fn a_one_sample_spike_survives_reduction_at_both_voltage_limits() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    for (key, volts) in [('_', 0.5), ('+', 5.)] {
        let mut v = View::default();
        for _ in 0..4 {
            v.key(KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE));
        }
        for intervals in [500, 10000] {
            let mut values = vec![1.5 - 2. * volts; intervals + 1];
            values[intervals / 2] = 1.5 + 2. * volts;
            let mut cells = vec![0; 610];
            let axis = TimeAxis::new(intervals / 2, intervals, 1_000_000, 50);
            rasterize(
                &mut cells,
                values.iter().map(|&n| v.lanes[0].fraction(n, 4)),
                0,
                &axis,
                61,
            );
            for row in 0..10 {
                assert_ne!(cells[row * 61 + 30], 0);
            }
            assert_eq!(cells[0], 0);
            assert_ne!(cells[9 * 61], 0);
        }
    }
}
