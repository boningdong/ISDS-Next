use super::{
    cells::*,
    plot,
    view::{Snapshot, TRIGGER, View},
};

pub fn render(view: &View, size: (u16, u16), fps: Option<f64>) -> Screen {
    let mut s = Screen::new(size);
    if !s.usable() {
        s.text(0, s.h / 2, TEXT, "q Quit   Resize to at least 80×24");
        return s;
    }
    let (w, h) = (s.w, s.h);
    s.fill(0, 0, w, PANEL);
    s.fill(0, h - 1, w, PANEL);
    s.text(1, 0, TRACE[1], "┌─┐┌─");
    s.text(7, 0, TEXT, "ISDS Next / Scope");
    s.text(26, 0, VIOLET, "Simulated");
    if view.help {
        help(&mut s);
        return s;
    }
    let Some(snapshot) = &view.snapshot else {
        s.text(1, 2, DIM, "Waiting for the first capture   q Quit");
        return s;
    };
    let id = snapshot.frame.metadata().id.number;
    s.text(37, 0, DIM, &format!("#{id}"));
    if view.held {
        s.text(w - 9, 0, TRACE[0], "Frozen");
    } else {
        if let Some(rate) = fps {
            s.text(w - 21, 0, DIM, &format!("{rate:4.1} fps"));
        }
        s.text(w - 9, 0, 0x82e7bd, "Live");
    }
    let action = if view.held { "Resume" } else { "Freeze" };
    s.text(
        1,
        h - 1,
        TEXT,
        &format!(
            "Space {action}  1 2 CH{}  ↑↓ Position  = - Time/div  + _ V/div",
            view.target + 1
        ),
    );
    s.text(w - 15, h - 1, DIM, "? Help  q Quit");
    let rate = snapshot.settings.rate_hz / 1_000_000;
    let acquisition = format!("{rate} MSa/s    {} µs/div", view.time_us());
    let status = if snapshot.event.is_some() {
        "Triggered"
    } else {
        "Free run"
    };
    let trigger = format!(
        "Auto  CH{} ↑  {:.2} V  50%",
        TRIGGER.source, TRIGGER.level_v
    );
    if w >= 108 {
        let x = w - 38;
        plot::draw(&mut s, view, snapshot, x, h - 1);
        for y in 1..h - 1 {
            s.fill(x, y, 38, PANEL);
            s.put(x, y, GRID, '│');
        }
        let roomy = h >= 48;
        let gap = if roomy { 3 } else { 0 };
        let start = if roomy { 3 } else { 1 };
        s.text(x + 2, start, TEXT, "Acquisition");
        s.text(x + 2, start + 1 + gap / 3, DIM, &acquisition);
        for i in 0..2 {
            channel(
                &mut s,
                view,
                snapshot,
                i,
                (x + 1, start + 3 + gap + i * (7 + gap)),
                roomy,
            );
        }
        let y = start + 17 + 3 * gap;
        s.text(x + 2, y, VIOLET, "Trigger");
        s.text(x + 25, y, VIOLET, status);
        s.text(x + 2, y + 1 + gap / 3, DIM, &trigger);
        s.text(x + 2, y + 2 + gap / 3, DIM, "Rising edge   ·   centered");
    } else {
        plot::draw(&mut s, view, snapshot, w, h - 9);
        s.fill(0, h - 9, w, PANEL);
        s.text(1, h - 9, DIM, &acquisition);
        s.text(w - 43, h - 9, VIOLET, &format!("{status}   {trigger}"));
        for i in 0..2 {
            channel(&mut s, view, snapshot, i, (1 + i * (w / 2), h - 8), false);
        }
    }
    s
}

fn channel(
    s: &mut Screen,
    view: &View,
    snapshot: &Snapshot,
    i: usize,
    (x, y): (usize, usize),
    roomy: bool,
) {
    let selected = view.target == i;
    let color = TRACE[i];
    let lane = &view.lanes[i];
    let shift = usize::from(roomy);
    let height = 6 + shift * 2;
    if selected {
        for row in y..y + height {
            s.fill(x, row, 37, [0x262424, 0x152932][i]);
            s.put(x, row, color, '▏');
        }
        s.text(x + 1, y, color, "▸");
    }
    s.text(x + 3, y, color, &format!("CH{}", i + 1));
    let controls = y + 1 + shift;
    s.text(x + 2, controls, DIM, "Scale");
    s.text(x + 20, controls, DIM, "Position");
    s.text(
        x + 2,
        controls + 1,
        color,
        &format!("{} V/div", lane.volts()),
    );
    s.text(
        x + 20,
        controls + 1,
        color,
        &format!("{:+.2} div", lane.position()),
    );
    let line = controls + 2 + shift;
    s.text(x + 2, line, GRID, "┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄");
    let measurement = &snapshot.readings[i];
    let stats = measurement.statistics;
    let (freq, duty) = match measurement.pulse {
        Ok(p) => (
            format!("{:.2} kHz", p.frequency_hz / 1000.),
            format!("{:.1}%", p.duty * 100.),
        ),
        Err(_) => ("—".into(), "—".into()),
    };
    for (col, row, label, value) in [
        (2, 1, "Vpp", format!("{:.2} V", stats.peak_to_peak)),
        (20, 1, "Vmean", format!("{:.2} V", stats.mean)),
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

fn help(s: &mut Screen) {
    let x = (s.w - 62) / 2;
    let y = (s.h - 15) / 2;
    for (row, line) in [
        "Scope keys",
        "",
        "1  2        Select CH1 or CH2",
        "↑  ↓        Move selected trace by 0.25 div",
        "=  -        Increase / decrease time per division",
        "+  _        Increase / decrease volts per division",
        "Space       Freeze / resume display; simulation continues",
        "?  Esc      Close help",
        "q  Ctrl-C   Quit",
        "",
        "Readings cover all 16,000 samples per channel.",
        "Zoom changes only the display. Clipping is unverified.",
        "Trigger: CH1 rising at 1.65 V; arrows indicate off scale.",
        "fps counts live paints. MSa/s describes sample spacing.",
    ]
    .iter()
    .enumerate()
    {
        s.text(x, y + row, if row == 0 { TRACE[1] } else { TEXT }, line);
    }
    s.text(1, s.h - 1, DIM, "Esc Close help   q Quit");
}
