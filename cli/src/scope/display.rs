mod panels;
use super::{
    cells::*,
    input::{Action, decimal},
    library, plot,
    view::{Layout, Tab, View},
};
use isds_acquisition::trigger::Mode;

#[cfg(test)]
pub fn render(v: &View, size: (u16, u16), fps: Option<f64>) -> Screen {
    super::style::Style::default().render(v, size, fps, std::time::Instant::now())
}
fn source(v: &View) -> &'static str {
    if v.player.is_some() {
        "Replay"
    } else if v.device {
        "Device"
    } else {
        "Simulated"
    }
}
pub fn layout(v: &View, size: (u16, u16), fps: Option<f64>) -> Screen {
    let mut s = Screen::new(size);
    s.title_shape = v.appearance.title_shape;
    s.outlines = v.appearance.outlines.clone();
    s.nerd_icons = v.appearance.nerd_icons;
    let scope_view = s.usable() && v.tab == Tab::Scope && !v.help;
    let framed = s.usable() && !v.help && s.h >= 26;
    let tab_row = if framed {
        1 + usize::from(s.h >= 28)
    } else {
        0
    };
    if s.usable() {
        let rows = if framed {
            tab_row + 1
        } else if scope_view {
            1
        } else {
            2
        };
        s.h -= rows;
        s = body(v, s, fps, true);
        s.h += rows;
        s.buffer.content[s.w..].rotate_right(rows * s.w);
        s.targets.shift_body(rows);
        if let Some(area) = &mut s.commands {
            area.y += rows as u16;
        }
    } else {
        let usable = s.usable();
        s = body(v, s, fps, usable);
    }
    if framed {
        let w = s.w;
        s.buffer.content[..w * (tab_row + 1)].rotate_left(w);
        s.targets.move_header(tab_row);
        s.tab_row = tab_row;
        s.frame(
            Some(super::style::Section::Menu),
            [0, 0, w, tab_row + 2],
            "ISDS Next",
            TEXT,
            false,
        );
    }
    let mut footer_status = None;
    if scope_view && !v.confirming && v.palette.is_none() && v.adjustable() {
        let mut label = trigger_status(v).to_owned();
        if let Some(a) = v.snapshot()
            && (v.pending() || v.waiting || v.history_position().is_some())
        {
            let edge = if a.config.edge == isds_acquisition::trigger::Edge::Rising {
                '↑'
            } else {
                '↓'
            };
            label += &format!(
                "  Shown: {} MSa/s CH{}{edge} {:.2} V",
                a.settings.rate_hz / 1_000_000,
                a.config.source,
                a.config.level_v
            );
        }
        if s.h < 34 || label.contains("Shown:") {
            let row = if framed { tab_row + 1 } else { 1 };
            let width = label.chars().count();
            if v.session.is_some() && s.w < width + 63 && (!framed || s.h < 28) {
                let y = if s.w >= 108 {
                    s.h - 2
                } else {
                    if v.settings_open.unwrap_or(false) && v.edit.is_none() {
                        s.h - 6
                    } else {
                        s.h - 2
                    }
                };
                if !framed {
                    let x = if y == s.h - 2 { 14 } else { 27 };
                    if x + width + 14 <= s.w {
                        s.text(x, y, DIM, &label);
                    } else if let Some((_, shown)) = label.split_once("  Shown: ") {
                        s.text(x, y, DIM, &format!("Shown: {shown}"));
                    }
                } else {
                    footer_status = Some(label);
                }
            } else {
                s.text(s.w - 2 - width, row, DIM, &label);
            }
        }
    }
    // Compact sessions call the same footer after placing role and reclaim.
    let session_footer = scope_view && !framed && v.session.is_some();
    if s.usable() && !v.help && !session_footer {
        footer(&mut s, v, footer_status.as_deref(), None);
    }
    if v.palette.is_some() || v.help || v.confirming || v.edit.is_some() {
        s.targets.retain_choices();
    }
    if let Some(state) = &v.session {
        super::status::draw(&mut s, v, state);
    }
    s
}
fn body(v: &View, mut s: Screen, fps: Option<f64>, usable: bool) -> Screen {
    if !usable {
        if s.h >= 2 {
            s.text(
                0,
                0,
                VIOLET,
                if v.player.is_some() {
                    "Replay"
                } else if v.device {
                    "Device"
                } else {
                    "Simulated"
                },
            );
        }
        if v.palette.is_some() {
            let message = if v.player.is_some() {
                "Replay"
            } else if v.library.stopping {
                "Stopping…"
            } else if v.library.recording() {
                "Recording · R Stop after Esc"
            } else {
                v.library.completion_message()
            };
            let ink = if v.library.failure.is_some() {
                library::RED
            } else {
                TEXT
            };
            s.text(
                0,
                s.h / 2,
                ink,
                &format!("{message}   Esc Close search   Resize to 80×24"),
            );
        } else if v.library.recording() {
            s.text(
                0,
                s.h / 2,
                library::RED,
                "R Stop recording   q Quit   Resize to at least 80×24",
            );
        } else {
            s.text(0, s.h / 2, TEXT, "q Quit   Resize to at least 80×24");
        }
        return s;
    }
    let (w, h) = (s.w, s.h);
    s.fill(0, 0, w, PANEL);
    s.fill(0, h - 1, w, PANEL);
    let framed = !v.help && s.buffer.area.height >= 26;
    let start = if framed { 2 } else { 1 };
    let count = v.library.saved.len();
    let title = if count == 0 || (v.player.is_some() && w < 108 && count >= 10000) {
        "Recordings".to_owned()
    } else {
        format!("Recordings {count}")
    };
    for (offset, tab, label) in [
        (0, Tab::Scope, "Scope"),
        (10, Tab::Spectrum, "Spectrum"),
        (23, Tab::Recordings, title.as_str()),
    ] {
        let x = start + offset;
        let text = format!("  {label}  ");
        if v.tab == tab {
            s.active_tab = x..x + text.len();
        }
        s.text(x, 0, TEXT, &text);
        s.targets.add(x, 0, text.len(), Action::Tab(tab));
    }
    let pad = if framed { 2 } else { 0 };
    let left = start + 28 + title.len();
    let right = if let Some(p) = &v.player {
        s.text(left, 0, VIOLET, "Replay");
        if !v.offline {
            s.button(w - pad - 18, 0, TEXT, " R Return to live ", Action::Return);
        }
        if p.snapshot.is_some() {
            let x = if v.offline {
                w - pad - 13
            } else {
                w - pad - 31
            };
            s.button(
                x,
                0,
                0x82e7bd,
                if p.transport.playing() {
                    " Space Pause"
                } else {
                    " Space Play "
                },
                Action::Play(!p.transport.playing()),
            );
        }
        w
    } else {
        library::button(&mut s, &v.library, pad)
    };
    if v.help {
        panels::help(&mut s, v);
        return s;
    }
    let has_status = s.buffer.area.height >= 34 || (v.tab == Tab::Spectrum && w >= 108);
    if v.player.is_none() {
        let mut end = right;
        if !has_status && v.tab != Tab::Recordings {
            let mut label = match v.history_position() {
                Some((i, n)) => format!(" History {i}/{n} "),
                None if v.held => " Freeze ".into(),
                None => " Live ".into(),
            };
            if left + label.len() >= right {
                label = " Held ".into();
            }
            end = right - 1 - label.len();
            s.button(
                end,
                0,
                if v.held { TRACE[0] } else { 0x82e7bd },
                &label,
                Action::Hold,
            );
        }
        let mut label = source(v).to_owned();
        if let Some(a) = v.snapshot() {
            label += &format!(" #{}", a.frame.metadata().id.number);
        }
        if let Some(fps) = fps.filter(|_| !v.held && !v.waiting && end >= left + label.len() + 11) {
            label += &format!(" {fps:.1} fps");
        }
        if end >= left + label.len() {
            s.text(left, 0, DIM, &label);
        } else if left + source(v).len() <= end {
            s.text(left, 0, DIM, source(v));
        }
    }
    if let Some(p) = &v.player
        && p.snapshot.is_none()
        && v.tab != Tab::Recordings
    {
        if let Some(error) = &p.error {
            s.text(
                2,
                3,
                library::RED,
                &format!("Replay failed: {}", error.code),
            );
            s.text(2, 5, TEXT, &error.message.escape_default().to_string());
            s.text(
                2,
                7,
                TEXT,
                "Open Recordings to retry or press R to return to live.",
            );
        } else {
            s.text(2, 3, VIOLET, "Checking recording…   q Quit");
        }
    } else {
        match v.tab {
            Tab::Recordings if v.offline => {
                s.text(2, 3, TEXT, "Offline recording   V Scope");
                if let Some(p) = &v.player {
                    s.text(2, 5, VIOLET, &p.name);
                }
            }
            _ => panels::draw(&mut s, v),
        }
    }
    if let Some(palette) = &v.palette {
        palette.draw(&mut s, v.held, &v.library);
    }
    s
}

fn waveform(s: &mut Screen, v: &View, width: usize, origin: usize, bottom: usize) -> Option<usize> {
    let plot_bottom = bottom
        - usize::from(v.cursors.visible || v.player.is_some())
        - 3 * usize::from(v.layout == Layout::Top);
    let area = plot::Area::new(v, width, origin, plot_bottom);
    if let Some(snap) = v.snapshot() {
        plot::draw(s, v, snap, &area);
        if v.layout == Layout::Top {
            table(s, v, width, plot_bottom);
        } else if v.layout == Layout::OnPlot {
            for (i, y) in area.readout_rows(v.overlay).into_iter().enumerate() {
                readout(s, v, i, width, y);
            }
        }
        if v.cursors.visible {
            let window = plot::window(v, snap);
            if snap.indexed() {
                window.code_cursors(s, v, snap, bottom - 1);
            } else {
                plot::cursor_bar(s, v, bottom - 1, window.difference(v, snap));
            }
        }
        if let Some(p) = &v.player {
            let left = if v.cursors.visible { 43 } else { 8 };
            let last = width - 2;
            s.text(left - 6, bottom - 1, DIM, "Frame");
            s.button(
                left,
                bottom - 1,
                VIOLET,
                &"─".repeat(last - left + 1),
                Action::Seek { left, last },
            );
            let t = &p.transport;
            let pos = (t.shown - 1) as f64 / (t.total - 1).max(1) as f64;
            s.put(
                left + ((last - left) as f64 * pos).round() as usize,
                bottom - 1,
                TRACE[1],
                '◆',
            );
        }
    } else {
        s.text(2, origin + 1, DIM, "Waiting for the first capture");
        if v.cursors.visible && !v.indexed() {
            plot::cursor_bar(s, v, bottom - 1, None);
        }
    }
    area.split
}
fn trigger_status(v: &View) -> &'static str {
    if v.indexed() {
        "Unavailable"
    } else if v.player.is_some() {
        "Replay"
    } else if v.held && v.pending() {
        "Pending"
    } else if v.held && v.history_position().is_some() {
        "History"
    } else if v.held {
        "Frozen"
    } else if v.waiting {
        "Waiting for edge"
    } else if v.pending() || v.resuming {
        "Pending"
    } else {
        match v.snapshot() {
            Some(a) if a.first.is_some() => "Triggered",
            Some(_) => "Auto · Free run",
            None => "Armed",
        }
    }
}

pub(super) fn context(s: &mut Screen, v: &View, x: usize, y: usize) {
    let Some(snap) = v.snapshot() else { return };
    let m = snap.frame.metadata();
    s.text(x, y, TEXT, &format!("{:?} #{}", m.id.origin, m.id.number));
    let within = match m.within {
        isds_acquisition::Continuity::Breaks(_) => "gaps",
        isds_acquisition::Continuity::Unknown => "unknown",
        _ => "continuous",
    };
    s.text(
        x,
        y + 1,
        DIM,
        &format!("Before: {:?} · {within}", m.preceding),
    );
}
fn channel_target(s: &mut Screen, v: &View, x: usize) {
    s.text(
        x,
        s.h - 1,
        TRACE[v.target],
        ["1 2 CH1", "1 2 CH2"][v.target],
    );
}

fn replay_label(p: &super::playback::Player, width: usize) -> String {
    let t = &p.transport;
    let position = if p.error.is_some() {
        "Failed".into()
    } else if t.shown == 0 {
        "Checking".into()
    } else {
        format!(
            "{}/{} {}",
            t.shown,
            t.total,
            if t.playing() { "Playing" } else { "Paused" }
        )
    };
    let name: String = p
        .name
        .chars()
        .take(width.saturating_sub(position.len() + 2))
        .collect();
    format!("{name}  {position}")
}

// Row contents use terminal columns. Never draw a partial hint over a button.
struct Footer<'a> {
    screen: &'a mut Screen,
    next: usize,
    end: usize,
}

impl Footer<'_> {
    fn push(&mut self, ink: Ink, label: &str) -> bool {
        let width = ratatui::text::Span::raw(label).width();
        if self.next + width > self.end {
            return false;
        }
        self.screen.text(self.next, self.screen.h - 1, ink, label);
        self.next += width + 2;
        true
    }

    fn detail(&mut self, ink: Ink, full: &str, short: &str) {
        if !self.push(ink, full) {
            self.push(ink, short);
        }
    }
}

pub(super) fn footer(
    s: &mut Screen,
    v: &View,
    trigger: Option<&str>,
    session: Option<(usize, &str)>,
) {
    let (w, h) = (s.w, s.h);
    let start = session.map_or(1, |(x, _)| x);
    if let Some(p) = &v.player {
        let commands = if session.is_some() { w - 12 } else { w - 27 };
        let (x, end) = if session.is_some() {
            channel_target(s, v, start);
            (start + 9, commands - 1)
        } else if v.tab == Tab::Scope {
            channel_target(s, v, w - 36);
            (1, w - 38)
        } else {
            (1, w - 29)
        };
        let label = replay_label(p, end.saturating_sub(x));
        s.text(x, h - 1, VIOLET, &label);
        if v.palette.is_some() && session.is_none() {
            s.text(w - 25, h - 1, DIM, "Esc Close   Ctrl-C Quit");
        } else if v.palette.is_none() && !v.confirming {
            s.button(commands, h - 1, TEXT, ": Commands", Action::Commands);
            if session.is_none() {
                s.text(w - 15, h - 1, DIM, "? Help  q Quit");
            }
        }
        return;
    }

    // Reserve selection, shown settings and the exact Commands hit region first.
    // Space and Help repeat controls available elsewhere and can yield their space.
    let modal = v.edit.is_some() || v.palette.is_some() || v.confirming;
    let details = trigger.is_some()
        || v.notice.is_some()
        || v.preference_error.is_some()
        || v.setting.is_some()
        || v.library.failure.is_some();
    let mut x = start;
    if session.is_none() && !modal && !details {
        let action = if v.held { "Resume" } else { "Freeze" };
        s.button(x, h - 1, TEXT, &format!("Space {action}"), Action::Hold);
        x = 16;
    }
    if v.tab != Tab::Recordings {
        channel_target(s, v, x);
        x += 9;
    }
    let mut end = w - 1;
    if !modal {
        let help = session.is_none()
            && !details
            && (!v.library.recording() || v.tab == Tab::Recordings || w >= 96);
        let commands = if help { w - 28 } else { w - 12 };
        s.button(commands, h - 1, TEXT, ": Commands", Action::Commands);
        if help {
            s.text(w - 15, h - 1, DIM, "? Help  q Quit");
        }
        end = commands;
    }
    let mut row = Footer {
        screen: s,
        next: x,
        end,
    };
    if let Some(label) = trigger {
        row.push(TEXT, label);
    }
    if let Some(message) = v.notice {
        row.detail(
            TRACE[0],
            message,
            if message == "Rate draft cancelled" {
                "Rate cancelled"
            } else {
                message
            },
        );
    }
    footer_details(
        &mut row,
        v,
        session.map(|(_, accepted)| accepted),
        modal,
        details,
    );
}

fn footer_details(
    row: &mut Footer<'_>,
    v: &View,
    accepted: Option<&str>,
    modal: bool,
    details: bool,
) {
    if let Some(edit) = &v.edit
        && v.library.failure.is_none()
    {
        if decimal(edit).is_some() {
            row.detail(
                VIOLET,
                if v.level_limit() > 10. {
                    "Enter Apply   Esc Cancel   Level clamps to ±100 V"
                } else {
                    "Enter Apply   Esc Cancel   Level clamps to ±10 V"
                },
                "Enter Apply   Esc Cancel",
            );
        } else {
            row.detail(
                VIOLET,
                "Enter a decimal voltage   Backspace Delete   Esc Cancel",
                "Enter a decimal   Esc Cancel",
            );
        }
    }
    if let Some(failure) = &v.library.failure {
        let message = match failure.code {
            "recording_exists" => "File exists. R retries a new name.",
            "recording_incomplete" if failure.message.contains("pending") => {
                "Resume to apply rate before Record"
            }
            "recording_incomplete" => "No recording. See Recordings",
            _ => "Recording error. See Recordings",
        };
        row.detail(library::RED, message, "Recording error");
        if v.edit.is_some() {
            row.push(VIOLET, "Esc Cancel");
        }
    }
    if v.palette.is_some() {
        row.detail(
            DIM,
            "Type to search   Backspace Delete   Esc Close   Ctrl-C Quit",
            "Type to search   Esc Close",
        );
    }
    if modal {
        return;
    }
    if let Some(message) = v.preference_error {
        row.detail(
            TRACE[0],
            message,
            message.split(" · ").next().unwrap_or(message),
        );
    }
    if let Some(index) = v.setting.filter(|_| v.tab == Tab::Scope) {
        if index == 1 {
            let panel = v.border_target.checked_sub(1).map_or_else(
                || "All".into(),
                |i| format!("{:?}", super::style::PANELS[i]),
            );
            row.detail(
                TRACE[0],
                &format!("b Panel: {panel}   Enter Cycle   Esc Close"),
                &format!("b Panel: {panel}"),
            );
        } else {
            row.detail(
                TRACE[0],
                "↑↓ Select   Enter Cycle   ←→ Tint   Esc Close",
                "Enter Cycle  Esc Close",
            );
        }
    }
    if let Some((capture, _)) = &v.library.active {
        row.detail(
            library::RED,
            &capture.path,
            &format!("Capture {:02}", capture.number),
        );
    } else if let Some(accepted) = accepted {
        row.push(TEXT, accepted);
    } else if !details {
        shortcuts(row, v);
    }
}

fn shortcuts(row: &mut Footer<'_>, v: &View) {
    let w = row.screen.w;
    if v.tab == Tab::Recordings {
        row.push(TEXT, "↑↓ Select  Enter Replay  R Record");
    } else if v.tab == Tab::Scope && v.cursors.visible {
        row.push(TEXT, "Tab A/B  Shift ←→  Esc Hide");
    } else if v.tab == Tab::Scope && v.adjustable() && v.focus == super::view::Focus::Trigger {
        row.push(TEXT, "[] Level  e Edit  ←→ Zero");
        if w >= 108 {
            row.next = 53;
            row.push(DIM, "g Mode   s Source   t Edge");
        }
    } else if v.indexed() {
        row.push(
            TEXT,
            if v.tab == Tab::Spectrum {
                "V View"
            } else {
                "↑↓ Pos  =- Zoom  C Cursors"
            },
        );
    } else if v.tab == Tab::Spectrum {
        row.push(
            TEXT,
            if v.estimated() {
                "=− Span   V View   Fixed rate"
            } else {
                "=− Span   V View   f Rate"
            },
        );
    } else {
        row.push(TEXT, "↑↓ Pos  =- Time  +_ V/div");
        if w >= 108 {
            row.next = 54;
            row.push(VIOLET, "C Cursors  [ ] Level");
        }
    }
}

fn selectors(v: &View) -> [(&'static str, String, Action); 3] {
    [
        ("Mode", format!("{:?}", v.config.mode), Action::Mode),
        ("Source", format!("CH{}", v.config.source), Action::Source),
        ("Edge", format!("{:?}", v.config.edge), Action::Edge),
    ]
}
pub(super) fn rate(s: &mut Screen, v: &View, x: usize, y: usize) {
    if v.estimated() {
        s.text(
            x,
            y,
            DIM,
            &format!("Req {} MSa/s fixed", v.settings.rate_hz / 1_000_000),
        );
        return;
    }
    if v.indexed() {
        let hz = v
            .snapshot()
            .map_or(v.settings, |a| a.frame.metadata().requested)
            .rate_hz;
        s.text(x, y, DIM, &format!("Req {hz}Hz"));
        return;
    }
    if v.player.is_some()
        && let Some(a) = v.snapshot()
    {
        let suffix = if a.frame.metadata().applied.is_some() {
            "Hz"
        } else {
            "Hz?"
        };
        s.text(x, y, DIM, &format!("{} {suffix}", a.settings.rate_hz));
        return;
    }
    if !v.rate_available() {
        s.text(
            x,
            y,
            DIM,
            &format!("{} MSa/s lock", v.settings.rate_hz / 1_000_000),
        );
        return;
    }
    s.button(
        x,
        y,
        TEXT,
        &format!(" f {} MSa/s ", v.settings.rate_hz / 1_000_000),
        Action::Rate,
    );
}
fn origin(s: &mut Screen, v: &View, x: usize, y: usize) {
    s.button(x, y, VIOLET, " ← ", Action::Shift(-1));
    s.button(
        x + 4,
        y,
        VIOLET,
        &format!(" {:3}% ", v.percent),
        Action::Center,
    );
    s.button(x + 11, y, VIOLET, " → ", Action::Shift(1));
}
fn readings(v: &View, i: usize) -> [String; 4] {
    let Some(a) = v.snapshot() else {
        return std::array::from_fn(|_| "—".into());
    };
    let Some(measurement) = &a.readings[i] else {
        return std::array::from_fn(|_| "—".into());
    };
    let stats = measurement.statistics;
    let (freq, duty) = match measurement.pulse {
        Ok(p) => (
            format!("{:.2} kHz", p.frequency_hz / 1000.),
            format!("{:.1}%", p.duty * 100.),
        ),
        Err(_) => ("—".into(), "—".into()),
    };
    let format_value = |value: f64| {
        if v.raw(i) {
            format!("{value:.2} ADC")
        } else if value.abs() > 99999. {
            format!("{value:.1e} V")
        } else {
            format!("{value:.2} V")
        }
    };
    [
        format_value(stats.peak_to_peak),
        freq,
        format_value(stats.mean),
        duty,
    ]
}

fn table(s: &mut Screen, v: &View, width: usize, y: usize) {
    s.fill(0, y, width, PANEL);
    s.text(1, y, DIM, "Measurements");
    for (j, label) in ["Peak–peak", "Frequency", "Mean", "Duty"]
        .into_iter()
        .enumerate()
    {
        s.text(15 + j * 13, y, DIM, label);
    }
    for (i, color) in TRACE.into_iter().enumerate() {
        s.text(1, y + i + 1, color, &format!("CH{}", i + 1));
        for (j, value) in readings(v, i).iter().enumerate() {
            s.text(15 + j * 13, y + i + 1, TEXT, value);
        }
    }
}

fn readout(s: &mut Screen, v: &View, i: usize, width: usize, y: usize) {
    let [vpp, freq, mean, duty] = readings(v, i);
    let label = if v.raw(i) { "P–P" } else { "Vpp" };
    let text = format!(
        " CH{}   {label} {vpp}   Freq {freq}   Mean {mean}   Duty {duty} ",
        i + 1
    );
    let x = width.saturating_sub(text.chars().count() + 1);
    s.fill(x, y, width - x, PANEL);
    s.text(x, y, TRACE[i], &text);
}
