mod cells;
mod display;
mod input;
mod library;
mod palette;
mod playback;
mod plot;
mod recording;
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

pub fn execute(input: Option<String>) -> Result<Output, Failure> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(Failure::new(
            "terminal_failed",
            "run isds scope --simulate or isds scope --input PATH with terminal input and output",
        ));
    }
    let stop = crate::interrupt::install()?;
    terminal::with_screen(io::stdout().lock(), |console| {
        if let Some(path) = input {
            let mut view = View::new(&[]);
            view.open_offline(path)?;
            return interact(
                None,
                console,
                stop,
                &mut view,
                &recording::Recorder::default(),
                0,
            );
        }
        let session = session_id()?;
        run(Simulator::new(session), session, console, stop).map(drop)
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
    session: u64,
    console: &mut impl Console,
    stop: &AtomicBool,
) -> Result<StreamStats, Failure> {
    source.capabilities().validate(SETTINGS)?;
    let mut view = View::new(source.capabilities().rates_hz);
    let recorder = recording::Recorder::default();
    let mut stream = Stream::new(recorder.wrap(source)).map_err(|e| {
        Failure::new(
            "source_failed",
            format!("cannot start acquisition worker: {e}"),
        )
    })?;
    let result = match stream.start(SETTINGS) {
        Err(error) => Err(stream_error(error)),
        Ok(()) => {
            let result = interact(
                Some(&mut stream),
                console,
                stop,
                &mut view,
                &recorder,
                session,
            );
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
    let finish = view
        .library
        .close(&recorder, result.is_ok() && !view.interrupted, stop);
    combine(result, finish).map(|_| stats)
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
    mut stream: Option<&mut Stream>,
    console: &mut impl Console,
    stop: &AtomicBool,
    view: &mut View,
    recorder: &recording::Recorder,
    session: u64,
) -> Result<(), Failure> {
    let mut input = input::Input::default();
    let mut active = SETTINGS;
    let mut painted_size = None;
    let mut next = Instant::now();
    let mut refresh = Refresh::new(next);
    while !stop.load(Ordering::Relaxed) {
        let busy = view.advance_playback()?;
        let now = Instant::now();
        if now >= next {
            view.library.check(recorder);
            if let Some(stream) = stream.as_deref_mut() {
                if view.player.is_none() {
                    view.configure(stream, &mut active)?;
                }
                // Drain while replaying, without mixing sources in live history.
                let Ok(delivery) = stream.take() else { break };
                if let Some(delivery) = delivery
                    && view.player.is_none()
                {
                    view.deliver(delivery)?;
                }
            }
            let size = console.size().map_err(terminal::error)?;
            if painted_size != Some(size) {
                input = input::Input::default();
                painted_size = Some(size);
            }
            if !cells::usable(size) {
                view.shrink();
            } else if view.tab == view::Tab::Recordings {
                library::clamp_scroll(&mut view.library, size);
            }
            let mut screen = display::render(view, size, refresh.fps);
            let live = screen.usable()
                && view.player.is_none()
                && !view.held
                && !view.waiting
                && !view.resuming
                && !view.pending()
                && !view.help
                && view.tab != view::Tab::Recordings
                && view.snapshot().is_some();
            input.targets = std::mem::take(&mut screen.targets);
            console.draw(screen).map_err(terminal::error)?;
            // Slow writes must not earn an immediate catch-up paint.
            let completed = Instant::now();
            refresh.completed(completed, live);
            next = completed + PERIOD;
        }
        if let Some(event) = console
            .wait(if busy {
                // Crossterm can expire a zero timeout before checking the tty.
                Duration::from_millis(1)
            } else {
                next.saturating_duration_since(Instant::now())
            })
            .map_err(terminal::error)?
        {
            if view.palette.is_some() {
                // A stale click or Enter can arrive before the next paint.
                view.library.check(recorder);
            }
            if painted_size.is_some_and(|size| !cells::usable(size)) {
                if view.palette.is_some() {
                    if input::interrupted(&event) {
                        view.interrupted = true;
                        break;
                    }
                    if input::escape_pressed(&event) {
                        view.palette = None;
                    }
                    continue;
                }
                if input::exit_requested(&event) {
                    view.interrupted = input::interrupted(&event);
                    break;
                }
                if view.library.recording() && input::record_requested(&event) {
                    view.library.requested = true;
                }
            } else if input.event(view, event) {
                view.interrupted = input::interrupted(&event);
                break;
            }
            if std::mem::take(&mut view.library.requested)
                && stream.is_some()
                && view.player.is_none()
            {
                view.library
                    .toggle(recorder, session, active, view.settings, stop);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
