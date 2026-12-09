# MDN Scan

<p align="center">
  <a href="https://github.com/MDN-Solutions/MDN-Scan">
    <img src="docs/assets/mdn-mascot.svg" width="260" alt="MDN Solutions mascot">
  </a>
</p>

<p align="center">
  <a href="https://github.com/MDN-Solutions/MDN-Scan/actions/workflows/ci.yml"><img src="https://github.com/MDN-Solutions/MDN-Scan/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="https://github.com/MDN-Solutions/MDN-Scan/actions/workflows/security.yml"><img src="https://github.com/MDN-Solutions/MDN-Scan/actions/workflows/security.yml/badge.svg?branch=main" alt="Security"></a>
  <a href="https://scorecard.dev/viewer/?uri=github.com/MDN-Solutions/MDN-Scan"><img src="https://api.scorecard.dev/projects/github.com/MDN-Solutions/MDN-Scan/badge" alt="OpenSSF Scorecard"></a>
</p>

## Automotive diagnostics with a 3D view of the vehicle

**MDN Scan is a desktop automotive scanner that shows the fault on a 3D model
of the car.** It reads diagnostic trouble codes through an ELM327 adapter and
highlights the affected part, so the mechanic sees *where* the problem is, not
just a code like `P0133`. It runs locally on the workshop's computer and works
fully offline.

## Built for workshops

MDN Scan is made for independent mechanics and small workshops, starting with
the vehicles sold in Brazil. Besides reading and clearing codes, it keeps a
history of each vehicle, its assessments and repairs, and produces a report
for the customer.

It is developed by [MDN Solutions](https://www.instagram.com/mdnsolutions/),
from Olinda, Brazil.

## Features

- **Read and clear codes:** stored, pending and permanent DTCs (OBD-II Modes
  03, 07, 0A and 04), with confirmation and an audit log before clearing.
- **3D vehicle view:** orbit camera, X-ray mode and exploded view by system;
  click a part to see its details.
- **Live data:** real-time sensor readings (PIDs).
- **Workshop records:** vehicle registration, history, assessments and PDF
  reports.
- **Secure by design:** memory-safe Rust where possible, hardened C++20
  binaries, fuzzed parsers and a signed release pipeline.

> **Status:** early development. See the [roadmap](https://github.com/MDN-Solutions/MDN-Scan/issues)
> for what is done and what is next.

## Architecture

| Folder | Contents |
|---|---|
| `godot/` | User interface and 3D view (Godot 4, GDScript) |
| `core/` | Diagnostic core: ELM327, OBD-II, ISO-TP, UDS (C++20) |
| `ext-diag/` | C++ GDExtension exposing the core to Godot |
| `ext-data/` | Rust GDExtension: data, licensing and content packages |
| `bridge-j2534/` | 32-bit helper for J2534 VCIs |
| `app/` | `mdn-scan` command-line tool (temporary, until the Godot export) |
| `tools/` | Python tools: Blender pipeline, FIPE catalog, DTC database, ELM327 simulator |

## Getting started

```bash
# C++ core: build and test
cmake --preset dev && cmake --build --preset dev && ctest --preset dev

# Rust
cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings

# Fix formatting before pushing
scripts/fix-lint.sh
```

Pipeline details (CI, security, releases) are in [docs/PIPELINE.md](docs/PIPELINE.md).

## Contributing

Issues labeled [`good first issue`](https://github.com/MDN-Solutions/MDN-Scan/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22)
are a good place to start. Pull request titles follow
[Conventional Commits](https://www.conventionalcommits.org/) (`feat(elm327): ...`,
`fix(dtc): ...`): they become the commit on `main` and drive the version and
changelog.

## License

See [LICENSE](LICENSE).
