# Desktop test harness

Run `sh harness/container/docker-harness.sh test provenance` with Python 3.11+ and `sh harness/container/docker-harness.sh build` with a local Linux Docker Engine and BuildKit.
Use a trusted clean committed checkout and default Docker profiles.
The build downloads digest-pinned Linux base images, Debian dependencies and locked npm and Cargo inputs, then compiles without network.
System package versions are recorded; Debian repositories can change between builds.
The build retains Docker layers and a private `.harness-runs/` record keyed by source and image identity.
Set `ISDS_HARNESS_OUTPUT` to a fresh absolute canonical private path to keep all host evidence elsewhere.
Rebuild after any commit.

The harness is for offline testing only.
It never requires an instrument, host display, host profile, Docker socket inside a container, client registration or published port.
Do not run the normal desktop binary to test the harness: it can start physical acquisition.

Run `sh harness/container/docker-harness.sh test preflight` to check the private display, Zenity, accessibility, package and sandbox.
Read `preflight.json` for the individual results.
If namespace creation is denied, use a host supporting unprivileged Bubblewrap with normal Docker profiles.
An enabled WebKit flag alone cannot demonstrate process isolation.
Keep seccomp, no-new-privileges and WebKit sandboxing enabled.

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
Observe the new state after each action; application work can finish asynchronously.
After stale input, cancellation or a timeout inspect `desktop_status` and refresh references before deciding what to do.
Cancellation suppresses the response; dispatched input can take effect.
`desktop_restart` retains the disposable profile, invalidates all references and advances the generation.
`desktop_stop` and stdin EOF close the owner, accepting its confirmation; the evidence directory survives.
The optional `mcp --recovery` mode enables `desktop_recover` for disposable crash, reload and finalization tests only.
Use `test protocol` for an in-memory controller with the same server and independent SDK and raw clients.
Its tiny PNG is a protocol fixture and provides no native rendering evidence.
