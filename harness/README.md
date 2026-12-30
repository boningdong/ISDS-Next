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
