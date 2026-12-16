# `ext-diag/` — diagnostic Godot bridge agent instructions

C++ GDExtension that exposes the read-only scan to Godot as the `MdnScanner`
node. `src/scan_job.*` has no Godot types and is always built and tested;
`src/mdn_scanner.*` is the binding, built with `MDN_SCAN_BUILD_GDEXTENSION=ON`
(off by default). CI builds it on Linux and Windows, but it has not been
exercised inside Godot yet: do not describe it as usable until it is.

When changing it:

- Keep it a thin adapter over `capo::diag`, `capo::elm327` and `capo::transport`.
  Do not duplicate ELM327, OBD-II, DTC or VIN parsing in the binding.
- Preserve the core's read-only policy. No DTC clearing, actuation, routine,
  programming or other write service may be exposed by default.
- Validate GDScript arguments and map `Result`/`ErrorCode` to an explicit,
  stable Godot result shape. Do not turn failures into success-shaped empty
  reports.
- Keep blocking adapter work off the Godot main thread. Define cancellation,
  progress and lifetime behavior before exposing asynchronous operations.
- Preserve ECU identity, DTC kind, warnings, raw evidence and null/missing
  semantics at the language boundary.
- Use the pinned `godot-cpp` configuration and call `mdn_scan_target_defaults`
  for the extension target. Keep the extension opt-in until complete.
- Test boundary conversions and errors without hardware, then exercise the
  actual extension with the supported Godot version before calling it done.
