# `tools/` — development tools agent instructions

Tools support development-time data generation, asset preparation and
simulation. They are not a substitute for runtime validation in the product.
Currently `tools/dtc/` is implemented; Blender, FIPE and simulator directories
are placeholders.

- Keep tools deterministic, bounded and explicit about their input/output.
  Do not introduce network access into runtime features in the name of a
  development tool.
- Treat downloaded or user-provided files as untrusted. Pin and verify any
  external source used by automation; document its provenance and license.
- Keep generated files derived from a checked-in source of truth. Update the
  source and regenerate outputs; do not hand-edit generated files.
- Do not treat a placeholder directory or README roadmap as proof that a tool
  currently runs. Add a tool-specific `AGENTS.md` when introducing a real
  submodule with distinct data or safety rules.
- Use the DTC-specific rules in `tools/dtc/AGENTS.md` for code descriptions and
  their generated C++ table.
