# ISDS Next

ISDS Next brings the **InstruStar ISDS205C** USB oscilloscope to macOS.
Compare two signals, find the edge that matters and save a recording you can explore later with the scope unplugged.
You can also try the whole workflow with a built-in signal simulator.

![ISDS Next desktop showing both oscilloscope channels in Space Age](docs/images/space-age.png)

*Space Age · A 1 kHz square wave from a connected ISDS205C.*

## Explore a signal

Set a rising or falling edge trigger to line up repeating pulses, or use **Single** to hold the first frame that matches.
Drag the overview to center a transition, then zoom in.
Place two cursors to measure the time between edges, then switch to **Spectrum** to see which frequencies stand out.

When you start recording, ISDS Next saves both channels at full resolution.
You can freeze the display to inspect a detail while the recording continues.
Open the resulting [`.isds` file](docs/recording.md) later to step through individual frames or use the command line to export samples as CSV.

![ISDS Next desktop showing the same two channels in Cyberpunk](docs/images/cyberpunk.png)

*Cyberpunk · The same capture in a different instrument style.
Both views use the desktop interface rendered in WebKit.*

## One capture, several ways to work

The [desktop app](gui/README.md) and [interactive terminal](docs/reference.md#watch-the-simulated-scope) share a Rust library for measurements, recording and playback.
The first app to start a [local session](docs/local-sessions.md) hosts acquisition.
Other clients can read the same captures without opening another connection to the scope.

```mermaid
flowchart TD
    desktop[Desktop] --- core[Shared Rust library]
    terminal[Interactive terminal] --- core
    cli[CLI] --- core
    ai[AI via MCP] --- core
    core --- scope[ISDS205C scope]
    core --- simulator[Simulator]
    core --- recordings[Recordings]
```

For example, you can watch the waveform on the desktop and use the [`isds` command line](docs/reference.md#read-and-change-a-shared-session) to fetch a particular capture by ID for a script.
The [Model Context Protocol (MCP) server](docs/mcp.md) gives automation clients access to that session too.
You can reclaim control of sampling settings from an AI client at any time.

## Try it without hardware

On Apple Silicon macOS, install the [build prerequisites](docs/reference.md#identify-on-apple-silicon-macos), then run these commands from the repository root in a true-color terminal:

```sh
cargo build --locked -p isds
./target/debug/isds scope --simulate
```

Channel 1 shows a 2.5 kHz pulse train that stays high for 40% of each cycle.
Channel 2 shows how a resistor and capacitor smooth those pulses.
Press **Space** to freeze the traces, **C** for cursors and **V** to switch views.
Press **q** to quit and confirm with **Y** if prompted.

Keep `--simulate` in the command above.
The desktop app normally attempts USB acquisition on launch; use [desktop offline mode](gui/README.md) to open a recording without accessing hardware.

## Hardware support

Physical capture is experimental and currently targets the ISDS205C(1.1) with descriptor revision `0x08`.
Treat voltages as estimates.
The sampling clock and continuity between samples remain unverified, so gaps can distort timing and frequency readings.
Read the [device limitations](docs/reference.md#raw-device-input) before connecting a scope.

**Documentation:** [Full reference](docs/reference.md) · [Desktop](gui/README.md) · [Terminal](docs/reference.md#watch-the-simulated-scope) · [Sessions](docs/local-sessions.md) · [Recordings](docs/recording.md) · [MCP](docs/mcp.md)
