use super::{
    cells::*,
    input::{Action, decimal},
    library, plot,
    view::{Layout, Tab, View},
};
use isds_acquisition::trigger::Mode;

pub fn render(v: &View, size: (u16, u16), fps: Option<f64>) -> Screen {
    let mut s = Screen::new(size);
    if v.session.is_some() && s.usable() {
        s.h -= 2;
        s = body(v, s, fps, true);
        s.h += 2;
        s.buffer.content[s.w..].rotate_right(2 * s.w);
        s.targets.shift_body(2);
    } else {
        let usable = s.usable();
        s = body(v, s, fps, usable);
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
    let start = if w >= 108 {
        s.text(1, 0, TRACE[1], "┌─┐┌─");
        s.text(7, 0, TEXT, "ISDS Next");
        18
    } else {
        1
    };
    s.text(start, 0, DIM, "V");
    let count = v.library.saved.len();
    let title = if count == 0 || (v.player.is_some() && w < 108 && count >= 10000) {
        "Recordings".to_owned()
    } else {
        format!("Recordings {count}")
    };
    for (offset, tab, label) in [
        (2, Tab::Scope, "Scope"),
        (10, Tab::Spectrum, "Spectrum"),
        (21, Tab::Recordings, title.as_str()),
    ] {
        let (mark, color) = if v.tab == tab {
            ("▸", TRACE[1])
        } else {
            (" ", TEXT)
        };
        s.button(
            start + offset,
            0,
            color,
            &format!("{mark} {label} "),
            Action::Tab(tab),
        );
    }
    let source = start + 24 + title.len();
    let right = if let Some(p) = &v.player {
        s.text(source, 0, VIOLET, "Replay");
        if !v.offline {
            s.button(w - 18, 0, TEXT, " R Return to live ", Action::Return);
        }
        if p.snapshot.is_some() {
            let x = if v.offline { w - 13 } else { w - 31 };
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
        s.text(
            source,
            0,
            VIOLET,
            if v.device { "Device" } else { "Simulated" },
        );
        library::button(&mut s, &v.library)
    };
    if v.help {
        help(&mut s, v);
        return s;
    }
    if v.tab != Tab::Recordings && v.player.is_none() {
        let left = source + 10;
        let mut label = match v.history_position() {
            Some((i, n)) => format!(" History {i}/{n} "),
            None if v.held => " Frozen ".into(),
            None => " Live ".into(),
        };
        if left + label.len() >= right {
            label = " Held ".into();
        }
        let x = right - 1 - label.len();
        s.button(
            x,
            0,
            if v.held { TRACE[0] } else { 0x82e7bd },
            &label,
            Action::Hold,
        );
        let mut end = left;
        if let Some(snap) = v.snapshot() {
            let id = format!("#{}", snap.frame.metadata().id.number);
            if left + id.len() <= x {
                s.text(left, 0, DIM, &id);
                end += id.len() + 1;
            }
        }
        if let Some(rate) = fps.filter(|_| !v.held && !v.waiting && x >= end + 9) {
            s.text(x - 9, 0, DIM, &format!("{rate:4.1} fps"));
        }
    }
    footer(&mut s, v);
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
            Tab::Recordings => library::draw(&mut s, &v.library),
            Tab::Spectrum => super::spectrum::draw(&mut s, v, status(v)),
            Tab::Scope => scope(&mut s, v),
        }
    }
    if let Some(palette) = &v.palette {
        palette.draw(&mut s, v.held, &v.library);
    }
    s
}

fn scope(s: &mut Screen, v: &View) {
    let (w, h) = (s.w, s.h);
    let wide = w >= 108;
    let sidebar = v.layout == Layout::Sidebar;
    let (width, bottom) = if wide {
        (w - 38, h - 1)
    } else if sidebar {
        (w, h - 10)
    } else {
        (w, h - 4)
    };
    navigation(s, v, width);
    if !sidebar {
        for i in 0..2 {
            strip(s, v, i, i * (width / 2), width / 2);
        }
    }
    let origin = if sidebar { 2 } else { 4 };
    let plot_bottom = bottom
        - usize::from(v.cursors.visible || v.player.is_some())
        - 3 * usize::from(v.layout == Layout::Top);
    if let Some(snap) = v.snapshot() {
        let area = plot::Area::new(v, width, origin, plot_bottom);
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
    if wide {
        rail(s, v, status(v))
    } else {
        below(s, v, status(v), bottom)
    }
}

fn status(v: &View) -> &'static str {
    if v.player.is_some() {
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

fn navigation(s: &mut Screen, v: &View, width: usize) {
    s.text(1, 1, DIM, "L Layout");
    for (x, label, layout) in [
        (11, "A Top", Layout::Top),
        (21, "B Sidebar", Layout::Sidebar),
        (35, "C On plot", Layout::OnPlot),
    ] {
        let active = v.layout == layout;
        let mark = if active { '▸' } else { ' ' };
        s.button(
            x,
            1,
            if active { TRACE[1] } else { TEXT },
            &format!("{mark} {label} "),
            Action::Layout(layout),
        );
    }
    s.button(
        width - 13,
        1,
        TEXT,
        if v.overlay {
            " M Split "
        } else {
            " M Overlay "
        },
        Action::Overlay,
    );
}

fn strip(s: &mut Screen, v: &View, i: usize, x: usize, width: usize) {
    let color = TRACE[i];
    let lane = &v.lanes[i];
    for y in 2..4 {
        s.fill(x, y, width, PANEL);
        if i == v.target {
            s.put(x, y, color, '▏');
        }
    }
    let mark = if i == v.target { "▸" } else { " " };
    s.text(
        x + 1,
        2,
        color,
        &format!("{mark} CH{}  Scale       Position", i + 1),
    );
    if v.raw(i) {
        s.text(x + 2, 3, color, "ADC codes");
    } else {
        s.button(x + 1, 3, color, " − ", Action::Scale(i, -1));
        let scale = format!("{} V/div", lane.volts());
        s.text(x + 4, 3, color, &format!("{scale:^9}"));
        s.button(x + 13, 3, color, " + ", Action::Scale(i, 1));
    }
    s.button(x + 17, 3, color, " ↓ ", Action::Move(i, -1));
    s.text(x + 21, 3, color, &format!("{:+.2} div", lane.position()));
    s.button(x + 31, 3, color, " ↑ ", Action::Move(i, 1));
}

fn rail(s: &mut Screen, v: &View, status: &str) {
    let h = s.h;
    let width = s.w - 38;
    for y in 1..h - 1 {
        s.fill(width, y, 38, PANEL);
        s.put(width, y, GRID, '│')
    }
    let roomy = h >= 48;
    let gap = if roomy { 4 } else { 0 };
    let x = width + 2;
    let start = if roomy { 3 } else { 1 };
    s.text(
        x,
        start,
        TEXT,
        if v.player.is_some() {
            "Recorded"
        } else {
            "Acquisition"
        },
    );
    acquisition(s, v, x, start + 1 + gap / 4);
    let y = if v.layout == Layout::Sidebar {
        for i in 0..2 {
            channel(s, v, i, x - 1, start + 2 + gap + i * (6 + gap), roomy);
        }
        start + 14 + gap * 3
    } else {
        start + 4 + gap
    };
    if !v.adjustable() {
        s.text(
            x,
            y,
            VIOLET,
            if v.indexed() {
                "Sample origin"
            } else {
                "Time zero"
            },
        );
        origin(s, v, x + 20, y);
        context(s, v, x, y + 2);
        if v.indexed() {
            s.text(x, y + 4, DIM, "Raw · no trigger or voltage FFT");
        }
        return;
    }
    s.text(x, y, VIOLET, "Trigger");
    s.text(x + 18, y, VIOLET, status);
    let stride = if roomy || v.layout != Layout::Sidebar {
        2
    } else {
        1
    };
    for (j, (label, value, a)) in selectors(v).into_iter().enumerate() {
        let row = y + (j + 1) * stride;
        s.text(x, row, DIM, label);
        s.button(x + 20, row, TEXT, &format!(" {value:<12} "), a);
    }
    s.text(x, y + 4 * stride, DIM, "Level");
    level(s, v, x + 16, y + 4 * stride);
    if y + 6 * stride >= h - 1 && v.config.mode == Mode::Single {
        arm(s, v, x, y + 5 * stride);
    } else {
        s.text(x, y + 5 * stride, DIM, "Pre-trigger");
    }
    origin(s, v, x + 20, y + 5 * stride);
    if y + 6 * stride < h - 1 {
        arm(s, v, x, y + 6 * stride);
    }
    if y + 7 * stride < h - 1 {
        retained(s, v, x, y + 7 * stride);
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
fn below(s: &mut Screen, v: &View, status: &str, bottom: usize) {
    let (w, h) = (s.w, s.h);
    for y in bottom..h - 1 {
        s.fill(0, y, w, PANEL)
    }
    acquisition(s, v, 1, bottom);
    if !v.adjustable() {
        context(s, v, 38, bottom);
        s.text(
            1,
            bottom + 1,
            VIOLET,
            if v.indexed() {
                "Sample origin"
            } else {
                "Time zero"
            },
        );
        origin(s, v, 17, bottom + 1);
    } else {
        s.text(38, bottom, VIOLET, "Trigger");
        s.text(47, bottom, VIOLET, status);
        arm(s, v, 65, bottom);
        for (x, (_, value, a)) in [1, 10, 16].into_iter().zip(selectors(v)) {
            s.button(x, bottom + 1, TEXT, &format!(" {value} "), a);
        }
        level(s, v, 26, bottom + 1);
        s.text(46, bottom + 1, DIM, "Pre-trigger");
        origin(s, v, 59, bottom + 1);
        retained(s, v, 1, bottom + 2);
    }
    if v.layout == Layout::Sidebar {
        for i in 0..2 {
            channel(s, v, i, 1 + i * (w / 2), h - 7, false)
        }
    }
}
fn footer(s: &mut Screen, v: &View) {
    let (w, h) = (s.w, s.h);
    if let Some(p) = &v.player {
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
            .take((w - 32).saturating_sub(position.len()))
            .collect();
        s.text(1, h - 1, VIOLET, &format!("{name}  {position}"));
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
    } else {
        s.text(
            16,
            h - 1,
            TRACE[v.target],
            &format!("1 2 CH{}", v.target + 1),
        );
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
fn acquisition(s: &mut Screen, v: &View, x: usize, y: usize) {
    rate(s, v, x, y);
    s.button(x + 15, y, TEXT, " − ", Action::Time(-1));
    let step = if v.indexed() {
        format!("{} Sa/div", v.samples_per_div())
    } else {
        format!("{} µs/div", v.time_us())
    };
    s.text(x + 19, y, DIM, &step);
    s.button(x + 31, y, TEXT, " + ", Action::Time(1));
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
fn level(s: &mut Screen, v: &View, x: usize, y: usize) {
    s.button(x, y, VIOLET, " − ", Action::Level(-1));
    let value = v
        .edit
        .as_ref()
        .map(|t| {
            if t.len() > 8 {
                "Too long".to_owned()
            } else {
                format!("{t}▏")
            }
        })
        .unwrap_or_else(|| format!("{:.2}", v.config.level_v));
    s.button(x + 4, y, VIOLET, &format!("{value:>9} V"), Action::Edit);
    s.button(x + 16, y, VIOLET, " + ", Action::Level(1));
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
fn arm(s: &mut Screen, v: &View, x: usize, y: usize) {
    if v.config.mode == Mode::Single {
        s.button(x, y, VIOLET, " Arm single ", Action::Arm)
    }
}
fn retained(s: &mut Screen, v: &View, x: usize, y: usize) {
    if let Some(a) = v.snapshot()
        && (v.pending() || v.waiting || v.history_position().is_some())
    {
        let edge = if a.config.edge == isds_acquisition::trigger::Edge::Rising {
            '↑'
        } else {
            '↓'
        };
        s.text(
            x,
            y,
            TRACE[0],
            &format!(
                "Shown: {} MSa/s CH{}{edge} {:.2} V",
                a.settings.rate_hz / 1_000_000,
                a.config.source,
                a.config.level_v
            ),
        );
    }
}

fn channel(s: &mut Screen, v: &View, i: usize, x: usize, y: usize, roomy: bool) {
    let color = TRACE[i];
    let lane = &v.lanes[i];
    let shift = usize::from(roomy);
    if v.target == i {
        for row in y..y + 6 + shift * 2 {
            s.fill(x, row, 37, [0x262424, 0x152932][i]);
            s.put(x, row, color, '▏');
        }
        s.text(x + 1, y, color, "▸");
    }
    s.text(x + 3, y, color, &format!("CH{}", i + 1));
    let controls = y + 1 + shift;
    s.text(x + 2, controls, DIM, "Scale");
    s.text(x + 20, controls, DIM, "Position");
    let row = controls + 1;
    if v.raw(i) {
        s.text(x + 2, row, color, "ADC codes");
    } else {
        s.button(x + 2, row, color, " − ", Action::Scale(i, -1));
        s.text(x + 6, row, color, &format!("{} V/div", lane.volts()));
        s.button(x + 15, row, color, " + ", Action::Scale(i, 1));
    }
    s.button(x + 20, row, color, " ↓ ", Action::Move(i, -1));
    s.text(x + 24, row, color, &format!("{:+.2} div", lane.position()));
    s.button(x + 33, row, color, " ↑ ", Action::Move(i, 1));
    let line = controls + 2 + shift;
    s.text(x + 2, line, GRID, "┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄");
    let [vpp, freq, mean, duty] = readings(v, i);
    for (col, row, label, value) in [
        (2, 1, if v.raw(i) { "P–P" } else { "Vpp" }, vpp),
        (20, 1, if v.raw(i) { "Mean" } else { "Vmean" }, mean),
        (2, 2, "Freq", freq),
        (20, 2, "Duty", duty),
    ] {
        s.text(x + col, line + row, DIM, label);
        s.text(
            x + col + 15 - value.chars().count(),
            line + row,
            TEXT,
            &value,
        );
    }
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

fn help(s: &mut Screen, v: &View) {
    let x = (s.w - 68) / 2;
    let y = ((s.h - 22) / 2).max(1);
    if v.indexed() {
        for (row, line) in [
            "ADC codes · fixed scale. Req = requested rate only.",
            "No voltage calibration, trigger, pulse timing or FFT.",
            "Indices start at 0 per frame. Continuity may be unknown.",
            "1 2 select channel   ↑ ↓ position   L layout   M overlay",
            "= - samples/div   ← → move midpoint   0 center",
            "C cursors   Tab switch   Shift ← → move   Δ = B minus A",
            "V next tab   : commands   PgUp PgDn browse captures",
            if v.player.is_some() {
                "Space play/pause   Home End first/last   Drag Frame to seek"
            } else {
                "Space freeze/resume   R start/stop recording both channels"
            },
            if v.offline {
                "Offline file only"
            } else if v.player.is_some() {
                "R return to live"
            } else {
                "Recordings: ↑ ↓ select   Enter replay after Stop"
            },
        ]
        .iter()
        .enumerate()
        {
            s.text(x, y + row, TEXT, line);
        }
        s.text(1, s.h - 1, DIM, "Esc Close help   q Quit");
        return;
    }
    if v.player.is_some() {
        for (row, line) in [
            "Replay     V switches tabs   Space plays or pauses",
            "PgUp PgDn  Previous / next frame in Scope and Spectrum",
            "Home End   First / last frame   Play at end restarts",
            "Scope      Click or drag Frame to seek",
            "← → 0      Move or center time zero; drag ▼ horizontally",
            "C Tab      Cursors / switch A and B; Shift ← → moves",
            "L M        Layout / overlay   1 2 select channel",
            "= -        Time/div or Spectrum span   ↑ ↓ position",
            "+ _        Voltage scale (ADC codes use a fixed scale)",
            "Hz?        Requested clock only   — unavailable",
            "Readings use full frames. Clipping unverified.",
            if v.offline {
                "Offline file only"
            } else {
                "R Return to live   Recordings: ↑ ↓ Select, Enter Replay"
            },
        ]
        .iter()
        .enumerate()
        {
            s.text(x, y + row, TEXT, line);
        }
        s.text(1, s.h - 1, DIM, "Esc Close help   q Quit");
        return;
    }
    let lines: &[&str] = match v.tab {
        Tab::Recordings => &[
            "Recordings     V switches to Scope",
            "Esc then R  Record both channels here or stop recording",
            "↑ ↓         Select saved files; Enter replays after Stop",
            "Space       Freeze / resume the display only",
            ":           Search commands",
            "q saves a healthy recording. Ctrl-C discards an open one.",
            "Replay offline with isds scope --input FILE.",
        ],
        Tab::Spectrum => &[
            "Spectrum keys     V switches to Recordings",
            "1  2        Select channel",
            "=  -        Increase / decrease span (10, 25 or 50 kHz)",
            "f           Cycle shared sample rate; frozen changes wait",
            "Space       Freeze / resume; simulation continues",
            "PgUp PgDn   Inspect older / newer captures",
            ":           Search commands; Esc closes, Ctrl-C quits",
            "",
            "FFT uses the entire displayed capture. DC omitted.",
            "Peak dBV = 20 log10(peak volts / 1 V). Clipping unverified.",
            "Fundamental uses complete pulse cycles. Peak, H2 and H3",
            "use nearest bins at that frequency and its next multiples.",
            "— means unavailable. Off-bin tones spread across bins.",
            "Peak on the plot marks the strongest visible bin if the",
            "fundamental cannot be marked. Span changes only the plot.",
        ],
        Tab::Scope => &[
            "Scope keys     V switches to Spectrum",
            "L  M        Cycle layouts / toggle overlay (light dots: both)",
            "1  2        Select CH1 or CH2 for keyboard controls",
            "↑  ↓        Move selected trace by 0.25 div",
            "=  -        Increase / decrease time per division",
            "+  _        Increase / decrease volts per division (Shift = / -)",
            "f           Cycle shared sampling frequency",
            "g  s  t     Mode (resumes and applies pending edits), source, edge",
            "[  ]  e     Lower / raise by 0.05 V or edit level (Enter applies)",
            "←  →  0     Move time zero by 2% or center it",
            "a           Arm Single again",
            "Space       Freeze / resume display; simulation continues",
            "PgUp PgDn   Inspect older / newer captures; Space returns live",
            "C  Tab      Toggle cursors / switch A and B; Esc hides cursors",
            "Shift ← →   Move active cursor by 1% of span; — means unavailable",
            ":           Search commands; Esc closes, q types, Ctrl-C quits",
            "Drag ▼ horizontally or T vertically. Click % to center.",
            "Frozen edits wait for resume, arm or mode change.",
            "Shown: retained capture settings. Blank span: no samples.",
            "Readings cover the full capture. Clipping is unverified.",
            "fps counts live paints. MSa/s describes sample spacing.",
            "Overlay axis follows the trigger source.",
        ],
    };
    for (row, line) in lines.iter().enumerate() {
        if y + row >= s.h - 1 {
            break;
        }
        s.text(x, y + row, if row == 0 { TRACE[1] } else { TEXT }, line);
    }
    if v.library.failure.is_some() {
        s.text(
            1,
            s.h - 1,
            library::RED,
            "Recording error. Esc Close help, then see Recordings   q Quit",
        );
    } else {
        s.text(
            1,
            s.h - 1,
            DIM,
            "Esc Close help, then R Record in current directory / stop   q Quit",
        );
    }
}
