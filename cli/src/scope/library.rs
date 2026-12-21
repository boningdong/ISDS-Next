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

pub fn button(s: &mut Screen, library: &Library) -> usize {
    let label = match &library.active {
        Some(_) if library.stopping => " Stopping… ".into(),
        Some((_, start)) => format!(" R ■ Stop {} ", duration(start.elapsed())),
        None => " R ● Record ".into(),
    };
    let x = s.w - label.chars().count();
    if library.stopping {
        s.text(x, 0, RED, &label)
    } else {
        s.button(x, 0, RED, &label, Action::Record);
    }
    x
}

const FIRST_ROW: usize = 8;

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
    let visible = page_size(library, height, error_lines(library, width).len());
    library.offset = offset(library, visible);
}

pub fn draw(s: &mut Screen, library: &Library) {
    let x = margin(s.w);
    s.text(x, 2, TEXT, "Recordings");
    s.text(
        x,
        4,
        DIM,
        "Record both live channels here. Rates are requests.",
    );
    s.text(
        x,
        5,
        DIM,
        "Freezing the display or switching tabs keeps recording.",
    );
    s.text(
        x,
        6,
        DIM,
        "Open offline: isds scope --input FILE   ↑ ↓ Select   Enter Replay",
    );
    let errors = error_lines(library, s.w);
    let visible = page_size(library, s.h, errors.len());
    let mut y = FIRST_ROW;
    if let Some((capture, start)) = &library.active {
        s.text(
            x,
            y,
            RED,
            &format!(
                "● Capture {:02}    {}    Start: {} MSa/s",
                capture.number,
                duration(start.elapsed()),
                capture.rate_hz / 1_000_000
            ),
        );
        if library.stopping {
            s.text(s.w - x - 16, y, RED, "Stopping…")
        } else {
            s.button(s.w - x - 16, y, RED, " Stop recording ", Action::Record);
        }
        s.text(x + 2, y + 1, TEXT, &capture.path);
        y += 3;
    } else if !errors.is_empty() {
        for line in errors {
            s.text(x, y, RED, &line);
            y += 1;
        }
        y += 1;
    } else if library.saved.is_empty() {
        s.text(x, y, TEXT, "No recordings yet. Press R to start.");
    }
    let count = library.saved.len();
    if count == 0 {
        return;
    }
    let offset = offset(library, visible);
    for (index, saved) in library
        .saved
        .iter()
        .rev()
        .enumerate()
        .skip(offset)
        .take(visible)
    {
        let c = &saved.capture;
        s.fill(x, y, s.w - 2 * x, PANEL);
        if index == library.selected {
            s.put(x, y, TRACE[1], '▸');
        }
        let title = format!("Capture {:02}    {}", c.number, duration(saved.elapsed));
        let details = if saved.mixed_rate {
            format!("Mixed rates   {} frames", saved.frames)
        } else {
            format!(
                "{:2} MSa/s   {} frames",
                c.rate_hz / 1_000_000,
                saved.frames
            )
        };
        s.text(x + 1, y, TEXT, &title);
        let column = if title.len() > 27 || details.len() + 40 > s.w - 2 * x {
            s.text(x + 1, y + 2, TEXT, &details);
            s.w - x - 10
        } else {
            s.text(x + 40, y, TEXT, &details);
            x + 29
        };
        s.text(column, y, TRACE[0], "CH1");
        s.text(column + 5, y, TRACE[1], "CH2");
        s.text(x + 1, y + 1, DIM, &c.path);
        if !library.recording() {
            s.button(
                s.w - x - 17,
                y + 1,
                TRACE[1],
                " Replay in Scope ",
                Action::Open(c.number),
            );
        }
        y += 3;
    }
    if count > visible {
        s.text(
            x,
            s.h - 2,
            DIM,
            &format!(
                "{}–{} of {count}   ↑ ↓ Scroll",
                offset + 1,
                (offset + visible).min(count)
            ),
        );
    }
}
