# `core/` — diagnostic core agent instructions

`capo_core` is a C++20 static library. It owns bounded, read-only communication
with ELM327-compatible adapters, OBD-II parsing/decoding, offline DTC meaning,
VIN decoding, scan orchestration and JSON serialization.

## Layer boundaries

- `transport/`: byte-stream I/O only (serial/TCP), platform-specific code stays
  in `serial_posix.cpp` and `serial_win32.cpp`. Honor deadlines, partial reads
  and writes, close/disconnect behavior and the `Result` error taxonomy. Do not
  add ELM327 or OBD semantics here.
- `elm327/`: adapter AT setup, connection state, timeouts/resynchronization,
  service allow-list and response parsing. Keep requests bounded and
  single-thread-owned. Write/control services remain rejected. Pure parsing
  belongs in `response.cpp`, not in transport I/O.
- `obd/`: service/PID decoding and SAE scaling. Keep per-ECU identity and
  protocol-specific response framing semantics. Preserve raw bytes when a
  value is unknown or incomplete; never infer a numeric value from a short
  response.
- `dtc/`: validated DTC value objects, SAE J2012 origin classification and
  offline descriptions. Generic descriptions must never be shown as
  manufacturer-specific meanings. Follow `tools/dtc/AGENTS.md` for table
  changes.
- `vehicle/`: VIN syntax and evidence-based offline decoding. The VIN year
  character repeats; retain ambiguity rather than presenting a guessed year as
  certain. Extend manufacturer mappings only with evidence.
- `diag/`: scan sequencing, neutral user-facing explanations, report model and
  JSON contract. Only connection loss/closed adapter should abort optional
  scan steps; other failed steps must be represented as warnings as currently
  specified. Reports contain only observed data and preserve raw evidence.
- `result.hpp` / `result.cpp`: shared error categories and explicit result
  propagation. Keep user-facing translation in `diag/messages`, not in low
  level parsers.
- `version/`: version values follow the release-please configuration; do not
  hard-code a second independent version source.

## Parser and safety requirements

- Treat all bytes and text from the adapter/vehicle as untrusted. Validate
  frame type, lengths, service/PID, checksums/sequence information where
  applicable, and numeric bounds before indexing or decoding.
- An incomplete multi-frame transfer or malformed response must not be returned
  as a complete VIN/DTC/reading. Return the established explicit error.
- Enforce maximum response sizes and finite I/O timeouts. Avoid unbounded
  retries, allocations driven by unchecked lengths, and blocking the UI thread.
- Do not equate `NO DATA`, a negative response, malformed data and a lost
  adapter; preserve their distinct error meaning.
- New or changed parsers should have malformed/truncated/oversized input tests.
  Add a `core/fuzz/` harness and corpus for externally supplied byte parsers.

## Contracts and testing

- `diag::ScanReport` JSON is consumed by `ext-data`. Preserve field names,
  `null` for unavailable optional values, UTC timestamps, UTF-8 validity,
  ECU addresses, DTC kinds and raw hex evidence. Update importer fixtures and
  tests if the contract intentionally changes.
- DTC table source, evidence, and generated-file rules are in
  `tools/dtc/AGENTS.md`; never hand-edit the generated `.inc`.
- Add C++ sources to `core/CMakeLists.txt`; unit tests go in `core/tests/` and
  must be registered in its CMake file. Hardware-independent tests should use
  `FakeTransport`. Emulator tests are separately labeled `integration` and
  skip when the endpoint is not configured.
- Keep strict compiler warnings, hardening, sanitizers, clang-tidy and fuzz
  compatibility. Do not add platform-specific assumptions to shared code.
- Prefer `Result<T>` / `Status` and `ErrorCode` to exceptions for expected I/O,
  validation and protocol failures.
