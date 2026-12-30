# Restricted offline CLI checks

On an ordinary Apple Silicon macOS account with Python 3.11+, Xcode command line tools and the locked Cargo dependencies already cached, use this command from the repository root.
Choose a new directory under a trusted private parent outside Git.

```sh
python3 -B cli/tests/qualification/offline.py /absolute/private/path/new-run
```

The harness builds separate release targets offline and creates disposable short fixture homes for the local sockets.
It keeps build logs, synthetic inputs, command results, diagnostics and any committed bytes under the supplied directory.
Treat all evidence as private.
The command never needs access to a physical instrument.

## What runs

The harness builds `isds` with both checked compiler configurations `isds_qualification` and `isds_offline_fixture`.
The second removes real USB enumeration and handle operations at compile time.
The first restricts dispatch to a single supervised invocation and requires a private control socket and diagnostic descriptor.
Neither configuration is a Cargo feature.
The harness checks the build marker, symbols and executable hash before use.
It sends only replay requests to its ordinary executable.
Never substitute an installed, ordinary or hardware-capable binary for the fixture.

`offline.py` creates the transfer script, injects faults and reconciles each exit.
`validator.py` owns the parent side of the one-request-at-a-time protocol and checked evidence storage.
It pins the child streams before launch, checks their append-only prefixes and verifies immutable numbered messages before each acknowledgement.
`inventory.py` records names, file identities and link counts after exit, before diagnostics are parsed.
`retained` and `retained-report` deny directory writes after link until the child exits.
Only the original staging name and destination may share the trusted inode on cleanup failure.
The harness saves the actual destination bytes, checks the staged digest and both original frames, and replays both positions and channels before teardown.
Clean success still requires one link.
The `reject-*` fixtures challenge identity, link count, mode, digest and valid-CRC content independently.
An unresolved staging cleanup leaves both the displaced original and the substitute untouched for inspection.
`decisions.py` checks first-cause records and the ordering of reservation, teardown and release.
`oracle.py` checks protocol events, waveforms, exact v1 bytes, CLI output and measurements independently of Rust.
`cli/src/qualification.rs` owns the child state and delegates to the same session, driver, measurement and recording paths as ordinary commands.
The restricted trace replaces ordinary USB stderr tracing.
The validator trusts the pinned descriptor decoder and echo checks; it does not retain descriptors or arbitrary replies.

## Limits

The owner rejects foreign peers and stops on observed interference.
An unaccepted connection can remain queued.
Each action challenge expires after 250 ms or at the earlier applicable deadline, including time waiting for the response and reservation.
The last local decision cannot detect subsequent loss before an already authorized synchronous call.
Check the final file independently even when reporting fails.
The 500 ms append-to-join target is evaluated after exit.
The `overdue` negative test requires `shutdown_pass: false` even though the child exits successfully and commits a file.
These checks establish scripted behavior only; they authorize no physical operation and establish no ordinary hardware, timing, stability or accuracy claim.
