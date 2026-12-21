# ISDS Next

ISDS Next aims to bring the InstruStar ISDS205C USB oscilloscope to macOS, with a shared Rust engine for terminal and Android applications.
The `isds` CLI supports identification and single raw capture on the ISDS205C(1.1) with descriptor revision `0x08`.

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

## Capture a raw frame

Use the same build, Logic switch and exclusive access requirements as identification.
The command uses the same lock and handshake and accepts no extra arguments.

```sh
./target/debug/isds capture
```

Capture requests CH1 and CH2 at 1,000,000 Sa/s and retains 16,384 samples per channel.
Other advertised rates are unavailable for capture.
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
For this qualified 205C(1.1) revision `0x08` preset, the driver provisionally continues on status `0x10` as well as the usual `0x01` only for the exact 1 MSa/s and per-channel `0x006e` fine gain requests.
The effective sampling rate and the meaning of `0x10` remain unconfirmed by the reply alone.
Transfer budgets are five seconds each for identification and acquisition, plus two seconds for cleanup; OS interface release is separate.
On timeout or failed shutdown, preserve the trace and check the scope before further work.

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
