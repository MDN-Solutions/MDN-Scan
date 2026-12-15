#pragma once

#include "capo/diag/scan.hpp"
#include "capo/elm327/elm327.hpp"
#include "capo/result.hpp"

#include <array>
#include <cstdint>
#include <optional>
#include <string>
#include <vector>

namespace capo::diag {

/// SAE J1979 service 01 PIDs read for the mileage history: 0xA6 odometer,
/// 0x31 distance since the codes were cleared, 0x21 distance with the MIL on.
/// Only 0xA6 is the total distance; the other two are partial counters.
inline constexpr std::array<std::uint8_t, 3> kMileagePids{0xA6, 0x31, 0x21};

/// One read-only mileage session. Only what the vehicle returned is kept: a
/// PID no module declares as supported is listed in `unsupported_pids` and
/// never requested; an answer too short to decode keeps its raw bytes with no
/// value, plus a warning.
struct MileageRead {
    std::string started_at;  ///< UTC, ISO 8601
    std::string finished_at;
    std::string transport;
    std::string adapter_identity;
    std::string protocol;
    std::optional<std::string> vin;  ///< First valid VIN reported (09 02)
    std::vector<Reading> readings;
    std::vector<std::uint8_t> unsupported_pids;
    std::vector<std::string> warnings;
};

/// Reads the VIN and the mileage PIDs the vehicle declares as supported.
/// Sends only service 01 and 09 requests (read-only). Fails only when the
/// adapter or the vehicle connection is lost.
[[nodiscard]] Result<MileageRead> read_mileage(elm327::Elm327& elm,
                                               const elm327::AdapterInfo& adapter,
                                               const Progress& progress = {});

/// Document `mdn-scan/mileage-read` version 1, imported by `mdn-scan km import --obd`.
[[nodiscard]] std::string to_json(const MileageRead& read);

}  // namespace capo::diag
