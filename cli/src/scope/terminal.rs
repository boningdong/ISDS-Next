use super::{Failure, cells::Screen, combine};
use crossterm::{
    cursor,
    event::{self, Event},
    execute, style, terminal,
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
    ui: ratatui::Terminal<ratatui::backend::CrosstermBackend<io::BufWriter<W>>>,
    viewport: Option<ratatui::layout::Rect>,
    active: bool,
}

pub fn with_screen<W: Write>(
    out: W,
    body: impl FnOnce(&mut Terminal<W>) -> Result<(), Failure>,
) -> Result<(), Failure> {
    let ui = ratatui::Terminal::with_options(
        ratatui::backend::CrosstermBackend::new(io::BufWriter::new(out)),
        ratatui::TerminalOptions {
            viewport: ratatui::Viewport::Fixed(Default::default()),
        },
    )
    .map_err(error)?;
    terminal::enable_raw_mode().map_err(error)?;
    let mut term = Terminal {
        ui,
        active: true,
        viewport: None,
    };
    let result = execute!(
        term.ui.backend_mut(),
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
            execute!(self.ui.backend_mut(), event::DisableFocusChange),
            execute!(self.ui.backend_mut(), event::DisableMouseCapture),
            execute!(
                self.ui.backend_mut(),
                style::SetAttribute(style::Attribute::Reset)
            ),
            execute!(self.ui.backend_mut(), terminal::LeaveAlternateScreen),
            execute!(self.ui.backend_mut(), cursor::Show),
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

impl<W: Write> Console for Terminal<W> {
    fn size(&self) -> io::Result<(u16, u16)> {
        terminal::size()
    }
    fn wait(&mut self, timeout: Duration) -> io::Result<Option<Event>> {
        if event::poll(timeout)? {
            let event = event::read()?;
            if matches!(event, Event::Resize(..)) {
                self.viewport = None;
            }
            return Ok(Some(event));
        }
        Ok(None)
    }
    fn draw(&mut self, next: Screen) -> io::Result<()> {
        // Use the bounded frame size, including when resize events coalesce.
        // Terminal::clear would query the cursor on our keyboard input stream.
        if self.viewport != Some(next.buffer.area) {
            self.ui.resize(next.buffer.area)?;
            self.viewport = Some(next.buffer.area);
        }
        self.ui
            .draw(|frame| frame.render_widget(next, frame.area()))?;
        Ok(())
    }
}
