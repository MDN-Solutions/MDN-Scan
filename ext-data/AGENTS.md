# `ext-data/` — persistence and report agent instructions

This Rust 2024 crate is the local data layer and `mdn_data` Godot GDExtension.
It owns SQLite persistence for workshop settings, vehicles and inspection
history, import of core scan JSON, normalization/validation, and pt-BR PDF
reports. It does not communicate with the vehicle or decide whether a
diagnostic is correct.

## Data integrity and privacy

- Keep all data local and offline. Do not add telemetry, cloud sync, remote VIN
  lookup or third-party data transfer without an explicit product/privacy
  decision.
- Treat data from GDScript, scan JSON and SQLite files as untrusted. Validate
  before persistence; bind SQL values with `rusqlite::params!`; never construct
  SQL from user-provided values.
- Keep scan import atomic: validation or insert failure must not partially
  persist a scan. New write batches should use a transaction and roll back on
  error.
- Preserve raw ECU evidence (`raw_hex`), ECU identity, DTC kind, timestamps,
  warnings and distinctions between missing and zero/false. Do not infer
  vehicle identity, DTC meaning or mileage integrity.
- VIN mismatches are neutral “divergência — verificar”; they are not evidence
  of fraud or tampering. Retain the report disclaimer that readings describe
  data returned at scan time and do not replace qualified inspection.
- Deleting a vehicle removes its inspection history as currently designed.
  Preserve deletion semantics, backup behavior and the ability to honor data
  erasure requests.

## SQLite schema and API compatibility

- `MIGRATIONS` are forward-only. Never edit a migration already shipped;
  append a new migration and advance `SCHEMA_VERSION`.
- Keep migrations and `PRAGMA user_version` updates atomic. Continue rejecting
  databases created by a newer application version; do not silently downgrade
  or discard data.
- Preserve the stable text keys stored for enums and the public Rust/Godot
  result contract. Fallible Godot methods return
  `{"ok": true, "value": ...}` or
  `{"ok": false, "error": "<stable-code>", "message": "<pt-BR>"}`.
- Missing optional values remain `null`; timestamps crossing the Godot API are
  Unix milliseconds UTC, with formatted pt-BR companion fields where the API
  already provides them.
- Keep the data layer synchronous and document thread/connection ownership.
  Do not expose a `rusqlite::Connection` across threads or Godot APIs.
- Ignore unknown fields when forward-compatible scan JSON is intended, but
  reject malformed JSON, invalid types, invalid dates and invalid identifiers
  before writing anything.
- PDF output must handle long/untrusted text, preserve Portuguese glyphs, and
  include the fixed disclaimer. Keep the bundled font license with the asset.

## Tests and checks

- Add Rust tests for new validation, migrations, CRUD and import behavior,
  especially rollback/atomicity and compatibility with persisted data.
- Use in-memory or temporary databases; never use a real workshop database in
  tests.
- Run `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`
  and `cargo test --workspace --all-features` for crate changes.
- Keep `Cargo.lock` consistent and use `--locked` workflows. Do not upgrade or
  add dependencies without need and security/license review.
