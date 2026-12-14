# `bridge-j2534/` — J2534 bridge agent instructions

This directory is a placeholder for a 32-bit Windows helper for J2534 vehicle
communication interfaces. It is not implemented or built by the current
repository except when a 32-bit Windows build finds a bridge `CMakeLists.txt`.

- Do not assume J2534 support exists in the current product.
- Keep the 32-bit driver/API boundary isolated from the main application
  architecture. If communication crosses a process boundary, define and
  validate a bounded, versioned IPC contract; do not pass raw pointers or
  handles across incompatible architectures.
- Treat driver responses as untrusted bytes. Validate lengths, status codes,
  timeouts and lifecycle; handle unplugging and driver errors explicitly.
- Preserve the read-only vehicle policy. Never expose a write/control service
  without an explicitly approved safety design.
- Keep platform-specific code isolated and ensure the bridge is built only for
  supported 32-bit Windows targets. Apply the repository's compiler defaults,
  hardening, tests and static analysis to every new target.
- Never bundle or redistribute vendor drivers/SDK material without verifying
  its license and packaging terms.
