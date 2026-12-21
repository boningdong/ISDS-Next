mod cells;
mod display;
mod input;
mod palette;
mod plot;
mod spectrum;
mod terminal;
mod view;

use crate::{
    failure::Failure,
    operation::{Output, session_id},
};
use isds_acquisition::{Settings, Simulator, Source, Stream, StreamError, StreamStats};
use std::io::{self, IsTerminal};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use terminal::Console;
use view::View;

const SETTINGS: Settings = Settings {
    rate_hz: 1_000_000,
    samples_per_channel: 16_000,
};
const PERIOD: Duration = Duration::from_nanos(33_333_334);

pub fn execute() -> Result<Output, Failure> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(Failure::new(
            "terminal_failed",
            "run isds scope --simulate with terminal input and output",
        ));
    }
    let stop = crate::interrupt::install()?;
    let source = Simulator::new(session_id()?);
    terminal::with_screen(io::stdout().lock(), |console| {
        run(source, console, stop).map(drop)
    })?;
    Ok(Output::Interactive)
}

fn stream_error(error: StreamError) -> Failure {
    match error {
        StreamError::Source(e) => e.into(),
        StreamError::WorkerPanicked => Failure::new(
            "source_failed",
            "acquisition worker panicked; restart scope",
        ),
    }
}

fn run(
    source: impl Source + Send + 'static,
    console: &mut impl Console,
    stop: &AtomicBool,
) -> Result<StreamStats, Failure> {
    source.capabilities().validate(SETTINGS)?;
    let view = View::new(source.capabilities().rates_hz);
    let mut stream = Stream::new(source).map_err(|e| {
        Failure::new(
            "source_failed",
            format!("cannot start acquisition worker: {e}"),
        )
    })?;
    let result = match stream.start(SETTINGS) {
        Err(error) => Err(stream_error(error)),
        Ok(()) => {
            let result = interact(&mut stream, console, stop, view);
            combine(result, stream.stop().map_err(stream_error))
        }
    };
    let stats = stream.stats();
    let mut result = result;
    if let Some(error) = stats.cleanup_error {
        result = combine(result, Err(error.into()));
    }
    if stats.cleanup_panics > 0 {
        result = combine(
            result,
            Err(Failure::new("source_failed", "source cleanup panicked")),
        );
    }
    result.map(|_| stats)
}

fn combine(primary: Result<(), Failure>, cleanup: Result<(), Failure>) -> Result<(), Failure> {
    match (primary, cleanup) {
        (Err(first), Err(second)) => Err(first.with_cleanup(second)),
        (Err(e), _) | (_, Err(e)) => Err(e),
        _ => Ok(()),
    }
}

struct Refresh {
    since: Instant,
    painted: u32,
    fps: Option<f64>,
}

impl Refresh {
    fn new(since: Instant) -> Self {
        Self {
            since,
            painted: 0,
            fps: None,
        }
    }
    fn completed(&mut self, now: Instant, live: bool) {
        if !live {
            *self = Self::new(now);
            return;
        }
        self.painted += 1;
        let elapsed = now - self.since;
        if elapsed >= Duration::from_secs(1) {
            self.fps = Some(f64::from(self.painted) / elapsed.as_secs_f64());
            self.since = now;
            self.painted = 0;
        }
    }
}

fn interact(
    stream: &mut Stream,
    console: &mut impl Console,
    stop: &AtomicBool,
    mut view: View,
) -> Result<(), Failure> {
    let mut input = input::Input::default();
    let mut active = SETTINGS;
    let mut painted_size = None;
    let mut next = Instant::now();
    let mut refresh = Refresh::new(next);
    while !stop.load(Ordering::Relaxed) {
        let now = Instant::now();
        if now >= next {
            view.configure(stream, &mut active)?;
            // stop() returns the retained terminal error even after worker exit.
            let Ok(delivery) = stream.take() else { break };
            if let Some(delivery) = delivery {
                view.deliver(delivery)?;
            }
            let size = console.size().map_err(terminal::error)?;
            if painted_size != Some(size) {
                input = input::Input::default();
                painted_size = Some(size);
            }
            if !cells::usable(size) {
                view.palette = None;
            }
            let mut screen = display::render(&view, size, refresh.fps);
            let live = screen.usable()
                && !view.held
                && !view.waiting
                && !view.resuming
                && !view.pending()
                && !view.help
                && view.snapshot().is_some();
            input.targets = std::mem::take(&mut screen.targets);
            console.draw(screen).map_err(terminal::error)?;
            // Slow writes must not earn an immediate catch-up paint.
            let completed = Instant::now();
            refresh.completed(completed, live);
            next = completed + PERIOD;
        }
        if let Some(event) = console
            .wait(next.saturating_duration_since(Instant::now()))
            .map_err(terminal::error)?
        {
            if painted_size.is_some_and(|size| !cells::usable(size)) {
                if input::exit_requested(&event) {
                    break;
                }
                continue;
            }
            if input.event(&mut view, event) {
                break;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
