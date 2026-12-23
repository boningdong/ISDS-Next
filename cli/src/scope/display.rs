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
    // The compact session owns its footer. Otherwise place the controls once,
    // after resolving how much room the trigger and shown capture need.
    let session_footer = scope_view && !framed && v.session.is_some();
    if s.usable() && !v.help && !session_footer {
        footer(&mut s, v, footer_status.as_deref());
    }
    if v.palette.is_some() || v.help || v.confirming || v.edit.is_some() {
        s.targets.retain_choices();
    }
    if let Some(state) = &v.session {
        super::status::draw(&mut s, v, state);
    }
    if s.usable()
        && !v.confirming
        && v.palette.is_none()
        && v.edit.is_none()
        && !v.help
        && v.notice.is_none()
        && v.library.failure.is_none()
    {
        let hint = v.setting.filter(|_| scope_view).map(|index| {
            if index == 1 {
                let panel = v.border_target.checked_sub(1).map_or_else(
                    || "All".into(),
                    |i| format!("{:?}", super::style::PANELS[i]),
                );
                format!("b Panel: {panel}   Enter Cycle   Esc Close")
            } else {
                "↑↓ Select   Enter Cycle   ←→ Tint   Esc Close".to_owned()
            }
        });
        if let Some(message) = v.preference_error.or(hint.as_deref()) {
            let y = if v.session.is_some() && s.h < 26 && scope_view {
                s.h - 2
            } else {
                s.h - 1
            };
            let (x, n) = if y == s.h - 2 {
                (2, s.w - 19)
            } else {
                (1, s.w - 2)
            };
            s.targets
                .clear_area(ratatui::layout::Rect::new(x as u16, y as u16, n as u16, 1));
            s.text(x, y, TRACE[0], &format!("{message:<n$}"));
        }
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
pub(super) fn channel_target(s: &mut Screen, v: &View, x: usize) {
    s.text(
        x,
        s.h - 1,
        TRACE[v.target],
        ["1 2 CH1", "1 2 CH2"][v.target],
    );
}

pub(super) fn replay_label(p: &super::playback::Player, width: usize) -> String {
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

fn footer(s: &mut Screen, v: &View, trigger: Option<&str>) {
    let (w, h) = (s.w, s.h);
    if let Some(p) = &v.player {
        let end = if v.tab == Tab::Scope {
            channel_target(s, v, w - 36);
            w - 38
        } else {
            w - 29
        };
        s.text(1, h - 1, VIOLET, &replay_label(p, end - 1));
        if v.palette.is_some() {
            s.text(w - 25, h - 1, DIM, "Esc Close   Ctrl-C Quit");
        } else {
            s.button(w - 27, h - 1, TEXT, ": Commands", Action::Commands);
            s.text(w - 15, h - 1, DIM, "? Help  q Quit");
        }
        return;
    }
    if v.library.failure.is_some() && (v.edit.is_some() || v.palette.is_some()) {
        s.text(
            1,
            h - 1,
            library::RED,
            "Recording error. See Recordings   Esc Close   Ctrl-C Quit",
        );
        return;
    }
    if v.palette.is_some() {
        s.text(
            1,
            h - 1,
            DIM,
            "Type to search   Backspace Delete   Esc Close   Ctrl-C Quit",
        );
        return;
    }
    if let Some(edit) = &v.edit {
        s.text(
            1,
            h - 1,
            VIOLET,
            if decimal(edit).is_some() {
                "Enter Apply   Esc Cancel   Level clamps to ±10 V"
            } else {
                "Enter a decimal voltage   Backspace Delete   Esc Cancel"
            },
        );
        return;
    }
    if let Some(label) = trigger
        && !v.library.recording()
        && v.library.failure.is_none()
        && v.notice.is_none()
    {
        channel_target(s, v, 1);
        s.text(10, h - 1, TEXT, label);
        s.button(w - 12, h - 1, TEXT, ": Commands", Action::Commands);
        return;
    }
    let action = if v.held { "Resume" } else { "Freeze" };
    s.button(1, h - 1, TEXT, &format!("Space {action}"), Action::Hold);
    if let Some(failure) = &v.library.failure {
        let message = match failure.code {
            "recording_exists" => "File exists. R retries a new name.",
            "recording_incomplete" if failure.message.contains("pending") => {
                "Resume to apply rate before Record"
            }
            "recording_incomplete" => "No recording. See Recordings",
            _ => "Recording error. See Recordings",
        };
        s.text(15, h - 1, library::RED, message);
    } else if let Some((capture, _)) = &v.library.active {
        s.text(15, h - 1, library::RED, &capture.path);
    } else if v.tab == Tab::Recordings {
        s.text(16, h - 1, TEXT, "↑↓ Select  Enter Replay  R Record");
    } else if v.tab == Tab::Scope && v.cursors.visible {
        channel_target(s, v, 16);
        s.text(25, h - 1, TEXT, "Tab A/B  Shift ←→  Esc Hide");
    } else if v.tab == Tab::Scope && v.adjustable() && v.focus == super::view::Focus::Trigger {
        channel_target(s, v, 16);
        s.text(25, h - 1, TEXT, "[] Level  e Edit  ←→ Zero");
        if w >= 108 {
            s.text(53, h - 1, DIM, "g Mode   s Source   t Edge");
        }
    } else {
        channel_target(s, v, 16);
        if v.indexed() {
            s.text(
                25,
                h - 1,
                TEXT,
                if v.tab == Tab::Spectrum {
                    "V View"
                } else {
                    "↑↓ Pos  =- Zoom  C Cursors"
                },
            );
        } else if v.tab == Tab::Spectrum {
            s.text(25, h - 1, TEXT, "=− Span   V View   f Rate");
        } else {
            s.text(25, h - 1, TEXT, "↑↓ Pos  =- Time  +_ V/div");
            if w >= 108 {
                s.text(54, h - 1, VIOLET, "C Cursors  [ ] Level")
            }
        }
    }
    s.button(w - 28, h - 1, TEXT, ": Commands", Action::Commands);
    s.text(w - 15, h - 1, DIM, "? Help  q Quit");
}

fn selectors(v: &View) -> [(&'static str, String, Action); 3] {
    [
        ("Mode", format!("{:?}", v.config.mode), Action::Mode),
        ("Source", format!("CH{}", v.config.source), Action::Source),
        ("Edge", format!("{:?}", v.config.edge), Action::Edge),
    ]
}
pub(super) fn rate(s: &mut Screen, v: &View, x: usize, y: usize) {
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
