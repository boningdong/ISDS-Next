# Architecture standards

## Design principles

- Fix shared causes where they arise.
  Introduce an exception only when the required behavior genuinely differs.
- Give each subsystem a clear responsibility and identify the decisions it owns.
  Callers should be able to use its public contract without knowing its internal representation.

## Boundaries

- Assign ownership of external resources and privileged operations to the subsystem responsible for them.
  Expose only the operations its callers need.
- Define what crosses a boundary, including valid inputs, results and failure conditions.
  When a contract changes, check its producers and consumers together.

## Oscilloscope profiles and drivers

- Give each supported model a profile that describes its channels, valid settings, optional features and revision-specific constraints.
  Keep calibration read from a physical unit separate from model defaults.
- Let compatible profiles share a protocol driver.
  The driver owns device identification, wire formats, startup, acquisition and shutdown.
  Keep platform USB access separate from the protocol.
- Expose capabilities, validated settings, capture data with units and timing, and explicit failures through a shared device interface.
  Reject unsupported operations before issuing commands and report unknown hardware revisions clearly.
- Drive controls from capabilities and keep model identifiers and transport assumptions out of shared analysis, presentation and automation.
  Allow simulated data sources to exercise these paths without USB.
- Start with the ISDS205C only. Defer additional drivers and dynamic plugin loading until required by a concrete device.

## State and persistence

- Identify the authoritative owner of each piece of state.
  Derive other views from it and define when cached copies become invalid.
- Distinguish temporary previews and drafts from committed changes.
  Make it clear which action makes a change durable.
- Use stable identities for objects that can move or change names.
  When changing a stored format, decide how existing data will be read or migrated before writing the new format.
