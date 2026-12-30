# Desktop test harness

Use Python 3.11+, a local Linux Docker Engine and BuildKit.
Use a trusted clean committed checkout and default Docker profiles.
The harness is for offline testing only.
It never requires an instrument, host display, host profile, Docker socket inside a container, client registration or published port.
Do not run the normal desktop binary to test the harness: it can start physical acquisition.

## Check and reuse the standard image

Keep one standard project image for development, UI and functional verification across tickets, branches and roles.
Before building, check the designated Docker context and shared build record with the person coordinating the work.
Use the same context, immutable image ID, owner label and matching `current.json` record across roles.
Each role can use a separate private output directory by copying only the trusted record as a new regular `current.json` file into that directory.
Do not edit its contents to force a match.

```sh
sh harness/container/docker-harness.sh test provenance
sh harness/container/docker-harness.sh test image
```

`test image` verifies clean HEAD, the exact commit, file hashes, image identity and labels without launching or building.
If verification passes, go straight to preflight.
If the record is missing, first check for a matching build in the shared inventory.
Resolve Docker connection, ownership or record errors before deciding to rebuild.
Only after confirming no compatible build exists, use `sh harness/container/docker-harness.sh build` in a private output directory with a single builder.
Never use an older image to verify different source, even when only documentation changed.
The launcher reuses a matching recorded image and publishes a new build record only after image verification.
Keep the existing default until the replacement passes its required checks.
The build downloads digest-pinned Linux base images, Debian dependencies and locked npm and Cargo inputs, then compiles without network.
System package versions are recorded; Debian repositories can change between builds.
The build retains Docker layers and a private `.harness-runs/` record keyed by source and image identity.
Set `ISDS_HARNESS_OUTPUT` to a fresh absolute canonical private path to keep all host evidence elsewhere.
Optionally set `ISDS_HARNESS_OWNER` to a lowercase task slug before building and use the same value when running.
The launcher checks the `agent-workflow.owner` label on images and containers.
The harness inherits the [desktop Debian dependencies](../gui/README.md#build) from `gui/src-tauri/tauri.conf.json`.
The build checks that the generated package requires Zenity for native exit confirmation even on systems with a portal.

Each run starts a clean container with its own display, profile, generated files and evidence.
Treat special builds, superseded images and leftover containers as temporary.
At ticket close, or once at the end of a batch when all consumers finish, identify the retained default separately and list extras by purpose, short ID and estimated space where available.
Shared layers can reduce actual savings.
Ask which extras to remove and wait for explicit approval before deleting any leftovers.
Keep active, shared, unrelated or uncertain resources and retain their records if cleanup is deferred.

## Trusted offline Docker boundary

Run `sh harness/container/docker-harness.sh test preflight` to check the Docker restrictions, private display, Zenity, accessibility, package and local WebKit rendering.
Read `container.json` and `preflight.json` for the configuration, actual WebKit version and probe context status.
Startup and subsequent UI observations report the application's own WebKit context separately.
Both use WebKitGTK defaults, which may leave the web process without a second sandbox.
The status is diagnostic and does not establish nested process isolation.
Denied nested namespace creation alone does not prevent testing when default rendering succeeds.
Only verified bundled content, simulated data and generated fixtures are allowed.
Never use this environment for untrusted input, production, USB or physical rehearsal.
Keep normal Docker profiles, private namespaces, no network, no host mounts or devices, the unprivileged account, all capabilities dropped and no-new-privileges.
Stop on missing Docker protections, a failed render or an unverified window and retain the error; never override sandbox settings.

## Testing MCP

Use `sh` with the absolute script path and `mcp` as the arguments, without a TTY.
This stdio MCP server (2025-06-18) tests the window; [instrument MCP](../docs/mcp.md) operates shared sessions separately.
Call `desktop_start` after building, then `desktop_snapshot` with `runId` and `generation`.
Pass those fields and the latest `snapshot` token to input and screenshot tools.
Use `desktop_find` with literal `text` and a returned `ref` for `desktop_pointer`.
Example pointer arguments after substituting current values:

```json
{"runId":"...","generation":1,"snapshot":"...","ref":"...","action":"click"}
```

`bounds` are logical x, y, width and height; pointer offsets are fractions of those bounds.
Client PNGs use pixels; `scale` converts logical units to pixels and `origin` locates the client on the private desktop.
Native confirmation images cover the entire virtual desktop.
Use tool discovery for keyboard keys, drag, resize, picker fixtures and diagnostics.
Screenshots wait for fonts and three animation frames before sampling Xvfb.
If the view changes or a resize still shows a blank frame, refresh the snapshot and retry only the screenshot after the expected control appears.
Use the observed control state to confirm each action before sending another input.
Observe the new state after each action; application work can finish asynchronously.
After stale input, cancellation or a timeout inspect `desktop_status` and refresh references before deciding what to do.
Cancellation suppresses the response; dispatched input can take effect.
`desktop_restart` retains the disposable profile, invalidates all references and advances the generation.
`desktop_stop` and stdin EOF close the owner, accepting its confirmation; the evidence directory survives.
The optional `mcp --recovery` mode enables `desktop_recover` for disposable crash, reload and finalization tests only.
Use `test protocol` for an in-memory controller with the same server and independent SDK and raw clients.
Its tiny PNG is a protocol fixture and provides no native rendering evidence.

## Verification

Use Python 3.11+ with `mcp==1.26.0` and `pillow==11.3.0` for the independent SDK client and image assertions.
Provision these host dependencies in advance for `protocol`, `fault`, the native SDK suites including `visual`, and `all`.
Use the same Python environment for both fresh visual runs; the host Pillow decoder and filters are separate from the guest screenshot tools.
Record the actual versions if a local cache differs from these pins.
For example, with `uv` and an already provisioned cache:

```sh
uv run --offline --with mcp==1.26.0 --with pillow==11.3.0 sh harness/container/docker-harness.sh test protocol
```

For the separate host CLI and browser suites, follow [GUI build prerequisites](../gui/README.md), use a sandbox-capable installed Chrome, and run these commands in order from the repository root:

```sh
npm --prefix gui ci --offline --include=optional --no-audit --no-fund
npm --prefix gui run build
cargo build --offline --locked -p isds
cargo build --offline --locked -p isds-desktop --features offline-test --example offline
sh harness/container/docker-harness.sh test cli
sh harness/container/docker-harness.sh test browser
```

Set `ISDS_FIXTURE_ROOT` to a short, trusted, canonical temporary directory if Unix socket paths are too long.
Each suite creates and removes its own marked subdirectory.
The headless browser uses local bundled assets and the offline Rust example over pipes.
These captures represent Chromium only.

Run `test fault` for injected prerequisite, startup and shutdown failures, a blocked output pipe, unsafe output paths and negative image controls.
Run `test all` to collect the independent suites and, after preflight, the native suites below.
A failed prerequisite produces a nonzero result; native tests stay blocked.

| Native suite  | What the host client checks                                    |
| ------------- | -------------------------------------------------------------- |
| `isolation`   | Refusal, retry, simulator and generated replay on private Xvfb |
| `mcp`         | SDK input, native PNGs, pause/resume, restart, stale input, EOF |
| `identity`    | Navigation, resize, reload, cross-run input                    |
| `simulator`   | Session progress, rates, readings, trigger, hold and spectrum  |
| `interaction` | Keyboard, overview, trigger and cursor drags, compact controls |
| `replay`      | Explicit recording, v1 bytes, library and standalone playback  |
| `visual`      | Two fresh runs of 18 combinations, six compact pairs and Settings persistence |
| `lifecycle`   | Concurrent desktops, native close cancellation and reopen      |
| `recovery`    | Interrupted recording, simulated crash and failed finalization |
| `limits`      | Two 30-second trials each with responsive and blocked readers |

### Drag evidence

The harness-only observer keeps the last 32 pointer, capture, resize and blur events per document.
Drag evidence associates DOM event timestamps and pointer IDs with X11 window coordinates, origin, monotonic dispatch times and observed cursor separation.
The controller waits for captured motion at the first step and at the destination with the primary button still held.
It uses a four-second observation deadline and always attempts release.
After a resize at step five it requires capture loss, uncaptured motion and unchanged separation through release.
`DRAG_UNCERTAIN` means delivery or release could not be confirmed; inspect the retained event and refresh state before deciding how to proceed.
Never automatically resend that action.

After the initial resize, `test interaction` takes one bounded screenshot before the first canvas click.
It checks the 1440×900 frame, scale, loaded fonts, document, view and canvas bounds, then uses the refreshed target.
This lets WebKit deliver pending resize events before the ordinary drags.
The test checks both the held reading and the rendered cursor stroke.
At scale one, truncate the requested X coordinate to an integer, subtract the canvas origin and 58 px left inset, then divide by the plot width (canvas width minus 80 px).
The other cursor stays at 65% of the ten-division span; only the displayed 0.1 µs rounding is allowed.
`test fault` rejects intermediate stops at 615.5, 485.5 and 464.4 µs for the 443.4 µs destination.

### Visual comparisons

`test visual` runs two sequential disposable desktops and records a separate comparison directory with run IDs, PNG differences and per-case counts.
Each input is sent once; the client waits up to six seconds for the expected selection and matching focus and layout across consecutive observations.
After keyboard return the client verifies visible Settings focus, hovers Settings once, then parks on the plot at 65% width and 55% height.
It verifies actual X11 position, canvas hover, absence of Settings hover, layout, fonts and paused replay frame 1/4.
Compact layouts park after hiding the floating readings.
Each case retains three fixed warm-up screenshots followed by exactly two measured frames.
The first permits a presentation transition; warm-ups two and three and both measured frames must be identical in full RGB.
An unstable warm-up or measured pair fails immediately, without searching subsequent frames.
For each channel the generated 1 V sine must follow the phase of samples 7000–8999 at 1 MSa/s, with periods of 400 and 200 samples and eight vertical divisions per channel.
The two-pixel radius accounts for stroke width and rounding; at least 65% of columns must match independently per channel because the floating readout can obscure part of a trace.
The least visible channel in the reference captures still matched 71%.

Across desktops the controls, bounds, focus, text, scale and both canvas trace color masks must match exactly.
The full RGB comparison permits a difference only within the local 3×3 contrast in both images, so flat pixels must match.
The limits are 1% of pixels, 80 levels peak and 0.05 levels averaged over the frame, using the largest absolute RGB component per pixel; no region is skipped.
Different hover histories can change the rounded focus outline even with identical bounds and focus.

### Resource checks

`test limits` records application RSS and CPU, server peak memory and CPU, progress, latency and shutdown.
Each stalled trial leaves stdin open and stdout unread during a final request burst and requires a writer timeout and a usable new session.
Run `python -m harness.tests.load` after building the offline example for a separate transport check with a Rust simulator and no desktop.

Use a separate private output root per builder.
Each run produces a random subdirectory with numbered events, PNGs, an inventory and a final disposition.
The 256 MiB / 2048 artifact per-run limits exclude temporary guest recordings.
Do not publish these outputs.
The runtime removes its own verified disposable container on exit.
If Docker becomes unavailable, check the exact ID and `isds.run` label in `container.json` before arranging targeted cleanup.
Never prune unrelated resources.
Linux virtual display results cannot qualify physical hardware or native macOS and Windows behavior.

## Hardware boundary

`sh harness/container/docker-harness.sh test hardware --dry-run` exercises synthetic host routing, observations and cleanup.
Every other hardware invocation refuses before any preflight.
There is no live adapter, USB mapping, device tool, operator override, or production launch in this harness.
The dry run is separate from `test all`, the testing MCP and its recovery mode.

[`hardware/policy.py`](hardware/policy.py) defines the future host adapter boundary.
Only a separately authorized operator can establish exclusive ownership; a guest lock cannot exclude another host.
Any future implementation requires independent review of the production package and executable, runtime, controller, successful device-free sandbox and real-dialog rehearsal, wiring and identity, permissions, stop conditions and return procedure.
Require one recorded role-specific slot and current approval for every live attempt.
Check real-account paths, ownership, lock identity and vacancy without repair or forced access.
Transfer a single correlated Logic device once and require one matching guest node with existing permissions.
Stop on competing users, missing evidence, ambiguous routing, bad observations or any timeout.

The synthetic clock allows five minutes including setup (120 seconds), up to two launches (45 seconds each), between-run checks (30 seconds) and at least 60 seconds reserved for return.
The controller needs three advancing observations of the same session and a fresh session after a normal confirmed shutdown.
Close by the earlier of ten seconds from first frame or thirty seconds from launch and allow up to fifteen seconds for close and release.
After proven release, retire the guest, detach once and verify return of the same instrument.
If release or return is uncertain, reserve the slot for operator resolution.
Never force close, reset, blindly detach or try another route.
