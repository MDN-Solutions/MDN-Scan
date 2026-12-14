# `app/` — CLI agent instructions

`mdn-scan` is a temporary command-line consumer of the diagnostic core, used
for bench/vehicle testing and integration tests until the Godot export is
packaged. It is not the owner of OBD/ELM327 protocol behavior.

- Use the public `capo` APIs for transports, adapter setup, OBD reads and scan
  reports. Do not parse ELM327 or ECU frames in the CLI.
- Keep current vehicle operations read-only. Do not add a CLI route that clears
  codes or writes to an ECU.
- Parse command-line values strictly, validate ranges and reject missing or
  unexpected arguments. Do not silently coerce invalid input.
- Keep human-facing output in pt-BR. `--json` output must remain valid JSON and
  match `diag::ScanReport`; send progress and diagnostics to stderr so stdout
  remains machine-readable.
- Preserve ECU, DTC kind, raw evidence, warnings and unknown/unavailable values
  as supplied by the core. Do not convert an absent value into a plausible
  default for display.
- File output errors must be reported and return a failing exit status.
- Add/update CLI tests for argument parsing and output behavior. Build the
  `mdn-scan` target and run its CTest cases after changes.
