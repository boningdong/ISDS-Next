# Local desktop sessions

`isds-session` lets the first long-running application host a local session in its own process.
No service, network listener or AI credentials are required.
Use `start_shared` for acquisition and control, or the lower-level `start_or_attach` for ownership and status alone.
Both APIs use the same election and connection limits.
Clients own analysis, display settings and any explicit disk recording.
`isds-instrument` shares projection, readings, playback, exact recording and shutdown reporting between the terminal and desktop.
The desktop bridge retains the elected host until explicit shutdown and joins as an operator.
The [CLI](reference.md#read-and-change-a-shared-session) hosts acquisition for `record`, joins existing sessions and uses `short_operation` for ordinary standalone reads.
`inspect`, `configure` and exact CLI capture IDs use attach-only access.
The [interactive scope](reference.md#watch-the-simulated-scope) starts or joins as an operator.
Each [MCP stdio server](mcp.md) starts or joins as a single AI peer and keeps that connection through successive calls.
The terminal inspects control even when frozen or reviewing a clip, and reads current captures independently from local trigger and history decisions.
An explicit recording adds an attach-only observer for the same instance; the terminal takes its display frames from that observer after append.
Standalone `scope --input` bypasses session discovery.

## Shared acquisition

Call `start_shared(source, initial, role)` with `isds_acquisition::Settings`.
The result is `(Option<LiveHost>, SharedClient)`.
Only the winner gets `Some(host)` and applies the initial settings.
Keep that guard alive for the session, even when replacing a client.
The host application joins over the socket before discovery publication and occupies one of eight peer slots.
`attach_shared(source, role)` connects without electing.
A status-only owner rejects shared requests; never fall back to opening a device after an attachment error.

The winner runs one worker, using `Simulator` or `DeviceSource` under the existing reservation.
A device session starts ordinary acquisition immediately, so choose `Source::Simulator` for offline work.
Starts are separated by at least the longer of 16 ms and the requested sample span, without catch-up bursts.
The sample clock and continuity come from each original frame.

### Read and write policy

`inspect()` returns one snapshot of accepted settings, usable capture capabilities, control, retention and worker status.
`rates_hz` lists selectable capture rates; it does not imply confirmed timing or expose every rate advertised by a descriptor.
The device's current minimum and maximum counts both equal its exact preset.
`configure(&snapshot, settings)` checks authority, control epoch, settings revision and limits before committing.
Success increments `revision` and sets `pending` until a pull starts with those settings.
Only one change can wait for the next pull.
An earlier pull may finish afterward with its original revision; compare `latest_revision` or `Capture::revision` and always inspect `Frame::metadata().applied`.
Unknown applied settings remain unknown.

Each connection joins once with `Role::Observer`, `Role::Operator` or `Role::Ai`.
These are application roles for cooperating same-user processes; peer credentials establish the user, not human intent.
Observers only read.
When `controller` is zero operators may configure and an AI client may `claim(&snapshot)` without a prompt.
A nonzero `controller` identifies the sole AI writer by its session-specific `peer` number.
Reads remain available to all roles.
An operator can `reclaim(&snapshot)` immediately during a pull, and the holder can `release(&snapshot)`.
Control changes advance `epoch` independently of settings revisions.
Reclaim preserves already accepted changes and invalidates earlier write permissions, even across another claim.
Detection of disconnect, peer removal, failure or shutdown also revokes the grant.
Expiry occurs at 30 seconds of monotonic time since grant or successful controller configuration, checked before the next operation.
Reads, repeated claims and rejected writes do not extend it.
After a stale or denied request, inspect again and present the change to the caller; never renew control or replay a write implicitly.

### Reading captures

`latest()` returns a complete `Capture`; `exact(identity.capture_id(number))` uses the original session identity and a one-based number.
Capture IDs advance by one across setting changes.
`oldest` and `latest` are both zero before the first frame.
An empty session or future number yields `Unavailable`, an evicted frame `Expired`, and a different origin or instance `Foreign`.
The server evicts oldest first above 32 frames or 32 MiB encoded, so two-channel 65,536-sample volt frames fit 31 at a time.
For recording, start at an explicit number and request consecutive IDs independently of display updates.
Treat expiration as a recording failure, without substituting the latest frame.
No files are created for captures by default.

`SharedError::Rejected` preserves the connection.
On a source fault `inspect().fault` changes from `Running`, further mutations and unavailable new captures return `Failed`, and retained frames remain readable.
Stop the host explicitly to release the reservation before a new start.
`SharedError::Transport` ends the connection, including `Ending` on orderly shutdown or `Lost` after a crash.
`LiveHost::shutdown` stops admission and acquisition, drains transport, joins any outstanding source operation, retires the endpoint and releases the guard.
Check the returned `Report` for the primary failure, device detail, cleanup failure and worker panic.
If any shutdown stage fails, `ShutdownError` carries `transport` and `endpoint` errors separately.
Its `worker` field contains the same `Report` on successful join, or the join error if no report was available.
All stages run before the reservation is released, even when earlier cleanup fails.
The transport deadline cannot interrupt a synchronous device transfer.
Dropping the host performs cleanup without reporting errors.

## Ownership

`short_operation` runs a single callback under the same reservation after stale discovery recovery.
Borrow `DeviceAccess` for identification or capture; the simulator receives no device access.
It starts no worker or listener.
On contention only the observer callback can run, after a successful shared handshake.
The standalone [repeat command](reference.md#repeat-raw-captures) uses `DeviceAccess::repeat` for one bounded batch.
Its observer callback refuses attachment because retained frames cannot establish a fresh acquisition sequence.

`start_or_attach(source, initialize)` attempts one exclusive reservation.
For `Source::Device`, the library takes the same `CaptureOwner` lock at `~/.isds.lock` as [standalone identification](reference.md#identify-on-apple-silicon-macos).
`Source::Simulator` uses `~/.isds/simulator.lock` independently.
Leave both lock files in place across runs.

The winner binds a fresh socket and calls `initialize` with a new identity and optional borrowed device access.
Only successful initialization leads to a published endpoint and `Session::Host`.
Use `Host::parts` to borrow application state and, for a device, call `DeviceAccess::capture` under the existing reservation.
The application owns the settings, source and frames and must stop its own work on teardown.
Keep initialization and state destruction bounded; the transport cannot interrupt application callbacks.

On contention the call waits up to two seconds for a compatible endpoint and returns `Session::Attached` or an error.
No new election occurs in that request, even if the winner dies.
`attach(source)` only looks up and connects to an existing session.
Neither path starts a helper or silently takes over after failure.
An explicit new start may recover a vacant session.

## Paths and trust

### Windows

The Windows backend shares the election, worker, wire protocol and controller rules with Unix.
It uses a trusted private user profile on local NTFS, a stable file reservation without delete sharing, and `.isds/device.pipe` or `.isds/simulator.pipe` containing the eight little-endian bytes of the random instance.
The owner publishes by hard-linking a completed record and retires only a matching instance.
Stale recovery requires a vacant reservation and an absent named pipe.
The local byte pipe name includes the user SID, source and instance.
The first instance rejects a name collision, the pipe DACL grants the user SID access, remote connections are denied and both ends check peer process token SIDs.
Nonblocking pipe operations share the existing turn limits and deadlines.
Use a dedicated private test profile for Windows tests and verify access, reservation, process exit and interrupted writes on that host before deployment.

### Unix

Use one stable absolute home per effective user and a local filesystem supporting advisory locks and hard links.
Home and parent directories must be trusted and free of symlinks.
The runtime directory `~/.isds` must be owned by the user with mode `0700`; sockets and discovery files require `0600`.
Overlong Unix socket paths fail without redirection.
Both ends verify the peer effective user before exchanging application data (`getpeereid` on macOS).
The boundary assumes cooperating processes under one account, stable lock inodes and no malicious same-user path changes.

`device` and `simulator` in that directory are private `isds-session-v1` discovery records.
The JSON object uses strings for `format` and `source`, an unsigned integer for `instance`, and a `socket` object with unsigned `dev` and `ino` fields.
Malformed records cause `Conflict` and stay in place, even when the socket is missing.
Each points to a socket named `d` or `s` plus a random 16-digit lowercase hex instance.
Publication links a complete pending record into place without replacing existing objects.
Only a reservation holder can retire stale discovery state.
It verifies record and socket identity, requires connection refusal before removing a stale socket and preserves ambiguous objects.
A missing socket allows retirement of its validated record.
A crash during startup may leave an unadvertised socket or pending file; subsequent starts use fresh names and leave this residue alone.
Resolve conflicts by checking ownership and contents before any manual cleanup.

## Wire version 1

Each control message is a four-byte unsigned big-endian length followed by 1–65,536 bytes of UTF-8 JSON.
`source`, `kind` and `instance` must be strings, as must `error` when present on a failure.
These examples show bodies in exchange order.
Use the same `source` (`device` or `simulator`) and `instance` throughout.

```json
{"version":1,"source":"device","instance":"000000000000001a","kind":"hello"}
{"version":1,"source":"device","instance":"000000000000001a","kind":"ready"}
{"version":1,"source":"device","instance":"000000000000001a","kind":"status"}
{"version":1,"source":"device","instance":"000000000000001a","kind":"status"}
{"version":1,"source":"device","instance":"000000000000001a","kind":"ending"}
```

The client initiates `hello` and each subsequent `status` request.
The server sends `ready`, responds to `status` with the same identity and sends `ending` unsolicited during orderly shutdown.
Requests are processed serially with one input and output frame per peer.
The server admits eight peers, closes excess connections and services each ready peer once per poll turn.
Handshake, partial input and pending output each have absolute two-second limits; established idle observers may wait indefinitely.
Invalid requests receive a terminal failure when possible, for example:

```json
{"version":1,"source":"device","instance":"000000000000001a","kind":"failure","error":"malformed"}
```

`malformed` covers invalid lengths, schema and operations; `incompatible` covers version or identity mismatch.
The Rust API also distinguishes `Busy` (reservation held without readiness), `Unavailable` (absent endpoint), `UnsafePath`, `Conflict`, `Access`, `Timeout`, `Lost`, `Ending` and other `Io` failures.
Peer rejection, saturation, transport timeouts or crashes can close the connection without a final message.

### Shared operations, API 1

After `ready` the shared client sends `join` once, then serial requests.
The [operation types](../session/src/shared/protocol.rs) define the exact fields, units and errors.
For example:

```json
{"version":1,"source":"simulator","instance":"000000000000001a","kind":"shared","shared":{"api":1,"payload":{"request":{"join":{"role":"observer"}}}}}
{"version":1,"source":"simulator","instance":"000000000000001a","kind":"shared","shared":{"api":1,"payload":{"request":{"exact":{"number":1}}}}}
{"version":1,"source":"simulator","instance":"000000000000001a","kind":"shared","shared":{"api":1,"payload":{"reply":{"op":"exact","outcome":{"rejected":{"reason":"expired"}}}}}}
```

Each reply echoes the operation and contains `state`, `rejected` or `capture`.
Only `capture` carries a binary tail, a [v1 recording](recording.md) containing one frame and its end record.
Its `bytes` field gives the exact length from 1 through 2,097,152 bytes.
The client checks lengths before allocation, checksums, identity and EOF before returning the frame.
The JSON header and binary tail share one two-second output deadline; the client budgets two seconds for the entire exchange.
The server encodes once per pull and pins at most one immutable reply per peer, up to 16 MiB beyond history.
The device TUI and its recording observer use `display_latest` and `display_exact` with the same arguments as `latest` and `exact`.
Only those replies may add `scales` to the capture header: two ordered pairs of unsigned binary64 bit patterns for connector volts per code and connector volts at code zero.
The owner retains the optional estimates with the corresponding immutable entry; an absent or unusable scale leaves both channels raw.
The binary recording tail is unchanged and never persists these estimates.
Use matching host and TUI versions; an old host can reject an unknown operation and end the connection.
Allow separate storage for one source frame, the encoder's payload and output buffers and the immutable copy during publication.
Each client holds at most one 2 MiB receive buffer and a decoder payload bounded by that envelope, plus decoded data and caller-retained frames.
These are data limits; allocator capacity, metadata, JSON and socket buffers also consume memory.

## Shutdown and verification

`Host::shutdown` stops admissions, drains pending replies and ending notifications for at most two seconds, joins transport work, drops state, retires matching paths and releases ownership.
Dropping the host performs the same cleanup without reporting errors.
`Client::wait_for_end(idle)` returns `Ok(false)` after an idle wait, `Ok(true)` on orderly end and an error on loss.
`Client::status` can report `Ending` during shutdown.
Treat terminal events and exchange errors as final; no request is replayed.

Run `cargo test --offline --locked -p isds-session -- --nocapture --test-threads=1` after fetching workspace dependencies.
Tests use temporary child homes, simulation, injected sources and guard acquisition only.
The saturation test uses smaller server send buffers in its child process to force blocked writes.
Run the longer comparison separately with `cargo test --offline --locked --release -p isds-session matched_full_frame_load -- --ignored --nocapture --test-threads=1`.
It compares two active readers with and without a stalled reader, twice each for ten seconds.
The transcript records completed pulls, unique deliveries, peak resident bytes, process CPU seconds, maximum paired read latency and shutdown time.
