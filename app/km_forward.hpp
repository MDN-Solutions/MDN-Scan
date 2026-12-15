#pragma once

#include <span>

namespace mdn_scan {

/// Runs `mdn-scan-km` (installed next to this executable) with the arguments
/// that follow `km` on the command line, waits for it and returns its exit
/// code. When the program is missing (build without Rust) prints why and
/// returns 1.
int forward_to_km(std::span<char*> args_after_km);

/// Same as forward_to_km for `remap`: runs `mdn-scan-remap` (ECU calibration
/// files) with the arguments that follow `remap`.
int forward_to_remap(std::span<char*> args_after_remap);

}  // namespace mdn_scan
