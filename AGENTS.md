# ISDS Next repository instructions

## Project scope

ISDS Next is a Rust oscilloscope project for terminal tools and the Tauri desktop, initially targeting only the InstruStar ISDS205C while keeping model profiles and communication protocols separate so other manufacturers' devices can be added later.
Keep the reusable `instrument` operations independent of both presentation frameworks and preserve a future Android path.

## Documentation policy

Use this file as the entry point for project instructions.
Keep active standards in `docs/` and separate them from plans, progress reports and historical decisions.
Link to the file that defines a rule, command or contract so readers can find its current definition.
With every change, review the affected guidance here and in the linked standards.
Update or remove obsolete guidance in the same change.

## Engineering standards

- [Coding](docs/coding-standards.md)
- [Architecture](docs/architecture-standards.md)
- [File organization](docs/file-organization-standards.md)
- [Testing and verification](docs/testing-standards.md)

## Working agreement

Use the [Docker desktop harness](harness/README.md) for development and UI or functional verification when its prerequisites pass.
Check for the standard shared image before building, reuse it only for the verified commit and run each check in a clean container.
At ticket or batch close, list leftover temporary images and containers and ask for explicit approval before removing them.

- Clarify open questions that affect expected behavior before implementing a change.
- Keep mechanical formatting and broad renames separate from behavior changes.
- Report the outcome, checks performed and any behavior that remains unverified.
