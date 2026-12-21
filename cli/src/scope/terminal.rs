use super::{
    Failure,
    cells::{Ink, Screen},
    combine,
};
use crossterm::{
    cursor,
    event::{self, Event},
    execute, queue, style, terminal,
};
use std::{
    io::{self, Write},
    time::Duration,
};

pub fn error(e: io::Error) -> Failure {
    Failure::new(
        "terminal_failed",
        format!("check terminal input and output: {e}"),
    )
}

pub trait Console {
    fn size(&self) -> io::Result<(u16, u16)>;
    fn wait(&mut self, timeout: Duration) -> io::Result<Option<Event>>;
    fn draw(&mut self, next: Screen) -> io::Result<()>;
}

pub struct Terminal<W: Write> {
    out: W,
    previous: Screen,
    bytes: Vec<u8>,
    active: bool,
}

pub fn with_screen<W: Write>(
    out: W,
    body: impl FnOnce(&mut Terminal<W>) -> Result<(), Failure>,
) -> Result<(), Failure> {
    terminal::enable_raw_mode().map_err(error)?;
    let mut term = Terminal {
        out,
        previous: Screen::default(),
        bytes: Vec::new(),
        active: true,
    };
    let result = execute!(
        term.out,
        terminal::EnterAlternateScreen,
        cursor::Hide,
        style::SetAttribute(style::Attribute::Reset),
        event::EnableMouseCapture,
        event::EnableFocusChange
    )
    .map_err(error)
    .and_then(|_| body(&mut term));
    combine(result, term.restore())
}

impl<W: Write> Terminal<W> {
    fn restore(&mut self) -> Result<(), Failure> {
        if !self.active {
            return Ok(());
        }
        self.active = false;
        let mut result = terminal::disable_raw_mode().map_err(error);
        for attempt in [
            execute!(self.out, event::DisableFocusChange),
            execute!(self.out, event::DisableMouseCapture),
            execute!(self.out, style::SetAttribute(style::Attribute::Reset)),
            execute!(self.out, terminal::LeaveAlternateScreen),
            execute!(self.out, cursor::Show),
        ] {
            result = combine(result, attempt.map_err(error));
        }
        result
    }
}

impl<W: Write> Drop for Terminal<W> {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}

fn rgb(c: Ink) -> style::Color {
    style::Color::Rgb {
        r: (c >> 16) as u8,
        g: (c >> 8) as u8,
        b: c as u8,
    }
}

impl<W: Write> Console for Terminal<W> {
    fn size(&self) -> io::Result<(u16, u16)> {
        terminal::size()
    }
    fn wait(&mut self, timeout: Duration) -> io::Result<Option<Event>> {
        if event::poll(timeout)? {
            let event = event::read()?;
            if matches!(event, Event::Resize(..)) {
                self.previous = Screen::default()
            }
            return Ok(Some(event));
        }
        Ok(None)
    }
    fn draw(&mut self, next: Screen) -> io::Result<()> {
        let out = &mut self.bytes;
        out.clear();
        let resized = (next.w, next.h) != (self.previous.w, self.previous.h);
        if resized {
            queue!(out, terminal::Clear(terminal::ClearType::All))?;
        }
        let mut colors = None;
        let mut cursor_at = None;
        for (i, cell) in next.cells.iter().enumerate() {
            if !resized && self.previous.cells[i] == *cell {
                continue;
            }
            if cursor_at != Some(i) || i % next.w == 0 {
                queue!(
                    out,
                    cursor::MoveTo((i % next.w) as u16, (i / next.w) as u16)
                )?;
            }
            if colors != Some((cell.fg, cell.bg)) {
                queue!(
                    out,
                    style::SetForegroundColor(rgb(cell.fg)),
                    style::SetBackgroundColor(rgb(cell.bg))
                )?;
                colors = Some((cell.fg, cell.bg));
            }
            write!(out, "{}", cell.ch)?;
            cursor_at = Some(i + 1);
        }
        self.out.write_all(out)?;
        self.out.flush()?;
        self.previous = next;
        Ok(())
    }
}
