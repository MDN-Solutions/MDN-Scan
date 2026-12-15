# Vehicle integrity: ECU calibration files (remap)

The remap module keeps the calibration files of an ECU as the workshop
received or produced them, compares an original (ORI) with modified files
(MOD) byte by byte, and records who did what in a history that is never
edited. **It reads and analyses files only.** It does not read or write any
ECU, does not identify maps and does not check or correct ECU checksums.

## Scope

| Done | Not done, on purpose |
|---|---|
| Reading BIN, Intel HEX and Motorola S-record files, with every record checksum checked | Reading or writing the ECU (the files come from another tool) |
| SHA-256 and CRC-32 of each file as imported | Correcting ECU checksums |
| Two read-only copies of every file (main and backup), checked on every read | Identifying or interpreting maps: that needs trusted definitions (manufacturer, driver, metadata), which the project does not have; addresses, scales and meanings are never guessed |
| Projects with one ORI and any number of MODs; append-only history | Editing or deleting a project, a file or a comparison |
| Comparison by address: changed regions, bytes only in the ORI or only in the MOD | Judging whether a change is legal or safe |
| PDF report of the project | |

A vehicle registration is **not** required: a project can name the plate,
VIN and vehicle as free text, or point to a registered vehicle.

## Architecture

| Part | Where | Role |
|---|---|---|
| Readers | `ext-data/src/remap/image.rs` | `parse_firmware`: BIN (at a base address), Intel HEX (records 00–05), S-record (S0–S9) |
| Comparison | `ext-data/src/remap/diff.rs` | `compare`: union of the address ranges of both files, regions grouped by kind |
| File store | `ext-data/src/remap/store.rs` | Content-addressed copies `objects/ab/<sha256>` and `backup/ab/<sha256>` |
| Persistence | `ext-data/src/remap/db.rs`, migration 4 in `ext-data/src/db.rs` | Projects, files, comparisons and events, all append-only |
| PDF | `ext-data/src/report/remap.rs` | Same layout, fonts and footer as the other reports |
| CLI | `ext-data/src/bin/mdn-scan-remap.rs` | `inspect`, `diff`, `init`, `new`, `list`, `import`, `compare`, `history`, `note`, `verify`, `report` |

`mdn-scan remap <command>` runs `mdn-scan-remap`, installed next to
`mdn-scan`, as a separate process for the same reason as `mdn-scan km` (Intel
CET on `mdn-scan`; see `docs/VEHICLE-INTEGRITY.md`).

## Reading files

- **Intel HEX:** every record's checksum is checked; a record must not cross
  a 64 KiB boundary; the end record (01) is required and nothing may follow
  it; extended segment (02) and linear (04) addresses and the start address
  (03, 05) are supported.
- **S-record:** S0 (header, kept as text), S1/S2/S3 data, S5/S6 record count
  (checked), S7/S8/S9 end (required, nothing may follow). S4 is refused.
- **BIN:** placed at the base address given with `--base` (default 0).
- **All:** at most 64 MiB; data written twice at the same address is
  refused; adjacent records are merged; the line of an error is reported.
  Files are not repaired: an invalid file is refused and nothing is stored.

The format is detected from the content (whole valid records), or given with
`--format bin|hex|srec`.

## Storage and integrity

The database keeps the metadata, and the file store keeps the bytes. By default the
store is the folder `<database name>-arquivos-ecu` next to the database, e.g.
`/data/mdn-arquivos-ecu` for `/data/mdn.db` (`--store` or `MDN_SCAN_STORE`
choose another).

- Each file is written to a temporary file, fsynced, linked to its final name
  without replacing anything that is already there, made read-only, and the
  folder is fsynced. The same is done for the backup copy.
- A file with the same content is stored once, even if several projects use
  it.
- Every read recomputes the SHA-256. A copy that is missing or altered is
  reported (`verify`, the PDF) and comparisons with it are refused. **Nothing
  is repaired automatically**: the intact copy is left for a person to restore
  the other one.
- Rows of `remap_files` cannot be deleted (trigger), and no row of the five
  remap tables can be updated. Deleting a registered vehicle (LGPD erasure)
  removes its projects; the stored files stay, because other projects may use
  them.

## Commands

```bash
mdn-scan remap inspect leitura.bin --base 0x80000000       # no database
mdn-scan remap diff original.hex modificado.bin --base 0x08000000

mdn-scan remap init    --db mdn.db                          # database + file store
mdn-scan remap new     --db mdn.db --name "Amarok stage 1" --plate ABC1D23 \
    --ecu-manufacturer Bosch --ecu-model EDC17C64 --responsible "José"
mdn-scan remap import  --db mdn.db --project 1 --role ori --file original.hex
mdn-scan remap import  --db mdn.db --project 1 --role mod --file stage1.bin --base 0x08000000
mdn-scan remap compare --db mdn.db --project 1 --mod 2 --responsible "José"
mdn-scan remap note    --db mdn.db --project 1 --text "Cliente aprovou."
mdn-scan remap history --db mdn.db --project 1 [--json]
mdn-scan remap verify  --db mdn.db [--project 1]
mdn-scan remap report  --db mdn.db --project 1 --output projeto-1.pdf
```

Exit codes: 0 success, 1 data error (invalid file, refused operation,
integrity failure), 2 usage error. Only `init` creates the database, and only
`init` and `import` create the file store, so a mistyped path is an error
instead of a new, empty database.

## Report

The PDF contains:

- the project and the vehicle as informed;
- a summary;
- every file, with its format, size, memory ranges, SHA-256, CRC-32, and when and by whom it was added;
- the state of both stored copies, checked when the report is issued;
- every comparison, with its totals and regions;
- the history;
- the limitations: no map interpretation, no ECU checksum check, files from another tool, what hashes prove, and the effect on emissions, warranty and legal compliance (PROCONVE/CONTRAN).

A comparison lists at most 300 regions; the totals always count all of them,
and the report says how many were left out (`history --json` has the full list).

## Docker

The runtime image contains `mdn-scan`, `mdn-scan-km` and `mdn-scan-remap`,
and nothing of Godot. Projects, stored files and reports live in the folder
mounted at `/data` (see `docs/DOCKER.md`):

```bash
docker compose run --rm runtime remap init --db /data/mdn.db
docker compose run --rm runtime remap import --db /data/mdn.db --project 1 --role ori --file /data/original.hex
docker compose run --rm runtime remap report --db /data/mdn.db --project 1 --output /data/projeto-1.pdf
```

Files to import must be inside the mounted folder; the container sees nothing
else.

## Testing

| Suite | What it covers |
|---|---|
| `ext-data/tests/remap.rs` | Readers against vectors computed independently (Python), rejections with the line, BIN/HEX/S-record equivalence, comparison, store (copies, altered/missing, no overwrite, path validation), projects (one ORI, duplicates, invalid file stores nothing, immutability triggers, reopening), 20 000 mutated inputs, round trips of random images |
| `ext-data/tests/remap_cli.rs` | The program end to end: usage errors (exit 2), `inspect`/`diff` without a database, the whole project flow, rules kept by the CLI, `MDN_SCAN_DB`/`MDN_SCAN_STORE`, an altered copy, PDF structure (cross-reference table) and text, a large comparison over several pages |
| `app/CMakeLists.txt` | `mdn-scan remap` forwards help, version, arguments and exit codes |
| `scripts/test-docker-data.sh` | Inside the runtime image: the three programs, no Godot, a project with its copies and PDF in `/data`, owned by the host user, still intact in a new container |

The mutation test is not coverage-guided fuzzing: `cargo-fuzz` needs a
nightly Rust toolchain, which the project does not use.
