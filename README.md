# ISDS Next

ISDS Next aims to bring the InstruStar ISDS205C USB oscilloscope to macOS, with a shared Rust engine for terminal and Android applications.
The `isds` CLI can identify the ISDS205C(1.1) with descriptor revision `0x08`.

The ISDS205C is the only initial hardware target.
Each model will have a profile describing its capabilities, and related models can share a protocol driver.
The aim is to add future oscilloscopes, including other brands, without rewriting the analysis engine or interfaces.

## Identify on Apple Silicon macOS

Use a normal user account with Xcode Command Line Tools, Rust 1.89 or later, `pkg-config` and libusb 1.0 (tested with 1.0.30).
Homebrew provides the USB dependencies via `brew install pkg-config libusb`.
No custom system driver is required.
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

Identification takes an exclusive lock on `~/.isds.lock` before USB discovery.
The empty lock file stays in place between runs.
The command checks the handshake and descriptor, releases the interface and prints the model, channels and advertised rates in samples per second.
It sends no acquisition or settings commands.
Failures return nonzero with a diagnostic on stderr.
Set `ISDS_USB_TRACE=1` to log interface events and transfer lengths on stderr without payloads.
If identification times out, stop and check the scope before further use.

## Remaining first milestone

Capture both analog channels repeatedly on macOS, close the connection, then reopen the scope without unplugging it.
An early experiment with a modified [Star Oscilloscope](https://github.com/necaticakaci/star-oscilloscope) driver returned one capture, but subsequent attempts timed out.
Voltage accuracy and sample continuity still need verification against a known signal.

## Planned interfaces

- `isds`: command-line capture and measurements with structured output for scripts.
- Interactive terminal: live waveforms, triggering, cursors, recording and playback.
- Android: standalone operation through USB host mode, with layouts for phones and foldables.
- Automation: shared access to the current session, with one controller at a time.

See [repository instructions](AGENTS.md) for the engineering standards.
