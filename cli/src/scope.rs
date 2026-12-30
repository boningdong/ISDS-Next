mod cells;
mod display;
mod input;
mod library;
mod palette;
mod playback;
mod plot;
mod preferences;
use isds_instrument::recording;
mod session;
mod spectrum;
mod status;
mod style;
mod terminal;
mod view;

use crate::{arguments::Backend, failure::Failure, operation::Output};
use isds_acquisition::Settings;
use isds_session::{LiveHost, SharedClient, Source as Origin};
use std::io::{self, IsTerminal};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use terminal::Console;
use view::View;

pub const CHANNELS: &[u8] = &[1, 2];
const SETTINGS: Settings = Settings {
    rate_hz: 1_000_000,
    samples_per_channel: 16_000,
};
const PERIOD: Duration = Duration::from_nanos(33_333_334);
pub type Session = (Option<LiveHost>, SharedClient);

fn initial(source: Origin) -> Settings {
    match source {
        Origin::Simulator => SETTINGS,
        Origin::Device => {
            let preset = isds_device::CaptureSettings::default();
            Settings {
                rate_hz: preset.rate_hz,
                samples_per_channel: preset.samples_per_channel,
            }
        }
    }
}

pub fn execute(
    source: Backend,
    input: Option<String>,
    start: impl FnOnce(Origin, Settings) -> Result<Session, Failure>,
) -> Result<Output, Failure> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(Failure::new(
            "terminal_failed",
            "scope requires terminal input and output",
        ));
    }
    let stop = crate::interrupt::install()?;
    terminal::with_screen(io::stdout().lock(), |console| {
        if matches!(source, Backend::Replay) {
            let mut view = View::new(&[]);
            view.open_offline(input.ok_or_else(Failure::usage)?)?;
            return interact(None, console, stop, &mut view);
        }
        let source = source.live()?;
        run(start(source, initial(source))?, console, stop).map(drop)
    })?;
    Ok(Output::Interactive)
}

fn run(
    (host, client): Session,
    console: &mut impl Console,
    stop: &'static AtomicBool,
) -> Result<session::Counts, Failure> {
    let mut live = session::Live::new(client);
    let mut view = View::new(&[]);
    view.owner = host.is_some();
    view.device = live.client.identity().source == Origin::Device;
    if view.device {
        view.config.level_v = 1.;
    }
    let mut result = interact(Some(&mut live), console, stop, &mut view);
    let clean = result.is_ok() && !view.interrupted && !stop.load(Ordering::Relaxed);
    let recording = view.library.close(clean);
    if let Some(host) = host {
        result = crate::record::shutdown::combine(result, host.shutdown());
    } else if matches!(recording, Ok(Some(_))) {
        result = combine(result, live.health());
    }
    let healthy = result.is_ok() && !stop.load(Ordering::Relaxed);
    result = combine(
        result,
        recording.and_then(|pending| pending.map_or(Ok(()), |file| file.finish(healthy))),
    );
    if view.device
        && let Err(e) = &mut result
    {
        e.message
            .push_str("; device state uncertain; pause and check the scope before further use");
    }
    result.map(|()| live.counts)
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

#[derive(Default)]
struct Interaction {
    input: input::Input,
    painted_size: Option<(u16, u16)>,
    warned: bool,
}

fn interact(
    live: Option<&mut session::Live>,
    console: &mut impl Console,
    stop: &'static AtomicBool,
    view: &mut View,
) -> Result<(), Failure> {
    let mut preferences = preferences::Store::open(view);
    let result = event_loop(live, console, stop, view, &mut preferences);
    preferences.update(view, true);
    result
}

fn event_loop(
    mut live: Option<&mut session::Live>,
    console: &mut impl Console,
    stop: &'static AtomicBool,
    view: &mut View,
    preferences: &mut preferences::Store,
) -> Result<(), Failure> {
    let mut ui = Interaction::default();
    let mut style = style::Style::default();
    style.reduced_motion = std::env::var_os("NO_MOTION").is_some_and(|v| !v.is_empty());
    let mut next = Instant::now();
    let mut refresh = Refresh::new(next);
    let mut dirty = true;
    let mut painted_state = None;
    while !stop.load(Ordering::Relaxed) {
        let busy = view.advance_playback()?;
        let now = Instant::now();
        if now >= next {
            // Publish writer completion only with the next paint. Until then
            // Stop still targets the old worker and Reclaim keeps its grant.
            dirty |= view.library.recording();
            view.library.check();
            if let Some(session) = live.as_deref_mut() {
                session.refresh(view)?;
            }
            let size = console.size().map_err(terminal::error)?;
            if ui.painted_size != Some(size) {
                ui.input = input::Input::default();
                ui.painted_size = Some(size);
                dirty = true;
            }
            if !cells::usable(size) {
                view.shrink();
            } else if view.tab == view::Tab::Recordings {
                library::clamp_scroll(&mut view.library, size);
            }
            view.settings_expanded = size.1 >= 38;
            preferences.update(view, false);
            // Continue polling the owner even when a frozen display needs no paint.
            let state = (
                view.session
                    .as_ref()
                    .map(|s| (s.epoch, s.revision, s.latest_revision, s.pending)),
                view.player
                    .as_ref()
                    .map(|p| (p.transport.shown, p.transport.playing(), p.error.is_some())),
                view.preference_error,
                view.notice,
                view.snapshot().map(|a| a.frame.metadata().id),
            );
            if !dirty
                && (view.held || view.player.is_some())
                && !style.animating()
                && painted_state == Some(state)
            {
                next = Instant::now() + PERIOD;
                continue;
            }
            painted_state = Some(state);
            dirty = false;
            let mut screen = style.render(view, size, refresh.fps, now);
            let painting = screen.usable()
                && view.player.is_none()
                && !view.held
                && !view.waiting
                && !view.resuming
                && !view.pending()
                && !view.help
                && !view.confirming
                && view.tab != view::Tab::Recordings
                && view.snapshot().is_some();
            ui.input.targets = std::mem::take(&mut screen.targets);
            console.draw(screen).map_err(terminal::error)?;
            ui.warned = view.confirming && size.0 >= 23 && size.1 >= 2;
            let completed = Instant::now();
            refresh.completed(completed, painting);
            next = completed + PERIOD;
        }
        let timeout = if busy {
            Duration::from_millis(1)
        } else {
            next.saturating_duration_since(Instant::now())
        };
        let Some(event) = console.wait(timeout).map_err(terminal::error)? else {
            continue;
        };
        // A burst of keys may contain the entire edit between live paints.
        // Flush the empty field before typing and the draft before applying,
        // without advancing acquisition or the live refresh deadline.
        if let Some(draft) = &view.edit
            && !view.confirming
            && let crossterm::event::Event::Key(key) = &event
            && (draft.is_empty() || key.code == crossterm::event::KeyCode::Enter)
        {
            let size = console.size().map_err(terminal::error)?;
            if dirty || ui.painted_size != Some(size) {
                let mut preview = style.render(view, size, refresh.fps, Instant::now());
                ui.input.targets = std::mem::take(&mut preview.targets);
                console.draw(preview).map_err(terminal::error)?;
                ui.painted_size = Some(size);
            }
        }
        dirty = true;
        if ui.handle(event, live.as_deref_mut(), view, stop)? {
            break;
        }
    }
    Ok(())
}

impl Interaction {
    fn handle(
        &mut self,
        event: crossterm::event::Event,
        live: Option<&mut session::Live>,
        view: &mut View,
        stop: &'static AtomicBool,
    ) -> Result<bool, Failure> {
        if self.input.reclaim(&event) {
            if let Some(session) = live {
                session.reclaim(view)?;
            }
            return Ok(false);
        }
        if matches!(event, crossterm::event::Event::Key(_)) {
            view.notice = None;
        }
        if view.confirming {
            if input::escape_pressed(&event) {
                view.confirming = false;
                view.interrupted = false;
                self.warned = false;
            } else if self.warned && input::confirm(&event) {
                return Ok(true);
            }
            return Ok(false);
        }
        let interrupt = input::interrupted(&event);
        let quit = if self.painted_size.is_some_and(|size| !cells::usable(size)) {
            input::small(view, &event)
        } else {
            self.input.event(view, event)
        };
        if quit {
            view.interrupted = interrupt;
            if !view.owner {
                return Ok(true);
            }
            view.confirming = true;
            self.warned = false;
        }
        if std::mem::take(&mut view.library.requested)
            && let Some(session) = live
            && let Some(state) = &view.session
            && view.player.is_none()
        {
            view.library.toggle(
                session.client.identity(),
                state.rate_hz,
                state.pending || state.settings() != view.settings,
                stop,
            );
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests;
