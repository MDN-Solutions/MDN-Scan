# `tools/dtc/` — DTC data and generator instructions

The TSV is the source of truth for offline pt-BR descriptions of generic SAE
J2012 / ISO 15031-6 DTCs. `gen_dtc_table.py` validates it and generates
`core/src/dtc/dtc_descriptions_table.inc`.

- Never edit `dtc_descriptions_table.inc` by hand. Update
  `generic_dtc_ptbr.tsv`, run `python3 tools/dtc/gen_dtc_table.py`, and verify
  with `python3 tools/dtc/gen_dtc_table.py --check`. Commit source and output
  together.
- Include only generic code ranges documented in `tools/dtc/README.md`.
  Manufacturer-specific codes are not eligible for generic text.
- Do not extrapolate meanings across numeric or hexadecimal series, or infer
  bank, sensor, cylinder or other qualifiers. Each code's meaning must be
  checked independently against its reference title.
- Cite only sources declared in `sources.toml`. Keep source revisions,
  licenses, hashes and discard reasons accurate. A description needs at least
  two independent sources to be marked validated/confirmed; otherwise retain
  the insufficient-reference status and confirmation flag.
- When correcting an existing description, preserve the old text and record
  the change in `audit/` as described in the DTC README.
- Add or update meaning assertions in `core/tests/dtc_meaning_test.cpp`.
  Format/ordering/generator checks alone do not prove that the translation is
  correct.
- Descriptions communicate generic standard meaning, not a definitive
  vehicle-specific diagnosis. Preserve this distinction in all user-facing
  consumers.
