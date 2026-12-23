use super::{cells::*, input::Action, recording::Library};
use std::time::Duration;

pub const RED: Ink = 0xff9497;

fn duration(time: Duration) -> String {
    format!(
        "{:02}:{:02}.{}",
        time.as_secs() / 60,
        time.as_secs() % 60,
        time.subsec_millis() / 100
    )
}

pub fn button(s: &mut Screen, library: &Library, pad: usize) -> usize {
    let label = match &library.active {
        Some(_) if library.stopping => " Stopping… ".into(),
        Some((_, start)) => format!(" ■ Stop {} ", duration(start.elapsed())),
        None => " ● Record ".into(),
    };
    let x = s.w - pad - label.chars().count();
    if library.stopping {
        s.text(x, 0, RED, &label)
    } else {
        s.button(x, 0, RED, &label, Action::Record);
    }
    x
}

const FIRST_ROW: usize = 5;

fn margin(width: usize) -> usize {
    if width >= 108 { 4 } else { 2 }
}

fn error_lines(library: &Library, width: usize) -> Vec<String> {
    let Some(failure) = &library.failure else {
        return Vec::new();
    };
    // Cleanup paths are OS data. Never pass control characters to the screen.
    let message: String = failure
        .message
        .chars()
        .flat_map(char::escape_default)
        .collect();
    message
        .as_bytes()
        .chunks(width - 2 * margin(width))
        .take(4)
        .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
        .collect()
}

fn page_size(library: &Library, height: usize, errors: usize) -> usize {
    let header = if library.recording() {
        3
    } else if errors > 0 {
        errors + 1
    } else {
        0
    };
    (height - FIRST_ROW - header - 2) / 3
}

fn offset(library: &Library, visible: usize) -> usize {
    library
        .offset
        .min(library.selected)
        .max((library.selected + 1).saturating_sub(visible))
        .min(library.saved.len().saturating_sub(visible))
}

pub fn clamp_scroll(library: &mut Library, size: (u16, u16)) {
    if !usable(size) {
        return;
    }
    let (width, height) = Screen::dimensions(size);
    let visible = page_size(
        library,
        height - if height >= 28 { 3 } else { 2 },
        error_lines(library, width).len(),
    );
    library.offset = offset(library, visible);
}

pub fn draw(s: &mut Screen, library: &Library) {
    use super::style::{DIVIDER, MEASUREMENT_LABEL};
    let rule = "─".repeat(s.w - 4);
    let count = library.saved.len();
    let mut y = 3;
    if let Some((capture, _)) = &library.active {
        s.text(
            2,
            y,
            RED,
            &format!("● Recording Capture {:02}", capture.number),
        );
        s.text(
            30,
            y,
            TEXT,
            &format!("CH1 + CH2   {} MSa/s", capture.rate_hz / 1_000_000),
        );
        s.text(
            2,
            y + 1,
            DIM,
            "Recording continues when you freeze the display or switch tabs.",
        );
        if library.stopping {
            s.text(s.w - 19, y, RED, "Stopping…")
        } else {
            s.button(s.w - 19, y, RED, " Stop recording ", Action::Record);
        }
        s.text(2, y + 2, DIVIDER, &rule);
        y += 3;
    }
    if let Some(error) = &library.failure {
        s.text(2, y, RED, error.code);
        y += 1;
        for line in error_lines(library, s.w) {
            s.text(2, y, RED, &line);
            y += 1;
        }
    }
    if count == 0 {
        s.text(2, y, TEXT, "No saved recordings");
        s.text(
            2,
            y + 1,
            DIM,
            if library.recording() {
                "Stop recording to review this capture."
            } else {
                "Press R or choose Record to capture both channels."
            },
        );
        return;
    }
    let gap = (s.w - 80) / 5;
    let duration_x = 15 + gap;
    let channels = 26 + 2 * gap;
    let rate = 37 + 3 * gap;
    let frames = 50 + 4 * gap;
    for (x, label) in [
        (2, "Capture"),
        (duration_x, "Duration"),
        (channels, "Channels"),
        (rate, "Sample rate"),
        (frames, "Frames"),
    ] {
        s.text(x, y, MEASUREMENT_LABEL, label);
    }
    s.text(2, y + 1, DIVIDER, &rule);
    y += 2;
    let visible = (s.h - 2 - y) / 3;
    let first = offset(library, visible);
    for (index, saved) in library
        .saved
        .iter()
        .rev()
        .enumerate()
        .skip(first)
        .take(visible)
    {
        let c = &saved.capture;
        let name = format!("Capture {:02}", c.number);
        if index == library.selected {
            s.button(2, y, TEXT, &name, Action::SelectCapture(index));
            for cell in &mut s.buffer.content[y * s.w + 2..y * s.w + 2 + name.len()] {
                cell.modifier
                    .insert(ratatui::style::Modifier::BOLD | ratatui::style::Modifier::UNDERLINED);
            }
        } else {
            s.text(2, y, TEXT, &name);
        }
        s.text(duration_x, y, TEXT, &duration(saved.elapsed));
        s.text(channels, y, TRACE[0], "CH1");
        s.text(channels + 5, y, TRACE[1], "CH2");
        s.text(
            rate,
            y,
            TEXT,
            &if saved.mixed_rate {
                "Mixed rates".into()
            } else {
                format!("{} MSa/s", c.rate_hz / 1_000_000)
            },
        );
        s.text(frames, y, TEXT, &saved.frames.to_string());
        s.text(2, y + 1, DIM, &c.path);
        if !library.recording() {
            s.button(
                s.w - 19,
                y,
                TRACE[1],
                " Replay in Scope ",
                Action::Open(c.number),
            );
        }
        for row in [y, y + 1] {
            s.targets.add(2, row, s.w - 4, Action::SelectCapture(index));
        }
        y += 3;
        if index + 1 < count.min(first + visible) {
            s.text(2, y - 1, DIVIDER, &rule);
        }
    }
    if count > visible {
        s.text(
            2,
            s.h - 3,
            DIM,
            &format!("{}–{} of {count}", first + 1, first + visible),
        );
    }
}
