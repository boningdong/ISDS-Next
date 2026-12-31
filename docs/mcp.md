# Local MCP server

## Connect with simulated input

Follow the [build instructions](reference.md#identify-on-apple-silicon-macos).
In a trusted local MCP client, select stdio and supply the equivalent of this launch configuration, replacing the absolute path:

```json
{
  "command": "/absolute/path/to/target/debug/isds",
  "args": ["mcp", "--simulate"]
}
```

Use the same trusted home directory as the TUI and CLI, subject to the [local session access rules](local-sessions.md#paths-and-trust).
The server starts or joins acquisition immediately, even before protocol initialization.
A new simulator starts at 1,000,000 Hz with 16,384 samples per channel.
Joining preserves the owner's settings.
The server needs no account, provider credentials, installed service, network listener or recording file.
The client can retain or transmit tool results according to its own configuration.

An explicit source is mandatory and fixed for the connection.
The only alternative, `--device`, can start physical acquisition immediately.
**Physical testing is suspended after a shutdown timeout.**
Do not enable that option during the suspension.
The [experimental device limitations](reference.md#raw-device-input) apply.

## Tools

The server supports MCP `2025-06-18`.
Initialize, send `notifications/initialized`, then use `tools/list` for required arguments and `tools/call` for operations.
`ping` also works during initialization.
The JSON object in `structuredContent` is repeated as JSON text in the first content block for compatibility.
Pass session, epoch, revision and capture numbers as canonical unsigned decimal **strings**, preserving all 64 bits.

| Tool           | Required arguments                                               | Result                                             |
| -------------- | ---------------------------------------------------------------- | -------------------------------------------------- |
| `status`       | None                                                             | Shared state, `peer` ID and `owner` boolean         |
| `capabilities` | None                                                             | Channels, selectable rates and sample count limits  |
| `capture`      | `capture_id`                                                     | Exact frame with full-resolution channel samples    |
| `measure`      | `capture_id`, integer `channel` ID                                | Full-frame statistics, quality and pulse result     |
| `claim`        | `session`, `epoch`                                               | State with this peer as exclusive controller        |
| `configure`    | `session`, `epoch`, `revision`, `rate_hz`, `samples_per_channel` | State after acceptance of both integer settings     |
| `release`      | `session`, `epoch`                                               | State after returning control to operators          |

### Read one frame

Use `status` to read the [CLI inspect fields](reference.md#read-and-change-a-shared-session).
When `capture_id` is null there is no published frame yet.
Check `fault` before requesting another status.
Pass the full returned object to both frame tools; for example, the arguments for `measure` could be:

```json
{"capture_id":{"origin":"simulated","session":"123","number":"2"},"channel":1}
```

The corresponding CLI invocation is `isds measure --simulate --capture-id simulated:123:2 --channel 1 --json`.
Use actual IDs and compare its `result` with `structuredContent`.
The [JSON v1 frame fields](reference.md#json-version-1) preserve units, timing, gaps, quality and unknown values.
Reading a capture does not pin it in [bounded history](local-sessions.md#reading-captures).
An evicted ID returns `capture_expired`; choosing a newer frame is an explicit caller decision.
Large frames can exceed the client's message or context budget; use `measure` when only statistics are needed.

### Change settings

Each stdio connection is one AI peer.
All callers sharing it share the same authority.
Reads remain available under exclusive control.
`owner` describes the process hosting acquisition, independently of permission to write.

1. Use `status` and `capabilities` to inspect the session.
2. Pass the observed `session` and `epoch` to `claim`.
   A successful claim requires no human confirmation and the scope shows `AI #` followed by the controlling peer ID.
3. Pass `session`, the **new** `epoch` and `revision` from that reply to `configure` with a supported rate and count.
   For example, supply `rate_hz: 1000000` and `samples_per_channel: 1600` for the simulator.
4. Compare `latest_revision` with the returned `revision` and check each frame's own revision and applied settings.
   A pull already in progress can still publish its original settings.
5. `release` using the current grant when done.

The human can reclaim immediately with Ctrl-G.
Control expires after 30 seconds since claim or successful controller configuration, checked at the next operation.
Reads, denied requests and repeated claims do not renew the lease.
After `stale_control`, `control_denied`, `settings_pending` or `stale_revision`, inspect again and make a fresh decision.
No write or claim is retried automatically.

## Transport and shutdown

Use dedicated stdin and stdout pipes with one UTF-8 JSON-RPC message per line.
The server processes calls in order and accepts up to 65,536 bytes before each newline.
Notifications never invoke tools.
Malformed JSON, invalid requests, unknown methods and unknown tools use JSON-RPC errors.
Tool failures set `isError` and include `error.code` and `error.message` using the [CLI error identifiers](reference.md#errors-and-exit-status).
Diagnostics go to stderr; `--json` is invalid.
Oversized input, output failure or a response blocked for five seconds ends the connection.
Discard any partial response and inspect the session before deciding whether to repeat an operation.

Close stdin to finish; incomplete trailing input is discarded.
An attachment disconnects and loses its grant.
A hosting process ends the shared session, signals attachments and releases its reservation after worker cleanup.
On shutdown or connection loss, attached servers exit with a stderr diagnostic even while idle.
A fresh launch is required to elect another host.
Check process exit status and stderr for acquisition and cleanup errors.

## Verify locally

Run from the workspace root using Python 3.11 or newer, `uv` and the [build prerequisites](reference.md#identify-on-apple-silicon-macos).
Cargo and `uv` can download missing dependencies into their caches.
The scripts launch only explicit simulators and use disposable private homes, including temporary session files and an explicit recording in the control test.
They need no provider key or device.

```sh
cargo build --release --locked -p isds
cargo test --locked -p isds --test mcp
python3 cli/tests/mcp/stdio.py target/release/isds
cargo test --release --locked -p isds --test mcp_fixture --no-run
```

Replace `FIXTURE` below with the test executable path printed by the last command.
The [reference client](../cli/tests/mcp/reference.py) uses the official Python MCP SDK pinned in the script.
The [fixture](../cli/tests/mcp_fixture.rs) holds two simulated pulls while the production server and CLI read the same retained frame.
The script checks both full arrays, measurements and rejection after eviction.

```sh
uv run cli/tests/mcp/reference.py target/release/isds FIXTURE
PYTHONDONTWRITEBYTECODE=1 uv run cli/tests/mcp/control.py target/release/isds
```

The [control test](../cli/tests/mcp/control.py) uses two SDK connections and a 120×30 pseudo-terminal.
Allow about 35 seconds for conflicts, recording, human reclaim, release, inactivity expiry and disconnect.
Run Python with assertions enabled.

### Exercise all desktop launch orders

On macOS, after the release build above, run:

```sh
PYTHONDONTWRITEBYTECODE=1 uv run --offline cli/tests/mcp/matrix.py target/release/isds
```

The [matrix](../cli/tests/mcp/matrix.py) uses the same Python and SDK prerequisites plus pinned `pyte` and `psutil`.
The offline command requires cached dependencies; omit `--offline` to allow `uv` to fetch missing packages.
Use an ordinary user account with permission to inspect its child processes.
Each run creates a disposable private home under `/private/tmp`, starts the simulated scope on a 120×30 pseudo-terminal, records to a temporary clip and opens a local SDK connection.
Expect six ordered passes and three simultaneous starts, each with one lock and socket owner.
The scope-first comparison freezes a displayed ID, checks both channels against CLI and SDK reads, reclaims from Help and compares the finalized replay by stored frame position.
Only the live replies include the settings revision.
Allow temporary disk space for recording and keep the transcript for any failed ordering.
These checks establish simulator behavior only.
