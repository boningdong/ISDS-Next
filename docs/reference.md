# ISDS Next technical reference

ISDS Next aims to bring the InstruStar ISDS205C USB oscilloscope to macOS, with a shared Rust engine for terminal and Android applications.
The `isds` CLI identifies sources, previews settings, captures and measures a single frame and explicitly records successive frames from a simulator or the ISDS205C(1.1) with descriptor revision `0x08`.
It also replays and measures recorded frames offline.
The [local session library](local-sessions.md) shares full-resolution captures, settings and revocable control among local desktop clients.
The CLI can attach to a running local session or perform a guarded standalone operation.
The [local MCP server](mcp.md) exposes the same session to automation clients over stdio.
The separate [desktop test harness](../harness/README.md) drives a packaged, device-disabled [Tauri desktop](../gui/README.md) in a private Linux display.

The ISDS205C is the only initial hardware target.
Each model will have a profile describing its capabilities, and related models can share a protocol driver.
The aim is to add future oscilloscopes, including other brands, without rewriting the analysis engine or interfaces.

## Run the standalone CLI offline

Follow the [macOS build instructions](#identify-on-apple-silicon-macos), then run these commands from the workspace root.
Keep `--simulate` on live commands for offline use: `scope` and `mcp` require an explicit source, `repeat` requires hardware and other live commands default to the device.
The [replay command](#replay-a-recording-offline) reads only a file and takes no `--simulate` flag.

```sh
./target/debug/isds --help
./target/debug/isds identify --simulate --json
./target/debug/isds settings --simulate --rate 4000000 --samples 800 --json
./target/debug/isds capture --simulate --rate 4000000 --samples 800 --json
./target/debug/isds measure --simulate --samples 1600 --channel 1 --json
```

Omit `--json` for human-readable output and indexed CSV capture.
The last command measures four periods of the [simulated PWM input](#simulate-a-frame-offline): expect 2,500 Hz, duty 0.4 and 3.3 V peak-to-peak.
With no running session, capture and measure each acquire one new frame and release the source before printing.
Neither command records to disk.

### Read and change a shared session

Live commands use the [local reservation and runtime directory](local-sessions.md#ownership), including a separate simulator lock.
When a session owns the source, `identify` reads its capture capabilities and `capture` and `measure` read its latest retained frame.
Supplied sampling flags must match that frame's requested settings.
Failed attachment never opens another source.
`settings` remains a local preview.
Live `scope`, `record` and `mcp` share the same session for a given source.

Start `./target/debug/isds record --simulate --output shared.isds` in one terminal with a new destination.
In another terminal use these commands, then press Ctrl-C in the first terminal to finish:

```sh
./target/debug/isds inspect --simulate --json
./target/debug/isds configure --simulate --rate 1000000 --samples 1600 --json
./target/debug/isds capture --simulate --json
```

`inspect` and `configure` require an existing session.
Both return `session`, `capabilities`, `controller` (zero when free), control `epoch`, `accepted` settings, `revision`, `pending`, `fault`, `oldest`, `latest`, `latest_revision` and the latest `capture_id` (null before the first frame).
IDs, counters and revisions are decimal strings.
`configure` requires at least one sampling flag, keeps omitted fields from one snapshot and sends one operator write.
Acceptance precedes application: compare the frame's `revision`, `requested` and `applied` before interpreting it.
If another controller holds permission or the request races another change, inspect again before deciding whether to retry.

For comparison across clients, pass all three fields of a retained `capture_id` to both commands, for example `capture --simulate --capture-id simulated:123:5 --json` and `measure --simulate --capture-id simulated:123:5 --channel 1 --json`.
Replace `123:5` with the actual session and one-based number, both unsigned decimal 64-bit integers.
Use origin `device` without `--simulate` for a device session.
Exact reads require the original session, accept no sampling flags and never substitute a later frame.
History is bounded; read promptly.

### Connect an MCP client

Configure a trusted local stdio client to launch the absolute path to `target/debug/isds` with arguments `["mcp", "--simulate"]`.
The first long-running process starts acquisition immediately.
No provider key, installed service or TCP listener is needed.
Use `status` to find a retained capture ID, or `claim` to take settings control without prompting.
See [MCP tools, permissions and shutdown](mcp.md) before allowing a client to make changes.

### Watch the simulated scope

After `cargo build --workspace --locked`, run this in a UTF-8 terminal with interactive input and output:

```sh
./target/debug/isds scope --simulate
```

Choose exactly one: `--simulate`, [offline playback](#play-a-recording-in-the-terminal) with `--input PATH`, or [raw device input](#raw-device-input) with `--device`.
Only the last selection attempts hardware access.
Viewing alone creates no recording; the [local session](local-sessions.md#paths-and-trust) uses a private lock and temporary discovery files.
The first long-running process hosts acquisition (`Owner`); another terminal joins as `Attached` without changing the rate or length.
`Accepted` shows shared settings; `pending` indicates the newest capture does not yet reflect them or a change is queued.
`Shown` identifies the displayed capture and its own rate and length, even while frozen or viewing history.
Use the complete `simulated:SESSION:NUMBER` from this row with [CLI exact reads](#read-and-change-a-shared-session) before the server evicts the capture.

`Operator` means operators can request settings changes.
An AI peer can claim exclusive control without a prompt.
While `AI #N` is visible, rate changes are locked; local trigger, inspection and recording remain available.
Press Ctrl-G or click Reclaim to revoke that grant immediately, including in help or search.
Already accepted changes stand; another controller or revision invalidates an outstanding local draft.
Review any rejection and repeat a change explicitly if still needed.
See [control policy](local-sessions.md#read-and-write-policy) for the 30-second expiry.

When the owner quits, press Y after the warning to end the shared session, or Esc to cancel.
Enlarge a tiny window if necessary to read and confirm.
Attached quit leaves the host running.
On shutdown or connection loss, attachments exit with a diagnostic; start a fresh session explicitly.
External SIGINT interrupts without an interactive prompt.

Use a true-color terminal with a font or fallback supporting Braille dots, arrows and box drawing.
Crossterm honors `NO_COLOR`; remove it from the environment to see the amber CH1 and cyan CH2 traces.
In Settings, click Top, Sidebar or On plot to choose a layout.
Top puts channel controls above the plot and measurements in a table below; Sidebar (default) groups controls with readings on the right; On plot puts controls above and readings inside the plot.
At 80–107 columns sidebar controls move below the plot.
Click Overlay or Split to change the trace arrangement independently.
Split gives each lane four vertical divisions; overlay shares eight divisions with independent channel scales and positions.
The overlay voltage labels follow the trigger source, identified on the right.
Light dots mark a character cell containing both traces; their dot patterns are combined.
Resize to at least 80 columns and 24 rows to leave the small-window prompt.
The display uses at most 512 columns by 256 rows and inherits your terminal font size.
At 28 rows the menu adds space for capture details; tall views add Status at 34 rows and expand Settings by default at 38.
Wide Spectrum keeps Status even at 24 rows.
Time Overview shows the whole capture when both traces fit; the shaded band follows the detail window.

#### Settings and appearance

Press F10 or click Settings to expand or collapse the panel on Scope.
On short screens it can cover the lower controls until closed.
While editing the trigger level, overlapping Settings collapse temporarily so the draft and caret stay visible through resize.
Enter applies a valid draft and Esc cancels; both restore the previous expansion choice.
Press `p` to open Settings with keyboard focus, ↑/↓ or Tab to select a row, Enter to change it and Esc to close.
On Border, `b` selects the panel to change; on Tint, ←/→ adjusts strength.
The following shortcuts also work with the panel closed.

| Key       | Appearance control                                                        |
| --------- | ------------------------------------------------------------------------- |
| F3        | Cycle all outlines: Rounded, Square, Double. Clears panel overrides.       |
| F5 or F4  | Cycle Slanted, Rounded and Square titles independently of the outlines.    |
| F6        | Switch Nerd Font icons to Classic Unicode symbols or back.                 |
| F8 / F9   | Cycle the trigger line and voltage marker independently.                   |
| `i`       | Toggle channel tint, initially off. First use selects 3%.                  |
| `,` / `.` | Decrease or increase tint from off through 1–20%.                         |
| `n`       | Toggle the 180 ms tab and command transitions.                             |

RX23 is the only theme.
Click a panel corner to override its outline, or click the value beside a setting to change it.
If glyphs are missing, press F6 for Classic and F5 twice from the Slanted default for Square titles.
Set `NO_MOTION=1` to suppress animations regardless of the saved choice.
Appearance changes replace `$HOME/.isds-appearance.json` atomically; layout, capture settings and session state stay separate.
An unreadable or invalid file leaves the defaults in effect.
If saving fails, the change still applies locally; check that HOME is absolute and writable, then change a setting to retry.

#### Scope controls

| Keys            | Action                                                        |
| --------------- | ------------------------------------------------------------- |
| `V`             | Cycle Scope, Spectrum and Recordings.                        |
| `R`             | Start or stop recording both live channels to disk.          |
| `1` / `2`       | Select the channel for position and voltage changes.          |
| `L` / `M`       | Cycle layouts A/B/C or toggle split and overlay.             |
| `↑` / `↓`       | Move it in quarter divisions, up to two either way.           |
| `=` / `-`       | Increase / decrease time per division for both traces.        |
| `+` / `_`       | Increase / decrease volts per division for the selected lane. |
| `f`             | Cycle shared sampling frequency: 1, 4, 8, 16, 48 MSa/s.       |
| `g` / `s` / `t` | Cycle trigger mode, source or edge, respectively.              |
| `[` / `]`       | Lower / raise trigger level by 0.05 V.                        |
| `e`             | Edit volts; Enter applies, Esc cancels, Backspace deletes.      |
| `←` / `→`       | Move time zero by two percentage points within 0–100%.        |
| `0`             | Center time zero at 50%.                                      |
| `a`             | Arm Single again.                                             |
| Space           | Freeze the display or resume at the latest capture.           |
| PgUp / PgDn     | Inspect older / newer captures in memory.                     |
| `C` / Tab / Esc | Toggle cursors, switch A/B, or hide cursors.                  |
| Shift `←` / `→` | Move the active cursor by 1% of the visible span.             |
| `?` / Esc       | Open help / close help.                                       |
| `:`             | Search commands for this view by shortcut or name.            |
| Ctrl-G          | Reclaim settings control from the displayed AI peer.          |
| `q` or Ctrl-C   | Request quit; live owners confirm with Y or cancel with Esc.  |

Space, `g` and `a` act once per key press when the terminal identifies repeat events.
Terminals that send repeated presses without identifying them cannot distinguish a held key from separate presses.
In Status, `Freeze` means the display is held; the footer shows the available action (`Space Resume` while held).

Click a tab in the header, press `V`, or run Next view from Commands.
Spectrum shares the selected channel (`1`/`2`), sample rate (`f`), freeze and history with Scope.
Click the channel or span buttons, or use `=` / `-` in Spectrum to increase or decrease the span through 10, 25 (default) and 50 kHz.
Scope layout, cursors, trigger and zoom are preserved.

Spectrum runs the [rectangular FFT](#frequency-spectrum) over the displayed capture on each channel.
Only the selected capture's two transforms are cached, outside the history payload budget, with up to 32,769 bins each plus temporary work buffers during analysis.
The plot omits DC, shows the tallest bin per column from −70 to +10 dBV and caps larger amplitudes at the top.
The table covers the entire capture regardless of span.
Bin spacing shows the sampling rate divided by the frame length in Hz/bin, rounded to at most five decimal places or shown in scientific notation to fit the sidebar.
Fundamental uses complete pulse cycles; Peak, Harmonic 2 and Harmonic 3 show peak dBV relative to 1 V at the nearest bins to that frequency and its next two multiples (halfway rounds up).
F0 marks the fundamental bin; otherwise Peak marks the strongest visible bin when available.
Off-bin tones spread across bins and may read low.
Missing cycles, zero magnitude and unresolved or above-Nyquist harmonics give `—`.
For odd sample counts, rounding up at Nyquist would exceed the final FFT bin, so that amplitude is unavailable even when the pulse frequency is known.
At 48 MSa/s a frame spans less than one simulated pulse cycle.
Clipping is unverified and simulated readings do not establish hardware accuracy.

Click Commands or type `:` to search without leaving the trace.
Type up to 40 printable ASCII characters, including spaces and `q`; matching ignores case.
Backspace deletes a character, ↑ and ↓ select a result, and Enter or a click runs it.
Esc closes the palette without applying a command; Ctrl-C still requests quit.
Shrinking below 80×24 dismisses the palette unless opened during recording.
In that case, Esc closes search even at small sizes.
If a write fails while searching, the query stays in the palette and commands are disabled until Esc.
Open Recordings for details or explicitly retry with `R` after closing search.

Click the rate, mode, source or edge to cycle choices, and the minus/plus or arrow buttons to step values.
Click a channel title or control to select its keyboard target while preserving the trigger source.
Drag the violet voltage label or marker vertically in the source lane, or click the level to enter up to eight decimal characters (rounded to hundredths and limited to ±10 V, or ±100 V at ×10).
An arrow points to off-screen levels; dragging still works with the line hidden.
Drag `▼` horizontally, or click the pre-trigger percentage to center it.
Click Live/Freeze to toggle hold and Arm to rearm Single.

Mouse input depends on terminal mouse reporting and uses whole character cells.
Native text selection may require a terminal-specific override.
If a release outside the window or a focus change goes unreported, press Esc to cancel the drag.
Use the characters your terminal sends: Shift with `=` / `-` usually sends `+` / `_`; a terminal that sends only the unshifted character cannot distinguish the two shortcuts.

#### Record from any tab

Launch in a trusted, stable local directory with hard links and sufficient free space.
Press `r` or `R`, click Record, or choose Start recording in Commands to start immediately.
The recording is saved as `./capture-<session>-<sequence>.isds` in the current directory.
The footer shows the path when it fits, shortening it to the capture number or omitting it to keep the selected channel, shown settings and controls visible.
The shared session ID is printed in hexadecimal in filenames; each terminal numbers its own attempts.
If terminals in the same directory choose the same name, retry for a new sequence number.
Existing files are never replaced.

The timer shows host minutes, seconds and tenths.
An additional observer uses one session slot and starts after the latest ID at its first inspection.
It saves consecutive full frames before display replacement, even while waiting for a trigger, inspecting history, frozen, resized or on another tab.
Resume to apply a pending local rate edit before starting.
The local rate selector locks during recording; changes from other clients are preserved per frame and clips with different rates show “Mixed rates”.
Allow about 16 MB/s at the default cadence and more for longer frames.
If the observer cannot keep up with [server retention](local-sessions.md#reading-captures), fails to make progress for 15 seconds plus an outstanding exchange, or loses the session, the recording fails visibly.

Press `R` again or click Stop to finish and keep watching live.
During “Stopping”, the writer completes the current append, takes a final latest ID and drains through that frame before publishing.
You can still reclaim control while it drains or writes; a blocked local write can delay exit.
If recording ends while Commands is open, the search keeps your text and shows the result.
Press Esc and reopen Commands for fresh actions.
After a recording failure, wait for the error to appear before pressing `R` to retry.
Below 80×24, `R` can only stop.
Recordings lists committed files from this session newest first; use ↑/↓ to select.
Files remain after exit; reopen them with interactive playback or [CLI replay](#replay-a-recording-offline).
Normal quit finishes a healthy nonempty recording after successful owner shutdown or an attached health check.
Confirmed raw Ctrl-C, SIGINT or a source or terminal error before finish aborts an open recording.
Empty intervals and failed writes are reported; see Recordings for details and retry with `R`.
An outstanding recording error is reported on exit.
Once finish starts, check the actual destination: even a staging cleanup error can follow [successful publication](recording.md#publishing-a-file).

#### Raw device input

Run `./target/release/isds scope --device` to start or join a device session.
Use the same software version on the host and attached terminals.
The shared host holds one exclusive reservation across pulls, including while frozen or replaying a saved clip.
Each pull opens the port, requests both channels at the shared session rate (default 1 MSa/s) with 16,384 retained samples each, then attempts shutdown and release.
The [desktop selector](../gui/README.md) and shared session support 1, 4, 8, 16 and 48 MSa/s requests; the terminal device view follows the session and standalone capture stays at 1 MSa/s.
The first failure ends the session without retry or fallback.
Exit waits for any synchronous transfer and cleanup, which can delay terminal restoration.
On failure preserve the diagnostic and pause for an operator to check device state before further use.

The device uses a fixed wide gain and DC coupling request; other hardware gains and rates have not been qualified.
`Req` shows the requested rate; fps counts completed live paints.
The applied rate, gain, coupling, absolute sample index and continuity are unconfirmed.
Host elapsed time measures acquisition work, not sample spacing.
`Est V` uses the factory coefficients from that pull's revision 08 descriptor and the requested gain words for each channel.
These are estimates, with no independent accuracy guarantee.
Press `1` or `2` then `x`, or click the channel's probe factor, to match a ×1 (default) or ×10 probe.
This changes the displayed tip voltage, volts/div and corresponding trigger level locally, including on held captures.
`+`/`_`, `=`/`-`, position, overview and pretrigger change the display only.
The initial trigger is Auto, CH1 rising at 1 V.
Use the [trigger controls](#trigger-on-delivered-samples) to search delivered frames independently; Single holds the first matching delivery until rearmed.
Time, pulse measurements, cursors and FFT assume the requested clock and adjacent samples inside a frame.
Unknown gaps can distort these values; no edge or measurement spans successive pulls.
`Rail` warns about possible saturation at code 0 or 255.
Frequency and duty need complete cycles spanning at least three ADC codes.

If either channel lacks a valid factory scale, both use raw ADC codes.
Recording always saves the original ADC codes without the live conversion or probe factors, so device recordings also use this fallback.
The fallback plot uses zero-based indices within each capture and a fixed ADC scale.
Use `=`/`-` for samples per division, ←/→ to move the midpoint, `1`/`2` for channel focus and ↑/↓ for position.
`C` shows A and B indices and signed B minus A in codes for the selected channel.
`Tab` switches cursors and Shift arrows move the active one.
Peak-to-peak and mean use both complete channel buffers independently.
In raw mode voltage, pulse timing, triggering and FFT are unavailable.
Layouts, overlay, freeze, history and explicit recording work as above.
The 32-capture history holds at most 1,048,576 raw sample bytes, excluding the worker, delivery slot, replay, metadata, analysis and screen buffers.

#### Play a recording in the terminal

After Stop, press Enter on the selected file in Recordings or click Replay in Scope.
For a separate offline session run `./target/debug/isds scope --input example.isds` in a terminal.
Use a stable, unchanged local regular file under the [same filename rules](recording.md#publishing-a-file).
The entire recording is checked before the first frame appears.
The display requires channels 1 and 2 in every frame; for other channel sets use CLI replay.

Replay opens paused at frame 1.
The footer shows the file or capture name and one-based position; `#` identifies the original capture.
Space plays or pauses across tabs, advancing one frame about every 150 ms (slower on a busy terminal).
Playback stops on the last frame; Space there starts again at the first.
This is a viewing cadence independent of the sampling clock.
In Scope or Spectrum use PgUp/PgDn for one step or Home/End for the first/last frame.
Click or drag Frame in Scope to seek.
Drag ▼ or press ←/→ to reposition the midpoint, `0` to center.
For voltage frames the plot locates each sample by its time relative to that midpoint, even when the visible span covers a fraction of a sample interval.
For cursor readouts, the cursor and origin positions round separately to the nearest sample slot, with ties rounded up.
Shift arrows move cursors independently.
Rate and trigger settings are read-only during replay.
In a live session `R` returns to the original source and resumes with its live settings.
Offline sessions have no live source or recording controls.
Press `q` to quit, including during validation.

Readings and Spectrum use the entire selected frame.
ADC frames use the same sample-index axes and code cursors as [raw device input](#raw-device-input), regardless of the requested rate.
On voltage frames `Hz?` means the time axis uses the requested rate as a nominal scale; the clock is unconfirmed.
The preceding boundary is separate from gaps or unknown continuity within a frame.
Unavailable measurements show a dash; recorded frames are never joined.
The [seek index](recording.md) uses at most 512 KiB.
Playback retains one selected frame and its analysis in addition to bounded decoder, temporary render and FFT storage and any existing live history.
Validation and long seeks yield between batches of records; a blocked local read can delay exit.

#### Read the simulated display

A new TUI-owned [simulator](#simulate-a-frame-offline) starts with 16,000 samples per channel, initially 40 PWM cycles at 1 MSa/s.
The [shared trigger](#trigger-on-delivered-samples) starts in Auto at 1.65 V on CH1 rising with zero hysteresis.
The first confirmed edge qualifies a capture.
For more pre-trigger history, the plot searches again from one sample before the midpoint with fresh priming, using the first decision edge if this search misses.
Both traces share that zero and ten divisions of time.
The scope leaves unavailable portions blank and marks the span `partial`.
At 48 MSa/s even the shortest span exceeds the 333 µs capture, which can miss an edge and cannot contain a full PWM cycle.

On a miss, Auto runs freely with the frame midpoint as zero.
The plot labels zero as `edge` or `midpoint` using the displayed capture, including in history.
Normal and armed Single wait for an edge and retain any previous capture.
Single freezes its first qualifying capture.
While frozen, rate and detector edits are pending until resume, rearm or a mode change, which also resumes acquisition display.
The trigger controls and level guide preview the requested settings; `Shown` identifies the retained frame's rate, source, edge and level.
Scale, position, timebase and time zero adjust the view immediately.

The [measurements](#measure-a-frame-offline) cover the entire displayed capture at original resolution, even when zoomed or frozen.
Duty is the fraction above the measured midpoint over complete cycles, including on the RC response.
A dash indicates unavailable pulse data; clipping is unverified.
For comparison run `./target/debug/isds measure --simulate --samples 16000 --channel 2 --json`.

Press `C` to show A and B at 30% and 50% of the plot.
The solid guide and first letter of the cursor row identify the active cursor.
Zoom in with `-` or out with `=` (50–1000 µs/div); both cursors keep their percentages.
Δt measures absolute separation between the nearest original samples on the selected channel, even when both guides share a terminal cell.
1/Δt is reciprocal separation, independent of the signal frequency.
Coincident samples give zero time and no reciprocal; a cursor in a blank margin makes both values unavailable (`—`).
Shift arrows require a terminal that reports the modifier; ordinary arrows move time zero.

The [session worker](local-sessions.md#shared-acquisition) keeps running during freeze.
The scope takes the newest available frame and skips older ones, without joining frames.
History keeps the last 32 accepted captures in RAM, evicting the oldest first.
Page Up holds an older capture when available; History shows the position from oldest to newest and `#` identifies the capture.
Page Down stops at the newest capture (Frozen).
While inspecting or frozen, incoming deliveries are drained and discarded, so the selection stays stable.
Space returns to live acquisition; the retained capture remains visible until a new one qualifies.
History disappears on exit and never writes a recording.
At two channels × 16,000 samples × 8 bytes, history holds at most 8,192,000 bytes of sample payload, including the selected frame.
At 65,536 samples the 32-entry display history holds up to 32 MiB of sample payload.
Budget separately for one incoming frame, an optional observer's current frame and replaceable display slot (up to 1 MiB each), recording encoder, replay, metadata, analysis, terminal buffers and [shared session storage](local-sessions.md#shared-operations-api-1).
The fps counter measures completed live paints over host time, capped at 30 per second independently of simulator sample spacing.
On a source error the scope exits and reports the failure after cleanup.
Quit normally or use SIGINT to let the scope restore the terminal.
Forced termination or loss of the terminal can prevent restoration.

For terminal integration tests, `cargo test --release --locked -p isds --bin isds --no-run` prints the test executable path.
Run that executable with `--ignored --exact scope::tests::pty::exercise --nocapture` on a disposable pseudo-terminal, with stderr captured separately.
Set `ISDS_PTY_CASE` to `setup`, `mouse_setup`, `mouse_cleanup`, `start`, `configure`, `read`, `record_read`, `draw`, `spectrum_draw`, `unwind`, `disconnect`, `held`, `stop` or `cost`.
The same **test executable** has an injected owner for raw cases; never substitute the production binary.
Use a fresh, short, absolute, symlink-free private directory as both `HOME` and the working directory for each run.
Confirm owner `q` and raw Ctrl-C with `Y` only after observing “End shared session?”.
Before executing raw cases, verify the test starter calls `isds_session::fixture::raw` with synthetic data and has no route to the production device factory.
`raw_cost` uses the cost sequence below; `raw_quit`, `raw_sim` and `raw_resize` end with `q`.
For `raw_ctrl` and `raw_sig` freeze then interrupt with Ctrl-C or SIGINT.
`raw_busy`, `raw_missing`, `raw_file`, `raw_read` and `raw_draw` fail without input; run `raw_redirect` with redirected streams instead of a terminal.
`raw_record` and `raw_finish` accept `R` to start, then `R` to finish or `q` to save and quit; interrupt during `raw_abort`.
`raw_fail`, `raw_hold_fail` and `raw_replay_fail` disconnect on pull 50 and report a stop timeout.
Start recording, freeze, or record a short clip and open it before that pull, respectively.
For `record_read` use an empty temporary working directory and send `R` after startup, before the read fault at 600 ms.
For `spectrum_draw`, send `v` after startup to inject a failure drawing Spectrum.
For `held` send `C` and Page Up after several paints, before the injected disconnect at pull 40; verify History and the cursor row appear before failure.
For `stop` or `mouse_cleanup` send `q` after startup; for `configure` send `f`.
The mouse cases simulate a writer failure after enabling mouse reports or during their removal; check the remaining cleanup attempts separately.
For `cost` use 120×30, send Space at 5 and 10 seconds and `q` at 30 seconds; the test delays draws by 100 ms from seconds 15 to 25.
The harness checks expected errors and emits timing data on successful runs.
For `record_stop_fail`, start recording and confirm normal quit to inject a shutdown failure.
For `append_fail`, the second append fails until a `retry` marker exists in the temporary directory.
For `stall`, start recording, wait for the `held` marker and request Stop.
Use the same test executable with `--ignored --exact scope::tests::shared::controller --nocapture` in the same simulator home for the AI peer.
Send `claim` on its stdin, reclaim in the terminal, then send `write` and verify stale control while the writer is blocked.
Create `released` in the temporary directory within eight seconds to unblock it; waiting beyond retention should produce explicit eviction.
The peer also accepts `inspect` and `release`; close stdin to disconnect.
Compare terminal settings and screen restoration before and after each case.

To check simultaneous keyboard input and resize on macOS, use Python 3.11 or later with its standard library:

```sh
cargo build --release --locked -p isds
python3 cli/tests/resize.py target/release/isds
```

This launches the simulator repeatedly on the same disposable pseudo-terminal.
Each round queues `q`, raw Ctrl-C and a single timebase change in separate sessions during rapid resize.
The parent enforces a three-second deadline, verifies terminal restoration after each exit and kills a stalled child.
Use `--rounds N` to change the default ten rounds.

Use `isds COMMAND` followed by separate options, each at most once.
`identify` reports the source and advertised rates; use JSON for the driver's capture limits.
`settings` validates and previews a request without opening hardware or changing subsequent commands.
Pass `--rate HZ` and `--samples COUNT` directly to `settings`, `capture`, `measure` or `record`.
Both channels share the rate (default 1,000,000 Sa/s) and length (default 16,384 samples per channel).
Only the defaults are available for [physical capture](#capture-a-raw-frame); actual device compatibility is checked during acquisition.
`measure` takes an optional `--channel ID` (default first) and [analyzes the full interval](#measure-a-frame-offline).
Physical measurements are statistics in ADC codes with unverified clock, continuity, gain and coupling.
Use unsigned decimal integers (32-bit rate, platform-sized count, 8-bit channel).

### Record explicitly

Choose a **new** UTF-8 file path in a trusted directory with enough space and hard-link support.
Prefix a filename starting with `-` with `./`.
End the path with a filename; a trailing slash, `/.` or `/..` is invalid.
Names of the form `.isds-` followed by exactly 16 hexadecimal digits and `.partial` are reserved for staging, ignoring ASCII case.
These path errors return `invalid_arguments` before recording starts.
For example, record three frames of both simulated channels:

```sh
./target/debug/isds record --simulate --output example.isds --frames 3 --rate 4000000 --samples 800 --json
```

`--frames` accepts a positive unsigned 64-bit decimal count.
Omit it to run until Ctrl-C or failure, potentially filling the disk.
The first recorder hosts [paced acquisition](local-sessions.md#shared-acquisition) and saves from capture 1.
An attached recorder starts immediately after the latest number at its initial inspection.
Each default simulated frame uses about 256 KiB.
Recorders request consecutive IDs independently of display refresh.
Slow storage can let the writer fall behind the bounded history: eviction (`capture_expired`) or 15 seconds without a new frame (`session_timeout`, plus an outstanding exchange) aborts the save.
Explicit sampling flags constrain every stored request and the accepted settings on attachment.
Conflicts abort the save with `settings_conflict`; omit flags to follow changes without mutating the session.
The interactive scope also records on explicit request.

Ctrl-C requests a graceful stop after any current read and write.
Completing the frame limit takes precedence over a simultaneous stop request.
Stopping before the first frame returns `interrupted`.
Stopping an attached recorder leaves the host running.
Stopping the host ends the session; attached recorders still reading fail without switching sources.
Allow time for source shutdown, file synchronization and final publication.
Without `--simulate`, the device host holds the exclusive lock across repeated captures, reopening the port for each.
Repeated physical capture, applied settings and continuity remain unverified.
The first acquisition or shutdown failure ends the run without publishing it.

The [v1 binary format and Rust reader](recording.md) preserve full-resolution samples, settings, timing, capture IDs and gaps.
The final name appears only after successful completion; existing entries are never replaced.
A crash can leave a hidden staging file matching the reserved pattern above.
Treat it as uncommitted even if its contents appear complete.
Check the destination after a reporting error or staging cleanup error: the recording can already be committed.

### Replay a recording offline

Choose a new output name for this example, then inspect the second frame and measure the first:

```sh
./target/debug/isds record --simulate --output example.isds --frames 3 --samples 1600
./target/debug/isds replay --input example.isds --frame 2 --json
./target/debug/isds replay --input example.isds --measure --channel 1 --json
```

Use a stable local regular file with the same [filename rules](#record-explicitly) as `record`.
Never use an abandoned staging file, even under an alias.
Each request reads the entire [v1 recording](recording.md) through its end marker and EOF before returning a result.
Concurrent modification is unsupported.
Memory use is bounded by frame size; selection time grows with recording length.
Unsupported versions fail without migration.

`--frame` is a positive unsigned 64-bit position starting at 1 (the default), independent of the original capture number.
By default, replay returns all channels at full resolution.
Omit `--json` for an indexed CSV with channel IDs and units, or a plain measurement report.
`--measure` uses the same full-frame analysis as `measure`; `--channel ID` selects by stored ID, defaulting to the first stored channel.
An internal gap prevents measurement, while a preceding gap separates frames.
Replay preserves unknown timing and raw ADC units.
Replay accepts no live settings or recording options and never opens a device or saves a recording.

### JSON version 1

Except for `mcp` and `repeat`, an exact `--json` token requests one newline-terminated object on stdout, including on argument errors.
`repeat` rejects that flag with a usage diagnostic on stderr.
`mcp` rejects that flag and reserves stdout for MCP messages even on startup failure.
Diagnostics and optional USB traces use stderr.
Each object has `version` (1), `command` (`identify`, `settings`, `inspect`, `configure`, `capture`, `measure`, `record`, `replay`, `scope` or `help`), `source` (`simulated`, `device` or `replay`), `ok` (boolean) and either `result` or `error`.
`scope --json` returns an argument error before terminal setup.
Undetermined command or source is null; `-h` and `--help` return `result.usage` with null source.

- Identification returns `model`, `channel_ids`, `advertised_hz`, `capture_rates_hz`, `min_samples` and `max_samples` per channel.
  Attached device sessions expose capture limits only; `model` and `advertised_hz` are null.
- Settings returns `channel_ids` and `requested` with `rate_hz` and `samples_per_channel`.
- Record returns `path`, `format_version` (1), `frames` (actual count as a decimal string), `stop_reason` (`limit` or `user`), `channel_ids` and `requested`.
  `requested` describes the first stored frame; `mixed_settings: true` appears if later requests differ.
  Frame numbers start at one in a fresh session and can be higher on attachment.
- Capture and measure include `capture_id` (`origin`, random session and sequential number as decimal strings in `session` and `number`), `requested`, `applied`, `first_index`, `host_elapsed_us`, `preceding` and `within`.
  Standalone reads start at `"1"`; attached reads include the frame's settings `revision`.
  Unknown settings, index or host duration are null.
  Host time measures acquisition work, never the sample interval.
  `preceding` is `first`, `continuous`, `discontinuity` or `unknown`; `within` is `continuous`, `unknown` or an object with `breaks` listing first indices after gaps.
- Capture includes `channels`, each with `id`, `label`, `unit` (`V` or `adc_code`), input `requested` and `applied` (`gain` and `coupling`, or null when absent), and `samples` in acquisition order.
- Measure returns the selected `channel` without samples and a `measurement` object.
  `interval` is `[start,end)` in frame-local sample indices.
  `statistics` contains `unit`, `mean`, `peak_to_peak` and `rms` including DC.
  `quality` reports `clipping` (`unknown`, `clear` or `clipped`), `rail_hit`, `continuity_unknown` and `clock_unconfirmed`.
  `pulse` contains `frequency_hz`, `period_seconds`, `high_seconds` and fractional `duty`, or `unavailable` with `raw_codes`, `unknown_continuity`, `unconfirmed_clock`, `insufficient_samples`, `flat` or `insufficient_edges`.
  A missing pulse still permits successful statistics.
- Replay sets both `command` and `source` to `replay`.
  Its capture or measurement result keeps the original `capture_id` including `origin` and adds `format_version` (1), `frame` (position) and `frames` (total), both counts as decimal strings.
  `host_elapsed` is null or an exact duration with decimal-string `seconds` and integer `nanoseconds` within the second.
  `host_elapsed_us` drops fractional microseconds and is null when unknown or too large for u64.

### Errors and exit status

`error.code` identifies the primary cause and `error.message` gives human guidance.
Optional `phases` lists operation context from outermost to innermost and `cleanup` lists secondary error objects.
Use the code for scripts; messages may change.
Plain command failures print only on stderr.

| Exit | Meaning                   | Codes                                                                                       |
| ---- | ------------------------- | ------------------------------------------------------------------------------------------- |
| 0    | Success                   | No error                                                                                    |
| 1    | Discovery or ownership    | `ownership_failed`, `device_busy`, `device_missing`, `wrong_mode`, `multiple_devices`         |
| 1    | Transport                 | `usb_failed`, `timeout`, `short_transfer`, `interrupted`, `disconnected`                       |
| 1    | Compatibility or protocol | `invalid_echo`, `unsupported_revision`, `invalid_layout`, `unsupported_gain`, `invalid_ack`    |
| 1    | Processing                | `source_failed`, `invalid_frame`, `measurement_failed`                                        |
| 1    | Interactive terminal      | `terminal_failed` (plain stderr diagnostic)                                                  |
| 1    | Recording                 | `recording_exists`, `recording_io`, `recording_limit`, `recording_invalid`, `interrupted`    |
| 1    | Replay version or EOF     | `recording_unsupported_version`, `recording_incomplete`                                      |
| 2    | Syntax or integer overflow | `invalid_arguments`                                                                          |
| 3    | Unsupported choice        | `unsupported_settings`                                                                      |
| 4    | Stdout write or flush     | `output_failed` on stderr when possible; discard stdout even if it appears complete           |

Replay shares recording I/O, size limit and invalid data codes.
Session errors exit 1: `session_busy`, `session_unavailable`, `session_unsafe_path`, `session_conflict`, `session_access`, `session_malformed`, `session_incompatible`, `session_timeout`, `session_lost`, `session_ending`, `session_io`, `session_failed` and `session_exhausted`.
Read and write conflicts also exit 1: `capture_unavailable`, `capture_expired`, `capture_foreign`, `control_denied`, `stale_control`, `stale_revision`, `settings_pending` and `settings_conflict`.
Invalid filenames return `invalid_arguments`; zero, a position beyond the end or a missing channel ID returns `unsupported_settings`.
Damage anywhere in the file takes precedence over a positive position or channel lookup.

## Simulate a frame offline

From the workspace root with Rust 1.89 or later, run the [Rust example](../acquisition/examples/simulate.rs):

```sh
cargo run --offline --locked -p isds-acquisition --example simulate
```

This library has no USB dependency.
Each `Source::pull` generates one frame in memory, with no recording, timer or background acquisition.
CH1 is a 0–3.3 V PWM signal (2.5 kHz, 40% duty) and CH2 is its steady-state RC response (135 µs time constant).
Both channels use the same 1, 4, 8, 16 or 48 MSa/s rate and 1–65,536 samples each.
Simulation rates describe sample spacing; physical rates remain unverified.

Assign each simulator instance a distinct session ID.
Capture numbers start at one and advance across restarts.
Changing the count with `configure` preserves phase; restarting or changing rate resets the sample index to zero and marks a discontinuity after prior output.
Read `Frame::channels()` for original samples and `Frame::metadata()` for identity, settings and continuity.
`elapsed_seconds` returns an exact fraction only for a confirmed continuous interval inside a frame.

### Stream the latest frame

Pass a stopped `Simulator` or another bounded `Source + Send + 'static` to `Stream::new`.
One worker owns the source and paces pulls by the requested frame duration on a monotonic host clock.
The first pull after `start` or successful `configure` is immediate.
Pacing cannot confirm a device clock or guarantee real-time throughput.
Use `take` to move out the newest `Delivery` or get `Ok(None)` while the slot is empty.
`Delivery::skipped` counts overwritten and explicitly discarded frames since the previous take, including across transitions.
Check it before joining traces: `Boundary::Continuous` refers to neighboring source frames.

`stats` counts all published frames across restarts, including source discontinuities, internal break points and unknown continuity on missed frames.
Produced equals taken plus overwritten plus cleared plus the pending frame, if present.
Successful `configure` and `stop` clear unread output before returning; rejected settings leave it intact.
Call `start` again after a normal stop.
After a terminal error, inspect `terminal`, `cleanup_error` and `cleanup_panics` and create a fresh source and stream.
If cleanup unwinds after a source failure, `terminal` retains the original cause and each caught cleanup panic also increments `other_errors`.
Timeout and other error counts include cleanup failures and exclude rejected settings.
Stop and drop wake pacing waits but must wait for any current synchronous source call and cleanup.
Use explicit stop to observe shutdown errors; drop joins the worker.

The stream holds at most one unread frame plus one being produced.
For the two-channel simulator this costs up to 2 MiB of sample payload at 65,536 samples/channel, excluding metadata and allocator overhead.
Budget separately for source storage and frames kept by the caller.
The slot favors fresh data and cannot provide lossless recording.

### Trigger on delivered samples

Create one [`trigger::Trigger`](../acquisition/src/trigger.rs) per ordered input.
Call `inspect(&delivery)` once for each `Ok(Some(delivery))` from `take`.
For offline pulls, wrap each complete frame in a `Delivery` and report any skipped frames.
An empty poll has no effect.
Continue checking the stream while frozen: propagate terminal errors, inspect cleanup diagnostics and replace the failed source and stream as described above.
Call `reset_adjacency()` on failure or restart to discard partial crossings while preserving the Single latch.

Select a channel by ID and specify level and nonnegative hysteresis in volts.
For rising edges, a sample strictly below the level by at least the hysteresis primes the detector.
The first subsequent sample strictly above the level confirms the edge; falling reverses the comparisons.
Touching the level leaves the detector unchanged.
`Triggered` identifies the first confirmed edge in the delivery.
Auto returns `FreeRun` on a miss, while Normal and armed Single return `Waiting` so the caller can keep its previous display.
Single starts armed and returns `Frozen` with the original capture ID after its first hit.
Keep the original frame and event in the caller until `arm_single()` or a mode change.
Changing detection settings clears partial crossings; identical and rejected settings leave state intact.

Only consecutive, unskipped frames with matching settings, confirmed adjacent indices, known timing and continuous interiors share partial crossings.
Internal gaps start new spans and prevent carry into or out of that frame.
Missing channels, ADC codes on the selected channel and unknown interior continuity return errors and clear partial crossings.
Unknown sampling rate permits local indices only.
The detector cannot recover edges in missed deliveries or establish voltage calibration.

Run the [offline trigger example](../acquisition/examples/trigger.rs):

```sh
cargo run --offline --locked -p isds-acquisition --example trigger
```

`Position::place` aligns both channels around the event in a window measured in samples.
Set `percent` from 0 to 100 (default 50) to position time zero between the first and last slots.
In the example, sample 400 goes in slot 500; copy or draw samples `0..901` at slots `100..1001` and leave the first 100 slots blank.
`relative_seconds` takes a visible source index and returns signed intervals and the confirmed rate when available.
Only samples from the same continuous span of the original frame are available.
Moving the origin changes the view without requesting hardware pre-trigger capture or changing the data used for analysis.

### Measure a slow reader offline

Build the [stream soak example](../acquisition/examples/stream_soak.rs) and run two short trials and a ten-minute trial on the same awake Mac:

```sh
cargo build --offline --locked --release -p isds-acquisition --example stream_soak
/usr/bin/time -l target/release/examples/stream_soak --seconds 30
/usr/bin/time -l target/release/examples/stream_soak --seconds 30
/usr/bin/time -l target/release/examples/stream_soak --seconds 600
```

For each run, use the printed PID as `PID` in a second terminal and sample every five seconds until exit:

```sh
while ps -p "$PID" -o etime=,pid=,rss=,time=; do sleep 5; done
```

Read elapsed time, PID, resident memory (KiB) and cumulative CPU time from `ps`, and peak resident bytes and user/system seconds from `time`.
Compare short runs and inspect the full trend for sustained growth.
For the 600-second run compare median RSS in seconds 60–119 and 540–599; investigate growth over 8 MiB.

Each run uses its PID as the simulator session ID and the deterministic PWM/RC signals above.
The worker requests 1 MSa/s per channel at 16,384 samples per frame (512 KiB maximum combined sample payload in production and in the slot).
The reader takes at 100 ms intervals and retains no history.
The example checks delivered IDs, indices, skipped frames, continuity and counts, reports cumulative progress every five seconds, stops with unread data within a 500 ms budget and checks restart.
Compare achieved rates per channel with the requested sample spacing separately.
No display, recording or USB access is involved.

## Measure a frame offline

Use [`isds_analysis::measure`](../analysis/src/lib.rs) with the original frame, channel ID, half-open sample range and clipping evidence for that selection.
Run the simulator example and synthetic checks with `cargo test --offline --locked -p isds-analysis`.
Keep the selected range independent of the display width.
Mean, peak-to-peak and RMS (including DC) use every selected sample in volts or raw ADC codes.
Known clipping or a gap inside the interval rejects the request.
Pass `Clipping::Unknown` when evidence is absent; endpoint ADC codes warn of possible saturation.

Pulse measurements require volts, confirmed timing and a continuous interval.
For clean signals, samples at or above the midpoint of the selected extrema count as high.
Each rising edge starts a cycle that ends on the next rising edge; partial cycles contribute only to amplitude statistics.
Period and high time are averages in seconds, frequency in Hz is the reciprocal of mean period, and duty is the fraction of total complete-cycle time spent high.
Edges use sample indices without interpolation or noise filtering, so noisy traces may yield extra crossings.
Check `quality` and the separate `pulse` result before displaying measurements.
Synthetic tests establish numerical behavior only; physical accuracy remains unverified.

### Sample cursors

Pass a frame, `Input` (channel ID and clipping evidence), and two frame-local sample indices A and B to [`cursor_difference`](../analysis/src/cursor.rs).
It reports absolute separation in seconds, its reciprocal in Hz and signed voltage B minus A.
Coincident cursors give zero separation and `Reciprocal::Coincident`.
The reciprocal describes cursor spacing, independent of the waveform's period.
Both endpoints must belong to one continuous span with confirmed timing and voltage samples.
Invalid selections, known clipping, raw codes and numeric overflow return errors.
Unknown clipping remains visible in the returned input.

### Channel arithmetic

[`channel_math`](../analysis/src/arithmetic.rs) takes one frame, left and right `Input` values, a half-open sample range and an `Operation`.
The same timing, voltage and clipping requirements apply to both inputs as for cursors.
The result preserves each input's clipping evidence, the capture ID, applied rate and original range.
`DerivedTrace::unit()` returns volts for addition and subtraction, squared volts for multiplication and a dimensionless ratio for division.
Subtraction and division use the left input first.
Either sign of zero in the divisor or a nonfinite result rejects the whole trace and identifies the first offending frame-local index.

### Frequency spectrum

Pass the original frame, one `Input` and a half-open sample range to [`isds_analysis::spectrum`](../analysis/src/spectrum.rs).
Use at least two voltage samples with confirmed applied timing and no internal gaps or unknown continuity.
Known clipping rejects the request; check the returned input for unknown clipping.
The result identifies the capture, channel, interval and applied rate independently of display width or zoom.

The rectangular window gives each of the N selected samples equal weight, with no padding or mean removal.
Bin k runs from 0 through floor(N/2) at k × rate / N Hz.
For the unnormalized FFT X, DC and even-length Nyquist have magnitude |X[k]| / N volts; other bins have peak amplitude 2 × |X[k]| / N volts.
An off-bin tone spreads across bins, so the strongest bin can underestimate its amplitude.
The strongest non-DC component need not be the fundamental.

`peak_dbv` uses 20 log10(peak amplitude / 1 V peak), so a centered 1 V peak sine reads 0 dBV.
Zero magnitude gives `None`; positive values retain their logarithm without a display floor.
Clients can omit DC when plotting.
An unrepresentable peak returns `SpectrumError::NumericOverflow` for the whole interval.
Synthetic checks verify the computation only; physical accuracy remains unverified.
Run `cargo fetch --locked` once to download missing dependencies including RustFFT, then `cargo test --offline --locked -p isds-analysis --test spectrum`.

## Identify on Apple Silicon macOS

Use a normal user account with Xcode Command Line Tools, Rust 1.89 or later, `pkg-config` and libusb 1.0 (tested with 1.0.30).
Homebrew provides the USB dependencies via `brew install pkg-config libusb`.
No custom system driver is required.
For workspace builds first build the [Tauri frontend](../gui/README.md) so Rust can embed its local assets.
CLI-only builds can use `cargo build --locked -p isds`.
From the workspace root, build with the locked dependencies (Cargo downloads missing crates):

```sh
cargo build --workspace --locked
./target/debug/isds --help
cargo test --workspace --locked
```

Help and tests run offline without accessing USB.
For physical identification, close other scope applications and connect one scope in Logic mode (`d4a2:5661`).

```sh
./target/debug/isds identify
```

Standalone identification takes an exclusive lock on `~/.isds.lock` before USB discovery.
The empty lock file stays in place between runs.
The command checks the handshake and descriptor, releases the interface and prints the model, channels and advertised rates in samples per second.
It sends no acquisition or settings commands.
Failures return nonzero with a diagnostic on stderr.
Set `ISDS_USB_TRACE=1` to log interface events and transfer lengths on stderr without payloads.
If identification times out, stop and check the scope before further use.

## Capture a raw frame

Use the same build, Logic switch and exclusive access requirements as identification.
The command uses the same lock and handshake and accepts the [standalone options](#run-the-standalone-cli-offline).

```sh
./target/debug/isds capture
```

Capture requests CH1 and CH2 at 1,000,000 Sa/s and retains 16,384 samples per channel.
Standalone capture uses this preset; an attached command follows the shared session's selected rate.
The wide input preset requests DC coupling, coarse gain `0x052e` and fine gain `0x006e` on both channels.
Capture requires `0x006e` as the unique minimum level code on each input at the same descriptor level.
The observed 205C descriptor corroborates this choice, inferred from the historical wide capture's conversion step.
Applied gain and coupling remain unverified.
It does not change the generator or apply a voltage calibration.
As a precaution based on the [205X FIFO](https://github.com/necaticakaci/star-oscilloscope/blob/910fd21a70b3561a6a20f9279bd8519954256740/docs/protocol.md), the driver requests 18,432 pairs, consumes the entire transfer, skips the first 1,028 pairs and omits 1,020 trailing pairs.
The 205C's settling behavior and sample continuity remain unverified.

After both channel-off replies and interface release, stdout contains a `#` metadata line followed by CSV:

```text
# requested_rate_sa_s=1000000 samples_per_channel=16384 host_elapsed_us=17230 continuity=unknown requested_gain=wide gain=unverified requested_coupling=DC coupling=unverified
index,CH1_adc,CH2_adc
0,105,117
1,104,118
```

These illustrative rows use zero-based indices and unsigned ADC codes (0–255).
Host elapsed microseconds cover setup through data receipt, excluding identification, shutdown and printing.
Capture creates no recording; shell redirection saves output explicitly.
Check exit status before using redirected data because output errors can leave a partial file.
`ISDS_USB_TRACE=1` adds phases, byte counts and command reply diagnostics on stderr.
Matching scope replies show the command header and hexadecimal status; malformed replies expose only length or mismatched field names.
For the qualified 205C(1.1) revision `0x08` preset, the driver reads big-endian descriptor rates and gain codes and sends little-endian payload lengths, rate, gain codes and pair count.
Each setup and channel-off command requires a timely four-byte reply matching its type, target and command with status `0x01`.
Status `0x10` on those commands fails capture.
During a reply wait, the separate heartbeat packet `00 ff fe 10` triggers a response and the wait continues under its original deadline.
The capture request proceeds directly to sample data.
Offline checks establish the host encoding only; device acceptance, effective rate and reliable shutdown still require physical verification.
Transfer budgets are five seconds each for identification and acquisition, plus two seconds for cleanup; OS interface release is separate.
On timeout or failed shutdown, preserve the trace and check the scope before further work.

With tracing enabled, a second group of stderr lines describes transfers from the sample request through shutdown.
These lines are buffered until after the release attempt and handle drop, including when release fails.
An abrupt exit can lose this group.
`usb timing truncated` signals omitted observations; the buffer holds at most 256 events, reserving room for drain and each stop and retaining the last event of each truncated phase.

- `t_us` is a monotonic host offset in microseconds from just before identification on the claimed port.
  `remaining_us` is the remaining phase allowance at that observation.
  Cleanup shares one deadline: drain can run until 500 ms, Stop2 until 1,250 ms and Stop1 until 2,000 ms from cleanup start.
- `ep` is the hexadecimal bulk endpoint (01 OUT control, 81 IN replies, 82 IN samples).
  `pending_bytes` counts sample bytes still expected by the host, updated after a valid read.
  Zero says nothing about the device's internal queue.
- `start` marks the host budget check immediately before calling the transport.
  `complete` reports a returned byte count, before any acknowledgement validation.
  The interval includes the USB wrapper's existing live byte-count output, which can block on stderr.
  These host observations cannot establish bus timing or whether a stop took effect.
- `transport_error=timeout` means the call returned a timeout.
  `deadline_before` means less than one millisecond remained and the host skipped the call.
  `deadline_after` means the budget check following a transfer failed.
  The timing records omit payloads and device identifiers.

### Repeat raw captures

Experimental, physical access only: close all other scope applications and confirm the Logic switch and responsive hardware before use.
Run `./target/debug/isds repeat --device --frames 100` for a standalone batch.
Use exactly this argument order and a decimal count from 1 through 100.
There is no simulation, JSON, recording or shared read mode for this command.
It refuses an existing session.

The driver opens, claims and qualifies one port, then repeats the raw preset above with fresh setup, receipt and both acknowledged stops for each frame.
Each transaction has its own five-second transfer and two-second cleanup budgets.
There are gaps between frames; sample continuity and physical reliability remain unverified.
The first error ends acquisition without retry.
On a timeout or cleanup error preserve diagnostics and pause for an operator to check the instrument.

The CLI retains up to 100 frames in memory (3,276,800 sample bytes plus buffer slack and metadata).
After successful release and dropping the reservation it prints one complete CSV block per frame, using the raw format above with `# frame=1 requested_rate_sa_s=…` and increasing numbers.
Check exit zero, all blocks and row counts before using redirected data.
Invalid usage exits 2; acquisition, cancellation or release failure exits 1 without CSV.
Output failure exits 4 and can leave partial output.
Ctrl-C during acquisition requests cancellation at the next frame boundary; an admitted transaction and cleanup finish before return.
Cancellation is checked through the end of the batch, before returning data for output.
It does not interrupt printing, synchronous USB calls or blocked diagnostic writes.
Use separate regular files for redirected streams.
`ISDS_USB_TRACE=1` adds live `batch frame=N start` and `complete` markers and up to 256 deferred timing events per attempted frame, grouped by `batch timing frame=N` after the release attempt with offsets from the same pre-handshake origin.

To compare reopening, use separate `./target/debug/isds capture` invocations, checking direct claim, successful output, both stops and release before each next launch.
For a recovery test, interrupt an active repeat with one Ctrl-C after a completed frame.
Only after a clean cancellation (`cancelled=true` with `batch cancelled`, confirmed stops, release, exit 1 and empty stdout) check that a fresh `capture` process can acquire and close the device.
Stop on any uncertainty or other failure.

#### Offline repeat fixtures

`cargo test --offline --locked -p isds-device batch::` exercises a scripted port, including cancellation and cleanup failures.
For the isolated process checks use **only** the test executable printed by `cargo test --offline --locked -p isds --bin isds --no-run`.
Run it with `--ignored --exact repeat::tests::child --nocapture` in a new private, short, symlink-free directory as both working directory and `HOME`, with an empty `fixture-home` marker file there.
Set `ISDS_REPEAT_CASE` to `full`, `slow`, `attached`, `late` or `signal`.
Each case creates a new `CASE.csv` and uses synthetic data and real file reservations without calling the USB factory.
`full` returns 100 blocks; `slow` checks reservation availability before delaying the first write.
`attached` and `late` exit 1 with no CSV rows.
During `signal`, wait for `batch frame=2 start` on stderr, run `busy` in a second child with the same home (expect exit 1), then send one SIGINT to the first child within ten seconds.
Expect cancellation after frame 2 with exit 1 and empty CSV, then run `fresh` under the same home for one successful block.

### Convert an existing raw capture

Rust callers can pass a unique session ID and increasing capture number to `RawCapture::into_frame(session, number)`.
This consumes an existing capture in memory and checks the supported preset and interleaved length before separating the ADC codes by channel.
The resulting frame preserves host elapsed time and the requested rate, gain and coupling.
Applied settings, sample timing and continuity remain unknown.
Conversion performs no USB operations or voltage scaling.

## Remaining first milestone

Capture both analog channels repeatedly on macOS, close the connection, then reopen the scope without unplugging it.
An early experiment with a modified [Star Oscilloscope](https://github.com/necaticakaci/star-oscilloscope) driver returned one capture, but subsequent attempts timed out.
Voltage accuracy and sample continuity still need verification against a known signal.

## Interface status

- Planned Android support: standalone operation through USB host mode, with layouts for phones and foldables.
- Available automation: [MCP](mcp.md) provides shared access to the current session, with one controller at a time.

See [repository instructions](../AGENTS.md) for the engineering standards.
