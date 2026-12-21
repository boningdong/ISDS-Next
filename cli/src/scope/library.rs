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
        Some((_, start)) => format!(" R ■ Stop {} ", duration(start.elapsed())),
        None => " R ● Record ".into(),
    };
    let x = s.w - label.chars().count();
    s.button(x, 0, RED, &label, Action::Record);
    x
}

pub fn draw(s: &mut Screen, library: &Library) {
    let x = if s.w >= 108 { 4 } else { 2 };
    s.text(x, 2, TEXT, "Recordings");
    s.text(
        x,
        4,
        DIM,
        "Record both simulator channels in the current directory.",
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
        "Open a saved file offline: isds replay --input FILE",
    );
    let mut y = 8;
    if let Some((capture, start)) = &library.active {
        s.text(
            x,
            y,
            RED,
            &format!(
                "● Capture {:02}    {}    {} MSa/s",
                capture.number,
                duration(start.elapsed()),
                capture.rate_hz / 1_000_000
            ),
        );
        s.button(s.w - x - 16, y, RED, " Stop recording ", Action::Record);
        s.text(x + 2, y + 1, TEXT, &capture.path);
        y += 3;
    } else if let Some(failure) = &library.failure {
        // Cleanup paths are OS data. Never pass control characters to the screen.
        let message: String = failure
            .message
            .chars()
            .flat_map(char::escape_default)
            .collect();
        for chunk in message.as_bytes().chunks(s.w - 2 * x).take(4) {
            s.text(x, y, RED, &String::from_utf8_lossy(chunk));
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
    let visible = (s.h - y - 2) / 3;
    let offset = library.offset.min(count.saturating_sub(1));
    for saved in library.saved.iter().rev().skip(offset).take(visible) {
        let c = &saved.capture;
        s.fill(x, y, s.w - 2 * x, PANEL);
        let title = format!("Capture {:02}    {}", c.number, duration(saved.elapsed));
        let details = format!(
            "{:2} MSa/s   {} frames",
            c.rate_hz / 1_000_000,
            saved.frames
        );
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
