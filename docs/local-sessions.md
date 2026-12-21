# Local desktop sessions

`isds-session` lets the first long-running application host a local session in its own process.
No service, network listener or AI credentials are required.
The library handles reservation, discovery and connection lifetime.
It does not start acquisition, record samples or provide control, measurement or frame access over IPC.

## Ownership

`start_or_attach(source, initialize)` attempts one exclusive reservation.
For `Source::Device`, the library takes the same `CaptureOwner` lock at `~/.isds.lock` as [standalone identification](../README.md#identify-on-apple-silicon-macos).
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

Each message is a four-byte unsigned big-endian length followed by 1–65,536 bytes of UTF-8 JSON.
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

## Shutdown and verification

`Host::shutdown` stops admissions, drains pending replies and ending notifications for at most two seconds, joins transport work, drops state, retires matching paths and releases ownership.
Dropping the host performs the same cleanup without reporting errors.
`Client::wait_for_end(idle)` returns `Ok(false)` after an idle wait, `Ok(true)` on orderly end and an error on loss.
`Client::status` can report `Ending` during shutdown.
Treat terminal events and exchange errors as final; no request is replayed.

Run `cargo test --offline --locked -p isds-session -- --nocapture --test-threads=1` after fetching workspace dependencies.
Tests use temporary child homes, injected state and guard acquisition only.
The saturation test uses smaller server send buffers in its child process to force blocked writes.
