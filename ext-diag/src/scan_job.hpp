#pragma once
// Read-only scan behind the Godot node, without any Godot type so it can be
// tested without the engine.

#include "capo/diag/scan.hpp"
#include "capo/elm327/elm327.hpp"
#include "capo/result.hpp"

#include <atomic>
#include <cstdint>
#include <optional>
#include <string>

namespace mdn_diag {

/// Where the adapter is: a serial port or a TCP endpoint, never both.
struct Connection {
    std::string port;                        ///< "/dev/ttyUSB0", "COM3"
    std::string tcp;                         ///< "192.168.0.10:35000"
    std::optional<std::uint32_t> baud_rate;  ///< Serial only; tried in turn when absent
};

/// Result shared with GDScript: either the scan JSON or an error.
struct Outcome {
    std::string json;     ///< capo::diag::to_json, as MdnDatabase.import_scan_json expects
    std::string error;    ///< Stable code ("cancelled" or capo::to_string); empty on success
    std::string message;  ///< pt-BR

    [[nodiscard]] bool ok() const noexcept { return error.empty(); }
};

/// Outcome of a failure reported by the core.
[[nodiscard]] Outcome failure(const capo::Error& e);

/// Checks the connection data before any thread or port is used.
[[nodiscard]] capo::Status validate(const Connection& connection);

/// Opens the adapter and runs the scan. Blocks: call it from a worker thread.
/// Once `cancel` is set the scan stops before its next step; the step in
/// progress is bounded by the timeouts of the core.
[[nodiscard]] Outcome run(const Connection& connection, const std::atomic<bool>& cancel,
                          const capo::diag::Progress& progress);

/// The same on an adapter already open.
[[nodiscard]] Outcome run(capo::elm327::Elm327& elm, const capo::elm327::AdapterInfo& info,
                          const std::atomic<bool>& cancel, const capo::diag::Progress& progress);

}  // namespace mdn_diag
