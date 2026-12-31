# ISDS Next desktop

**Launching the ordinary executable can open USB and start acquisition immediately.**
For standalone file playback, launch `isds-desktop --offline` (macOS: `open -n "ISDS Next.app" --args --offline`).
This opens the recording picker and disables both live factories for the process lifetime, including after cancellation or reload.
Without this option the application starts or joins a [local session](../docs/local-sessions.md) as an operator.
Use an exclusive authorized bench slot for a normal launch.
When unavailable, choose Reconnect, Simulator or Open .isds file.
An AI controller is shown in the footer with Reclaim.
Closing a host ends the shared session and prompts before shutdown.

## Build

Use the workspace Rust toolchain, Node 22.12+ and npm.
Install native Tauri 2 prerequisites for your host beforehand: Xcode command-line tools and libusb on macOS, WebKitGTK 4.1, GTK 3, build tools and libusb development packages on Linux, or MSVC build tools, Windows SDK and WebView2 on Windows.
Check the native USB library and driver availability on the deployment host.
macOS builds linked to Homebrew libusb require its matching dynamic library at runtime.
The Debian package requires GTK 3, WebKitGTK 4.1, `libusb-1.0-0` and `zenity`.
For unpackaged Linux builds, install Zenity and ensure `zenity --version` works on the desktop user's PATH.
The Linux dialog backend runs Zenity for host and recording exit confirmation even when a desktop portal is available.
Without it, closing can be vetoed without showing the prompt.
Open and standalone playback also use Zenity when the file picker cannot send its portal request.
Distribution needs separate dependency, license and signing review.

From `gui/`, `npm ci` installs local tools from the locked registry dependencies and `npm run build` checks strict TypeScript and builds `dist/`.
From the workspace root, `cargo fetch --locked` downloads Rust dependencies.
Use `cargo build --offline --locked --workspace` after provisioning.
Rebuild the frontend before Rust whenever assets change.
Avoid concurrent Vite and Cargo builds since Vite replaces the asset directory.

From `gui/`, run `npm run tauri -- build --ci -b app -- --locked` on macOS, substituting `deb` on Linux or `nsis` on Windows.
Package tooling may download prerequisites; check authorization first.
On Debian, preserve the production `.deb` before repeating the build with `-f offline-test` before `--`, since the output names coincide.
Run `python3 tests/deb.py PRODUCTION.deb OFFLINE.deb` to verify mandatory dependencies on both generated packages without launching them.
The frontend needs no remote fonts or scripts.
The Figtree and IBM Plex Mono licenses ship in `public/`.

## Operation

Space toggles local hold, C toggles cursors, M toggles overlay and D opens Settings when focus is outside a control.
Use the gear or Escape to return.
Drag the overview to pan, drag the nearest cursor with cursors enabled, or drag the trigger level on Scope.
Adjust dials vertically or use arrow, Home and End keys.
Settings are stored per instrument style in local webview storage.
Measurements float over the plot; use Hide or Show in their title bar.
Settings retains placement, columns, icons and reading selection.
Older trace width, grid styling, control layout, spacing, readout font and measurement styling overrides are ignored.
Changing the sample rate uses shared control; scale, position, grids, visibility, triggers and hold are local.
For a revision 08 ISDS205C, select 1 (default), 4, 8, 16 or 48 MSa/s under Acquisition.
Both channels retain 16,384 samples with the same wide/DC request.
Pending ends when a pull begins; Awaiting means a frame from that revision has yet to arrive.
The shown request belongs to the displayed frame, including while paused or replaying a mixed-rate recording.
Session details count IDs skipped between display reads, including during hold; recording reads independently and reports incomplete intervals.

Physical time is nominal and continuity unknown even on a complete transfer.
At higher rates samples may be lost; at 48 MSa/s gaps between blocks can distort triggers, cursor intervals, pulse measurements and FFT peaks.
Block behavior and priming observed on a related 205X have not been established on the 205C.
No automatic priming capture or lower-rate substitution occurs.
Only the 1 MSa/s request has prior bench timing evidence; higher rates, clock accuracy and gap locations need physical validation.

Reset also requests 1 MSa/s when supported and under operator control, except during playback or a pending rate change.
Scope keeps the requested time per division across ten divisions, even when the capture is shorter.
At 20, 50, 100, 200, 500 µs/div and 1 ms/div, zero pan centers the selected crossing and T marker at zero time.
Auto can show an untriggered capture about its midpoint; Normal waits for a hit, and Single holds a qualifying frame until released.
While waiting, any trace and T still on screen belong to the last accepted frame.
Replay uses the recorded capture midpoint and does not reconstruct a trigger.
At 48 MSa/s a 16,384-pair capture covers only 341.3 µs, so a 1 kHz signal can have no rising edge in a given capture.

At 2, 5, 10, 20, 50, 100, 200, 500 ms/div and 1 s/div, live Scope rolls when the requested span exceeds one capture.
The right edge follows the newest accepted capture end; zero time and T still identify its trigger, or zero marks its midpoint without a hit.
Drag the navigator left to inspect earlier data and recenter to follow the newest end.
Measurements and Spectrum describe the latest accepted capture, even while viewing earlier history.
Replay always shows one recorded capture at a time.

History retains ordered extremes in roughly 32 µs buckets, up to ten seconds, 2,048 segments or 16 MiB of display buffers, whichever fills first.
It resides in memory only, resets on incompatible settings or source changes, and freezes with the accepted frame during hold or trigger waits.
Simulation uses sample indices; device capture ends use approximate desktop receipt times, subject to transfer and scheduling jitter.
Older overlapping captures can be dropped.
Blank spaces between traces indicate missing display data; separate captures and known breaks are never connected.
Small gaps can be narrower than a pixel and unknown losses may occur within a capture.
Use short views to inspect the original current frame.

The navigator outlines the view across the combined capture or history and display interval.
When the view extends past the capture, the navigator shows the capture duration and, where space permits, the view duration.
Hatching marks time outside the available interval; it says nothing about continuity within it.
Time cursors measure positions on the displayed scale even over hatched regions.
Drag the navigator to pan earlier or later and zoom around the chosen center.
Double-click or double-tap the navigator, or press Home with the plot focused, to recenter without changing acquisition settings.
Select the live footer rate (or focus it and press Enter or Space) to expand session and capture details.
The session ID stays visible alongside the changing capture number, received count, samples per channel and trigger result.
Voltage, timing and continuity qualifications remain visible with the details collapsed.
Received counts distinct frames accepted for display by this client since connection, including across window reloads.
It excludes skipped acquisitions and repeated paints of the same frame.
In Spectrum an asterisk on the timebase means the capture limited the overview; hover for the requested interval.
ADC and voltage channels retain their own scales in replay, and unavailable channel spectra are labeled.
Reloading the webview reconnects its controls to the retained native state.
After a lost display reply, Restore retries the retained session without ending it.
Replacing a live session requires confirmation.
After a trigger edit during hold, the footer shows Held and Next and the adjustable plot guide reads Next.
In short windows, select Values to read measurements and Back to plot to return to the trace.
The compact plot drops the overview when there is insufficient room for both the navigator and the main signal.
Pan with the overview after closing Session or increasing the height.
Resizing or toggling Session cancels a drag.
Returning from replay preserves a live hold.
Playback controls stay disabled until a validated frame is available; close a failed file or choose another recording to recover.
The desktop rejects commands originating from an older renderer or source generation.
Coupling is unavailable through the current session settings API.

Record starts a separate observer in `Documents/ISDS Next`.
Stop finalizes the file, including frames acquired during display holds.
Open a saved clip from Recordings or select an existing `.isds` file.
Playback steps at the terminal player's 150 ms review interval and retains the capture's original timing metadata.
Raw recordings retain ADC codes, without transient connector estimates.
On supported live input, connector voltages assume ×1; requested timing and uncertain continuity are labeled.
Spectrum uses the Rust rectangular-window analysis up to 20 kHz or Nyquist.

## Offline verification

For reproducible private Linux runs and interactive testing MCP, see the [desktop harness](../harness/README.md).
The dedicated `desktop-harness` feature includes `offline-test` and retains preferences only within a disposable guest profile.
Only the trusted device-disabled Docker harness uses WebKitGTK defaults with sandbox status reported as a diagnostic.
Production, physical qualification and its rehearsal retain their separate security requirements.
Ordinary packages exclude the harness.

Run `npm run lint`, `npm test` and `npm run build` from `gui/`.
Run `cargo fmt --all --check`, `cargo clippy --offline --locked --workspace --all-targets -- -D warnings` and `cargo test --offline --locked --workspace -- --test-threads=1` at the workspace root.

### Physical request tests without hardware

Use a fresh, short, canonical private `HOME` named `isds-test-*` with an `isds-offline.fixture` marker and provisioned offline dependencies.
Run `cargo test --offline --locked -p isds-desktop --lib physical_rate_packets -- --ignored --nocapture` in that home from the workspace root.
The test creates a private shared session with a scripted transport and saves the desktop packets, actions and a synthetic recording under that home.
From `gui/`, run `node tests/rates.mjs PACKET_HOME BUILT_FRONTEND NEW_OUTPUT` with a separate marked browser home, the packet home from the test, a fresh `npm run build` output and an unused private screenshot path.
This requires provisioned Playwright and Chrome and runs headlessly with local assets only.
The browser checks layout and submitted actions against the packets; it never opens a native window or a physical session.

For trigger-window checks build `cargo test --offline --locked -p isds-desktop --lib --no-run` and note the absolute test executable path.
Run that executable with `window_decisions --ignored --nocapture` in an unused marked home.
In another such home run `node tests/window.mjs TEST_EXECUTABLE BUILT_FRONTEND NEW_OUTPUT` from `gui/`.
This drives the test-only `window_bridge` over pipes with the real canvas widths and viewport requests, writes synthetic recordings inside the fixture home and saves screenshots in a new directory.
An optional final `cost` argument runs the timed browser workload instead.
Use only isolated test programs for verification.
Never point a device-capable executable at another home to bypass ownership.

For the explicitly compiled `offline-test` feature, create a fresh private short canonical directory prefixed `isds-test-`, containing a marker file `isds-offline.fixture`.
Use this directory as the fixture working directory and home for those test processes alone.
Use a dedicated test profile on Windows.
The offline factory denies device requests before election, permits simulator election only in the marked home and restricts the file picker to `fixture.isds`.

1. Build `cargo test --offline --locked --release -p isds-desktop --features offline-test --test session --no-run`.
   Run the reported test executable with `--ignored --exact shared_control_trigger_record_reopen --nocapture` in the fixture.
   The separate `matched_display` test takes about three minutes and saves large private recordings.
   Run `sustained_hold` the same way in both debug and release to decode two ten-second recordings and verify every CH1 sample and frame sequence.
   The offline recorder reports producer and writer IDs, lag and mean successful fetch and append costs per 100 frames.
   An exact-read failure also reports the requested ID, stop boundary if known and a follow-up history sample when the session still responds.
2. Build `cargo build --offline --locked -p isds-desktop --features offline-test --example offline`.
   From `gui/` with `CARGO_TARGET_DIR` set, run `node tests/browser.mjs FIXTURE_HOME PRIVATE_OUTPUT PINNED_HTML` with installed Chrome, an empty private output directory and the approved HTML.
   The harness connects Playwright to the Rust example via standard streams and intercepts all local application asset requests.
   Repeat with `DPR=2` and a fresh evidence directory for high-DPI comparisons.
   Use `CHECK_FOOTER=1` separately to check visible text bounds, hit testing and screenshot pixels for held edits, long counters, recording and Reclaim.
   This mode uses simulator acquisition and substitutes device qualifications and long identifiers only in the browser response.
   Run again with `CHECK_COMPACT=1` alone, then with `CHECK_COMPACT=1 DPR=2`, using a new marked home and output directory each time.
   Build the debug `isds` CLI first; the check starts `isds mcp --simulate` inside that home.
   It checks composited trace colors, capture cancellation, keyboard return, recording, AI control and reclaim in short Scope and Spectrum layouts.
3. Build the offline window using `npm run tauri -- build --ci --no-sign --no-binary-patching --debug -f offline-test -b app -- --locked --offline`.
   On macOS verify the build provenance and use `python3 tests/macos.py FIXTURE_HOME "$CARGO_TARGET_DIR/debug/bundle/macos/ISDS Next.app/Contents/MacOS/isds-desktop"` from `gui/`.
   The harness checks fixture markers, creates separate private homes, logs binary identity and enables `ISDS_TEST_WINDOW=1` only for those processes.
   It runs the packaged WebKit window, resizes it, cancels then accepts native close requests and starts a second isolated process with `--offline` to reopen the new recording.
   In `offline-test`, setting `ISDS_TEST_WINDOW` injects confirmation answers; leave it unset to exercise the real confirmation dialog.
   The offline picker always substitutes `fixture.isds`, including when that variable is absent.
   The stage log distinguishes hidden windows from visible ones; a hidden WebKit window can suspend animation callbacks.
   Test builds allow background timers, and the application polls at reduced frequency when hidden and scheduled by the OS.
   The WebKit probe reports Canvas drawing activity and packet bytes; the process RSS measurement excludes separate WebKit services.
   A third isolated launch injects a retained finalization error, requires the recovered window to surface it, then restarts the simulator and quits with a recorder and AI peer.
   On Linux use the same script only in an isolated disposable environment with `dbus-run-session -- xvfb-run -a -s "-screen 0 1600x1000x24" env ISDS_PRIVATE_XVFB=1 python3 tests/macos.py FIXTURE_HOME VERIFIED_OFFLINE_EXECUTABLE`.
   This uses `xdotool` to drive a primary drag on the private virtual screen and tests cancellation before mouse release.
   Never set `ISDS_PRIVATE_XVFB` on a shared or physical display.
   For a real Linux dialog check, use a device-free private display with an active WebKit sandbox, the verified offline build, a marked fixture home and both diagnostic variables unset.
   Host Simulator, cancel close and check that the same Session continues advancing.
   Confirm close, verify exit and reservation release, then reopen and check for a new Session.
   Repeat for application quit and the recording guard using private simulated data.
   Test picker cancellation and exact selection of a generated `.isds` separately through the locked `rfd` filtered picker on a private bus without a portal.
   Add `ISDS_TEST_MEASURE=1` to the fixture environment for a 30-second packet and Canvas probe at 1440×900.
   The visible window uses a 35 ms fallback timer if WebKit stops delivering animation callbacks.
   Leave the WebKit sandbox enabled and report a blocked native check if the host cannot provide it.
   Keep test and production artifacts separate.
