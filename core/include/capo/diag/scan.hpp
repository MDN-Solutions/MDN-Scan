#pragma once

#include "capo/dtc/descriptions.hpp"
#include "capo/elm327/elm327.hpp"
#include "capo/obd/obd.hpp"
#include "capo/result.hpp"
#include "capo/vehicle/vin.hpp"

#include <functional>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace capo::diag {

struct DtcEntry {
    std::string ecu;   ///< "7E8", "10"...
    std::string code;  ///< "P0133"
    obd::DtcKind kind;
    dtc::CodeOrigin origin;
    std::optional<std::string> description;  ///< pt-BR, generic codes only
};

struct Reading {
    std::string ecu;
    std::uint8_t service = 0x01;
    std::uint8_t pid = 0;
    std::string name;
    std::string unit;
    std::optional<double> value;
    std::string raw_hex;  ///< Bytes as received, kept as technical evidence.
};

struct EcuInfoItem {
    std::string ecu;
    std::string key;  ///< "vin", "calibration_id", "ecu_name", "supported_pids"
    std::string value;
    std::string raw_hex;
};

/// Everything read in one diagnostic session. Only data the vehicle actually
/// returned is stored; what it did not answer is missing, never estimated.
struct ScanReport {
    std::string started_at;  ///< UTC, ISO 8601
    std::string finished_at;
    std::string transport;
    std::string adapter_identity;
    std::string adapter_description;
    std::optional<double> battery_voltage;
    std::string protocol;
    std::optional<std::string> vin;  ///< First valid VIN reported (see ecu_info for all)
    std::optional<vehicle::VinInfo> vin_info;
    std::optional<bool> mil_on;
    int dtc_count_reported = 0;  ///< Sum of the counts in 01 01, for cross-checking
    std::vector<DtcEntry> dtcs;
    std::vector<Reading> readings;
    std::vector<EcuInfoItem> ecu_info;
    std::vector<std::string> warnings;  ///< Steps that failed without ending the session
};

using Progress = std::function<void(std::string_view step)>;

/// Runs the read-only diagnostic sequence on a connected vehicle: vehicle
/// information, MIL status, stored/pending/permanent DTCs and a snapshot of
/// every supported PID this build knows how to decode.
/// Fails only when the adapter or the vehicle connection is lost.
[[nodiscard]] Result<ScanReport> run_scan(elm327::Elm327& elm, const elm327::AdapterInfo& adapter,
                                          const Progress& progress = {});

/// Converts readings of one PID into report rows.
[[nodiscard]] std::vector<Reading> to_readings(const std::vector<obd::PidReading>& readings,
                                               elm327::Protocol protocol);

[[nodiscard]] std::string to_hex(std::span<const std::uint8_t> bytes);
[[nodiscard]] std::string utc_now_iso8601();
[[nodiscard]] int current_year();

/// Whether a failure ends the session (adapter or link lost) rather than
/// just one step.
[[nodiscard]] bool is_fatal(const Error& e);

/// "step: code (detail)": text of a step that failed without ending the session.
[[nodiscard]] std::string step_warning(std::string_view step, const Error& e);

/// `s` as a JSON string literal (quoted, escaped, invalid UTF-8 replaced).
[[nodiscard]] std::string json_quote(std::string_view s);

/// JSON (UTF-8) for the UI and for the local database.
[[nodiscard]] std::string to_json(const ScanReport& report);
[[nodiscard]] std::string to_json(const std::vector<Reading>& readings);

}  // namespace capo::diag
