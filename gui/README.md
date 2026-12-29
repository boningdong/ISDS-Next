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
Distribution needs separate dependency, license and signing review.

From `gui/`, `npm ci` installs local tools from the locked registry dependencies and `npm run build` checks strict TypeScript and builds `dist/`.
From the workspace root, `cargo fetch --locked` downloads Rust dependencies.
Use `cargo build --offline --locked --workspace` after provisioning.
Rebuild the frontend before Rust whenever assets change.
Avoid concurrent Vite and Cargo builds since Vite replaces the asset directory.

From `gui/`, run `npm run tauri -- build --ci -b app -- --locked` on macOS, substituting `deb` on Linux or `nsis` on Windows.
Package tooling may download prerequisites; check authorization first.
The frontend needs no remote fonts or scripts.
The Figtree and IBM Plex Mono licenses ship in `public/`.

## Operation

Space toggles local hold, C toggles cursors, M toggles overlay and D opens Settings when focus is outside a control.
Use the gear or Escape to return.
Drag the overview to pan, drag the nearest cursor with cursors enabled, or drag the trigger level on Scope.
Adjust dials vertically or use arrow, Home and End keys.
Settings are stored per instrument style in local webview storage.
Changing the sample rate uses shared control; scale, position, grids, visibility, triggers and hold are local.
Coupling is unavailable through the current session settings API.

Record starts a separate observer in `Documents/ISDS Next`.
Stop finalizes the file, including frames acquired during display holds.
Open a saved clip from Recordings or select an existing `.isds` file.
Playback steps at the terminal player's 150 ms review interval and retains the capture's original timing metadata.
Raw recordings retain ADC codes, without transient connector estimates.
On supported live input, connector voltages assume ×1; requested timing and uncertain continuity are labeled.
Spectrum uses the Rust rectangular-window analysis up to 20 kHz or Nyquist.

## Offline verification

Run `npm run lint`, `npm test` and `npm run build` from `gui/`.
Run `cargo fmt --all --check`, `cargo clippy --offline --locked --workspace --all-targets -- -D warnings` and `cargo test --offline --locked --workspace -- --test-threads=1` at the workspace root.
Use only isolated test programs for verification.
Never point a device-capable executable at another home to bypass ownership.

For the explicitly compiled `offline-test` feature, create a fresh private short canonical directory prefixed `isds-test-`, containing a marker file `isds-offline.fixture`.
Use this directory as the fixture working directory and home for those test processes alone.
Use a dedicated test profile on Windows.
The offline factory denies device requests before election, permits simulator election only in the marked home and restricts the file picker to `fixture.isds`.

1. Build `cargo test --offline --locked --release -p isds-desktop --features offline-test --test session --no-run`.
   Run the reported test executable with `--ignored --exact shared_control_trigger_record_reopen --nocapture` in the fixture.
   The separate `matched_display` test takes about three minutes and saves large private recordings.
2. Build `cargo build --offline --locked -p isds-desktop --features offline-test --example offline`.
   From `gui/` with `CARGO_TARGET_DIR` set, run `node tests/browser.mjs FIXTURE_HOME PRIVATE_OUTPUT PINNED_HTML` with installed Chrome, an empty private output directory and the approved HTML.
   The harness connects Playwright to the Rust example via standard streams and intercepts all local application asset requests.
3. Build the offline window using `npm run tauri -- build --ci --no-sign --no-binary-patching --debug -f offline-test -b app -- --locked --offline`.
   Verify the exact build identity and isolate the test profile before running that offline executable with `ISDS_TEST_WINDOW=1`.
   The test drives the native webview through simulator acquisition, Settings, recording, replay and Spectrum, then reports the result and exits.
   Keep test and production artifacts separate.
