# Vehicle integrity: mileage

The mileage module keeps the odometer history of a vehicle and checks it with
fixed, documented rules. It **reports patterns in the stored data and the
legitimate explanations that those patterns do not rule out**. It never states
that a vehicle was tampered with, never writes to the vehicle, and never
changes a stored value.

## Architecture

| Part | Where | Role |
|---|---|---|
| OBD reading | `core/src/diag/mileage.cpp` (C++) | `mdn-scan km read`: VIN (09 02) and PIDs 0xA6, 0x31, 0x21 of service 01, only when a module declares them in its support bitmap |
| Domain and rules | `ext-data/src/mileage/` (Rust) | Types, confidence criteria, analysis rules (pure, deterministic) |
| Persistence | `ext-data/src/db.rs` (Rust) | Migration 3, append-only observations, imports, stored analyses |
| PDF | `ext-data/src/report.rs` (Rust) | Mileage report, same layout, fonts and footer as the inspection report |
| CLI | `ext-data/src/bin/mdn-scan-km.rs` | `init`, `vehicle add\|list\|edit`, `history`, `analyze`, `add`, `import`, `report` |

`mdn-scan km <command>` forwards every command except `read` to `mdn-scan-km`,
installed next to `mdn-scan`. It is a separate process on purpose: `mdn-scan`
is built with Intel CET (IBT and shadow stack), which Rust code does not
support yet, and loading Rust code into it would disable that protection. In a
build with `MDN_SCAN_BUILD_RUST=OFF`, `mdn-scan km read` still works and the
other commands print that `mdn-scan-km` is not available.

The Godot interface is not part of this stage. ECU calibration files (remap, stage 2) are described
in [ECU-REMAP.md](ECU-REMAP.md).

## What is measured

| Source | Meaning | Stored as |
|---|---|---|
| PID 0xA6 | Total distance (odometer) reported by a module, 0.1 km resolution | `electronic`, `odometer` |
| PID 0x31 | Distance since the diagnostic codes were cleared (partial, saturates at 65535 km) | `electronic`, `distance_since_codes_cleared` |
| PID 0x21 | Distance travelled with the MIL on (partial) | `electronic`, `distance_with_mil_on` |
| Inspection | Odometer typed by the technician (`inspections.odometer_km_reported`) | `inspection`, `odometer` |
| Manual entry | Value typed by the user | `manual`, `odometer` |
| Historical record | Value taken from a document (invoice, service book...), with its reference | `historical_record`, `odometer` |

Only odometer values are compared with each other. 0x21 and 0x31 are not the
vehicle's mileage: they are used only to check the odometer of the same ECU
and session.

PID 0xA6 is optional in SAE J1979 and many vehicles do not report it.
Manufacturer-specific readings (dashboard, ABS, BCM over UDS) are **not
implemented**: the data model (`module`, `ecu_address`, `service`, `pid`,
`raw_response`) can hold them, but no request is sent and none is invented.

## Data and integrity (migration 3)

Migration 3 only adds tables. Nothing existing is changed or derived on
upgrade; old inspections can be imported explicitly
(`mdn-scan km import --inspection <n>`).

- `mileage_observations`: one row per value, with source, quantity, the value
  **as given** and its unit (`km` or `mi`), the value in whole km, date of the
  value (`observed_at`, nullable for undated records), date of storage,
  module, ECU address, service, PID, VIN, protocol, origin, raw response,
  document reference, notes, import key and a SHA-256 of the canonical text of
  those fields.
- `mileage_analyses` and `mileage_inconsistencies`: analyses that were saved
  (`analyze --save`, and every `report`), with the observations they used and
  excluded, their findings and limitations.

Guarantees:

- **Append-only:** triggers abort any `UPDATE` of an observation, an analysis
  or a finding. The only change allowed is the foreign key action that clears
  `inspection_id` when an inspection is deleted; the import key keeps the
  original reference. Corrections are new observations that explain themselves.
- **Validation before storage:** value finite, 0 to 9,999,999 km; date not
  before 1970; VIN in the standard format; inspection of the same vehicle; a
  historical record needs a reference; partial counters only from OBD; an
  electronic value must be exactly what its raw bytes decode to (a value
  without its evidence is not stored as a reading).
- **Transactions:** each import and each saved analysis is one transaction;
  on any error nothing is stored.
- **Idempotent imports:** the same inspection value, inspection reading or OBD
  session (identified by the SHA-256 of the document) is never stored twice.
- **Tamper evidence:** the analysis recomputes each row's SHA-256 and checks
  that the whole km it compares is still the stored value converted; a row
  changed outside the application (for example after dropping the triggers)
  is reported and left out. The hash has no key: it detects edits, it does
  not prevent them, and someone who recomputes it is not detected. Notes, the
  import key, the linked inspection and the storage date are not covered.
- **Cascade:** deleting a vehicle (LGPD erasure) deletes its mileage evidence
  and analyses, like its inspections.

## Confidence (methodology v1)

A category with fixed criteria, **not a probability**:

- **High:** electronic reading, dated, whose raw response decodes to the
  stored value.
- **Medium:** dated value typed in an inspection; dated manual or historical
  value with a document reference.
- **Low:** everything else (undated, no reference, electronic without
  verifiable bytes).

## Rules (version 1)

Tolerance: 2 km by default (`--tolerance-km`): the dashboard shows whole km
(up to 1 km of truncation), 0xA6 has 0.1 km resolution and values are stored
rounded. The tolerance used is stored with each analysis and printed.

| Rule | Finding |
|---|---|
| R1 | Row whose fields do not match its SHA-256, or whose km does not match its value: `evidence_altered`, excluded |
| R2 | Undated: excluded from the chronology; more than one day in the future: `future_date`, excluded |
| R3 | VIN different from the vehicle's: `vin_mismatch`, excluded from comparisons |
| R4 | Same km, same channel, same UTC day: `duplicate`, compared once |
| R5 | Different channels in the same inspection or within one hour disagree: `module_divergence` |
| R6 | Lower than an earlier value of the same channel: `rollback`; of another channel: `incompatible_with_history` |
| R7 | 0x21/0x31 above the odometer of the same ECU and session: `counter_above_odometer` |

Channels: every declared value (manual, inspection, document) is what the
dashboard showed (`painel`); each ECU is its own channel (`ecu:7E8`).

Each finding lists the observations involved, the confidence of the weakest
one, a justification and its possible legitimate explanations (module
replacement, typing error, miles and km mixed up — detected by the 1.609344
ratio —, record of another vehicle, read error...).

Classification, in this order:

1. `POSSIBLE_ROLLBACK`: a rollback between two values of confidence Medium
   or High. It is never downgraded: a dashboard that went back while the
   engine ECU kept its value is the classic tampering pattern, so module
   replacement is listed as an explanation, not assumed.
2. `MODULE_REPLACEMENT_SUSPECTED`: an electronic reading carried the VIN of
   another vehicle.
3. `INCONSISTENT`: any other finding except duplicates.
4. `INSUFFICIENT_DATA`: fewer than two dated odometer values compared.
5. `CONSISTENT`.

## Report

The PDF keeps apart **electronic evidence** (with raw bytes), **declared
information** (people and documents, with origin and reference) and the
**system inference** (classification, findings, conclusion), and lists the
limitations. It always cites a stored analysis, so it can be traced later.

## Testing

All tests use fixtures and simulations (a scripted ELM327 in C++, the
ELM327-emulator for manual runs, in-memory and temporary SQLite files). None
of them is a validation on a real vehicle. Behaviour on real vehicles —
which modules answer 0xA6, how they format it — has not been verified yet.
