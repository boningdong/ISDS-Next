# ISDS Next

ISDS Next aims to bring the InstruStar ISDS205C USB oscilloscope to macOS, with a shared Rust engine for terminal and Android applications.
This independent project is in the planning stage. There is no runnable application yet.

The ISDS205C is the only initial hardware target.
Each model will have a profile describing its capabilities, and related models can share a protocol driver.
The aim is to add future oscilloscopes, including other brands, without rewriting the analysis engine or interfaces.

## First milestone

Capture both analog channels repeatedly on macOS, close the connection, then reopen the scope without unplugging it.
An early experiment with a modified [Star Oscilloscope](https://github.com/necaticakaci/star-oscilloscope) driver returned one capture, but subsequent attempts timed out.
Voltage accuracy and sample continuity still need verification against a known signal.

## Planned interfaces

- `isds`: command-line capture and measurements with structured output for scripts.
- Interactive terminal: live waveforms, triggering, cursors, recording and playback.
- Android: standalone operation through USB host mode, with layouts for phones and foldables.
- Automation: shared access to the current session, with one controller at a time.

See [repository instructions](AGENTS.md) for the engineering standards.
