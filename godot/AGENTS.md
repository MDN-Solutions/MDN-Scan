# `godot/` — user interface and 3D agent instructions

The intended Godot 4 client provides workshop workflows and a 3D vehicle view.
At present this directory contains placeholders and GDExtension descriptors;
do not assume scenes, scripts, assets or diagnostic bridge behavior exist.

- Keep workshop data, vehicles, inspection history and reports local/offline.
  Use the `ext-data` API for persistence; do not create a second database or
  duplicate validation rules in GDScript.
- Use `ext-diag` for vehicle diagnostics once implemented. Do not implement
  OBD/ELM327 parsing in GDScript and do not send write services.
- Clearly distinguish unavailable data, warnings, raw readings, generic DTC
  meanings and manufacturer-specific codes. Never show an uncertain value as a
  confirmed fact or label a generic DTC description as the vehicle-specific
  diagnosis.
- A 3D highlight must only identify a part/system supported by an explicit,
  reviewed code-to-component mapping. If there is no reliable mapping, show
  the DTC and uncertainty instead of highlighting a guessed part.
- Use pt-BR for mechanic-facing text. Preserve `ext-data` stable keys and
  result dictionaries; show its error message rather than hiding failures.
- Keep licensed vehicle models, textures and other large assets in their
  intended asset directories, retain license/attribution, and do not commit
  generated/imported Godot cache or exported binaries.
- Test scenes and GDScript with the repository's Godot tooling when available;
  do not claim UI or 3D behavior is verified when the relevant scene/extension
  is still a placeholder.
