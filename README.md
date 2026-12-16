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

- **Read codes:** stored, pending and permanent DTCs (OBD-II Modes 03, 07 and
  0A), with offline pt-BR descriptions. Clearing codes (Mode 04), with
  confirmation and an audit log, is planned: the current build is read-only and
  refuses every service that writes to the vehicle.
- **3D vehicle view:** orbit camera, X-ray mode and exploded view by system;
  click a part to see its details.
- **Live data:** real-time sensor readings (PIDs).
- **Workshop records:** vehicle registration, history, assessments and PDF
  reports.
- **Mileage integrity:** odometer history from inspections, OBD-II readings
  (PIDs 0xA6, 0x31, 0x21) and documents, stored append-only with their raw
  evidence; deterministic analysis that reports patterns and their possible
  legitimate explanations, never a verdict of tampering. See
  [docs/VEHICLE-INTEGRITY.md](docs/VEHICLE-INTEGRITY.md).
- **ECU calibration files (remap):** BIN, Intel HEX and S-record files kept
  unchanged in two read-only copies with SHA-256 and CRC-32, ORI/MOD projects
  with an append-only history, byte comparison by address and a PDF report.
  Read and analysis only: nothing is written to the ECU, no map is guessed and
  no ECU checksum is corrected. See [docs/ECU-REMAP.md](docs/ECU-REMAP.md).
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

## Requirements

- CMake 3.25+ and Ninja
- A C++20 compiler; CI builds with GCC 13, Clang 20 and MSVC 2022 (Clang is
  needed for the `asan`, `tsan` and `fuzz` presets)
- Rust 1.89+ (`ext-data`); configure with `-DMDN_SCAN_BUILD_RUST=OFF` to skip it
- Python 3.11+ (optional): checks that the DTC table matches its source
- Network access on the first configure: GoogleTest and Corrosion are
  downloaded and verified against pinned hashes/commits

## Getting started

```bash
# C++ core: build and test
cmake --preset dev && cmake --build --preset dev && ctest --preset dev

# Rust
cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --all-features

# Integration tests against the ELM327-emulator (pinned in
# .github/requirements/obd-emulator.txt), listening on port 35000
MDN_SCAN_OBD_ENDPOINT=127.0.0.1:35000 ctest --test-dir build/dev -L integration

# Fix formatting before pushing
scripts/fix-lint.sh
```

The `mdn-scan` command-line tool talks to a real adapter (read-only):

```bash
build/dev/app/mdn-scan ports                         # list serial ports
build/dev/app/mdn-scan scan --port /dev/ttyUSB0      # or --tcp 192.168.0.10:35000
build/dev/app/mdn-scan scan --port COM3 --output scan.json
```

Mileage integrity (`mdn-scan km`; the database commands need the Rust build):

```bash
build/dev/app/mdn-scan km init    --db mdn.db       # creates/updates the database; never erases
build/dev/app/mdn-scan km vehicle add  --db mdn.db --plate ABC1D23 --make VW --model Gol --year 2019
build/dev/app/mdn-scan km vehicle list --db mdn.db  # number of each vehicle
build/dev/app/mdn-scan km read --port /dev/ttyUSB0 --output km.json   # vehicle, read-only
build/dev/app/mdn-scan km import  --db mdn.db --plate ABC1D23 --obd km.json   # or --vehicle-id 1
build/dev/app/mdn-scan km import  --db mdn.db --inspection 12
build/dev/app/mdn-scan km add     --db mdn.db --vehicle-id 1 --km 85000 \
    --date 2025-03-10 --source historical --reference "NF 4471"
build/dev/app/mdn-scan km history --db mdn.db --vehicle-id 1
build/dev/app/mdn-scan km analyze --db mdn.db --vehicle-id 1 [--save] [--json]
build/dev/app/mdn-scan km report  --db mdn.db --vehicle-id 1 --output km.pdf
```

Backup of the whole database in one file. Importing replaces all the data: the
file is validated first and the current data is saved next to the database. A
reminder appears when the last backup is older than 7 days. Calibration files
(`remap`) are kept in a folder, outside the database: copy it as well.

```bash
build/dev/app/mdn-scan km backup export --db mdn.db --output backup-2026-12-15.db
build/dev/app/mdn-scan km backup import --db mdn.db --input backup-2026-12-15.db --yes
build/dev/app/mdn-scan km backup status --db mdn.db [--remind-days 30]   # 0 turns it off
```

ECU calibration files (`mdn-scan remap`; files only, never the ECU):

```bash
build/dev/app/mdn-scan remap diff original.hex modificado.bin --base 0x08000000
build/dev/app/mdn-scan remap init    --db mdn.db
build/dev/app/mdn-scan remap new     --db mdn.db --name "Amarok stage 1" --plate ABC1D23
build/dev/app/mdn-scan remap import  --db mdn.db --project 1 --role ori --file original.hex
build/dev/app/mdn-scan remap import  --db mdn.db --project 1 --role mod --file stage1.bin --base 0x08000000
build/dev/app/mdn-scan remap compare --db mdn.db --project 1 --mod 2
build/dev/app/mdn-scan remap report  --db mdn.db --project 1 --output projeto-1.pdf
```

On Linux, serial access needs the `dialout` group. Godot loads the data
library from `godot/bin/` (see `godot/bin/mdn_data.gdextension`). The C++
bridge `ext-diag` (node `MdnScanner`, read-only scan) is not part of the default
build; it compiles on Linux and Windows but has not been exercised inside Godot
yet:

```bash
cmake --preset dev -DMDN_SCAN_BUILD_GDEXTENSION=ON   # downloads godot-cpp (pinned)
cmake --build --preset dev --target mdn_diag         # writes godot/bin/libmdn_diag.*
```

Pipeline details (CI, security, releases) are in [docs/PIPELINE.md](docs/PIPELINE.md).
Building and testing in a container (Linux, macOS Intel), the development
container and the command-line image: [docs/DOCKER.md](docs/DOCKER.md).

## Contributing

Issues labeled [`good first issue`](https://github.com/MDN-Solutions/MDN-Scan/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22)
are a good place to start. Pull request titles follow
[Conventional Commits](https://www.conventionalcommits.org/) (`feat(elm327): ...`,
`fix(dtc): ...`): they become the commit on `main` and drive the version and
changelog.

## License

MDN Scan is released under the [MIT License](LICENSE).

The Liberation Sans fonts embedded in the PDF reports
(`ext-data/assets/fonts`) keep their own license, the SIL Open Font License
1.1 ([LICENSE-LiberationSans.txt](ext-data/assets/fonts/LICENSE-LiberationSans.txt)).
