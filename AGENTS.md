# MDN Scan — repository-wide agent instructions

These rules apply to the whole repository. A deeper `AGENTS.md` may add
module-specific rules, but must not weaken these safety and data-integrity
requirements.

## Product intent and current status

MDN Scan is a local, offline desktop automotive diagnostic tool for workshops,
initially focused on vehicles sold in Brazil. The intended product combines
OBD-II diagnostics, a 3D vehicle view, workshop/vehicle/inspection records and
customer reports.

Do not confuse the product roadmap with implemented behavior:

- `core/` and the temporary `app/` CLI currently perform read-only diagnostics.
- `ext-data/` implements local SQLite persistence, scan import and PDF reports.
- `ext-diag/` is the C++ Godot bridge (`MdnScanner`, read-only scan). It builds
  and its engine-free part is tested, but it has not been exercised inside Godot
  yet; the extension is disabled by default.
- `godot/` currently contains project placeholders and extension descriptors,
  not a completed UI or 3D workflow.
- `bridge-j2534/` and the Blender, FIPE and simulator tool directories are
  placeholders unless their implementation is added explicitly.

Do not claim a feature works merely because it appears in the README's product
description. Verify the implementation and tests.

## Architecture and ownership

The intended data flow is:

1. `core/transport` moves bytes over serial or TCP.
2. `core/elm327` configures the adapter and parses ELM327 protocol responses.
3. `core/obd` decodes OBD-II services, PIDs and ECU responses.
4. `core/dtc` models and classifies trouble codes and looks up offline generic
   descriptions; `core/vehicle` validates and decodes VIN information.
5. `core/diag` orchestrates a scan and emits the `ScanReport` JSON contract.
6. `app/` is a temporary CLI consumer. `ext-diag/` exposes the
   diagnostic core to Godot.
7. `ext-data/` validates and imports scan JSON, persists workshop records and
   evidence locally, and creates PDF reports. `godot/` is intended to provide
   the UI and 3D view.

Keep these responsibilities in their owning modules. Do not duplicate protocol
parsing in the CLI, Godot bindings or persistence layer.

## Non-negotiable safety and data rules

- The current diagnostic build is read-only. Do not send vehicle-write
  services, clear DTCs, control actuators, run routines or program modules.
  Service 04 and UDS/KWP write operations must remain rejected by default.
- Clearing codes is planned, not current behavior. Implementing any operation
  that changes vehicle state requires an explicit user request and a separate
  reviewed design for confirmation, authorization, error handling and an audit
  record. Never enable it as a side effect of a read flow.
- Treat adapter, ECU, imported JSON, database and filesystem input as untrusted.
  Validate lengths, ranges, encodings and identifiers at the boundary; bound
  buffers, I/O and work; return explicit errors rather than guessing.
- Never fabricate a reading, DTC, VIN, vehicle identity, diagnosis or missing
  field. Keep unavailable data absent/`null`, preserve raw evidence where the
  schema supports it, and distinguish a warning from a completed measurement.
- Preserve ECU address and DTC kind wherever data is collected or persisted.
  Identical DTC text reported by a different ECU or as a different kind is not
  automatically the same record.
- Generic DTC text is reference information, not a definitive diagnosis.
  Manufacturer-specific codes must not be assigned generic descriptions.
  Present uncertainty neutrally and retain report disclaimers.
- The product works offline and stores workshop, owner, plate, VIN and
  inspection information locally. Do not add telemetry, upload, remote lookup,
  or third-party transmission of this data without an explicit product and
  privacy decision. Preserve deletion/backup behavior and minimize exposure of
  personal data in logs and test fixtures.
- User-facing messages and report content are pt-BR. Technical error codes and
  serialized keys are stable machine-readable contracts; do not casually rename
  them.

## Compatibility, security and workflow

- Read the owning module's `AGENTS.md`, public headers and tests before changing
  its behavior. Make the smallest change that preserves existing contracts.
- Preserve the C++20 and Rust 2024 workspace requirements and supported
  Windows/Linux builds. Follow existing formatters, warning settings and
  error/result types.
- Keep C++ dependencies, GitHub Actions, tools and Rust dependencies pinned and
  verified as described in `docs/PIPELINE.md`. Do not introduce unpinned
  downloads or dependencies for convenience.
- New C++ targets must use `mdn_scan_target_defaults`; new parser code for
  external bytes needs focused tests and a fuzz target where practical.
- Run the smallest relevant tests first, then the documented checks affected by
  the change. Do not weaken tests, sanitizers, fuzzing, hardening, warnings or
  CI to make a change pass.
- Do not edit generated artifacts by hand. Update their source of truth and
  regenerate them using the owning tool.
- For schema, JSON, GDExtension or CLI contract changes, update all direct
  consumers and fixtures in the same change.

## Validation commands

Use the repository's documented commands where applicable:

```sh
cmake --preset dev
cmake --build --preset dev
ctest --preset dev
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --all-features
scripts/fix-lint.sh
```

The CMake build includes Rust by default and requires Rust 1.89+. If only
validating C++, `-DMDN_SCAN_BUILD_RUST=OFF` may be used; report that limitation
instead of implying the Rust extension was validated.
