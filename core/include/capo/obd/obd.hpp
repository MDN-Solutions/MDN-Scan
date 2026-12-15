#pragma once

#include "capo/dtc/dtc.hpp"
#include "capo/elm327/elm327.hpp"
#include "capo/elm327/response.hpp"
#include "capo/result.hpp"

#include <cstdint>
#include <optional>
#include <span>
#include <string>
#include <string_view>
#include <vector>

namespace capo::obd {

using elm327::EcuMessage;

// --- DTCs (services 03, 07, 0A) -------------------------------------------------

enum class DtcKind : std::uint8_t {
    Stored,     ///< Service 03: confirmed codes (the ones that light the MIL).
    Pending,    ///< Service 07: detected in the current/last drive cycle.
    Permanent,  ///< Service 0A: cannot be erased by a scan tool.
};

[[nodiscard]] std::uint8_t service_for(DtcKind kind) noexcept;
[[nodiscard]] const char* kind_name_pt(DtcKind kind) noexcept;

struct EcuDtc {
    std::uint32_t ecu;
    dtc::Dtc code;
    DtcKind kind;
};

/// Decodes DTC answers. CAN answers carry a count byte; K-line/J1850 answers
/// carry three codes per message, padded with 0000.
[[nodiscard]] Result<std::vector<EcuDtc>> decode_dtcs(std::span<const EcuMessage> messages,
                                                      DtcKind kind, bool can);

/// Reads one kind of DTC from every ECU. "NO DATA" means "no codes" here.
[[nodiscard]] Result<std::vector<EcuDtc>> read_dtcs(elm327::Elm327& elm, DtcKind kind);

// --- Monitor status (service 01, PID 01) -------------------------------------

struct MonitorStatus {
    std::uint32_t ecu;
    bool mil_on;             ///< Malfunction indicator lamp ("luz da injeção").
    std::uint8_t dtc_count;  ///< Number of confirmed emission-related DTCs.
};

[[nodiscard]] std::vector<MonitorStatus> decode_monitor_status(
    std::span<const EcuMessage> messages);
[[nodiscard]] Result<std::vector<MonitorStatus>> read_monitor_status(elm327::Elm327& elm);

// --- Supported PIDs (service 01, PIDs 00, 20, 40, ...) ---------------------------

struct SupportedPids {
    std::uint32_t ecu;
    std::vector<std::uint8_t> pids;  ///< Sorted, without the "supported" PIDs themselves.
};

/// Decodes one 01 00/20/40... bitmap answer into `out` (merged per ECU).
/// Returns true for every ECU that says the next range is supported.
void decode_supported_pids(std::span<const EcuMessage> messages, std::uint8_t base,
                           std::vector<SupportedPids>& out, std::vector<std::uint32_t>& continues);

[[nodiscard]] Result<std::vector<SupportedPids>> read_supported_pids(elm327::Elm327& elm);

// --- Live data (service 01) ----------------------------------------------------

/// One OBD-II PID with its SAE J1979 scaling.
struct PidDefinition {
    std::uint8_t pid;
    std::uint8_t length;  ///< Data bytes (A, B, C, D).
    std::string_view name_pt;
    std::string_view unit;
    double (*decode)(std::span<const std::uint8_t> data);
};

[[nodiscard]] std::span<const PidDefinition> pid_definitions() noexcept;
[[nodiscard]] const PidDefinition* find_pid(std::uint8_t pid) noexcept;

struct PidReading {
    std::uint32_t ecu;
    std::uint8_t pid;
    std::vector<std::uint8_t> raw;  ///< Data bytes after "41 <pid>", kept as evidence.
    std::optional<double> value;    ///< Decoded value, when the PID is known.
};

[[nodiscard]] std::vector<PidReading> decode_pid(std::span<const EcuMessage> messages,
                                                 std::uint8_t pid);
[[nodiscard]] Result<std::vector<PidReading>> read_pid(elm327::Elm327& elm, std::uint8_t pid);

// --- Freeze-frame data (service 02) -----------------------------------------

struct FreezeFrameReading {
    std::uint32_t ecu;
    std::uint8_t frame_number;
    std::uint8_t pid;
    std::vector<std::uint8_t> raw;  ///< Data bytes after "42 <pid> <frame>".
    std::optional<double> value;    ///< Decoded value, when the PID is known.
};

/// Decodes the requested service-02 PID/frame from every ECU that answered.
/// Short or unknown PIDs retain their raw bytes and have no decoded value.
[[nodiscard]] std::vector<FreezeFrameReading> decode_freeze_frame(
    std::span<const EcuMessage> messages, std::uint8_t pid, std::uint8_t frame_number);

/// Reads one PID from the requested freeze-frame record on every answering ECU.
[[nodiscard]] Result<std::vector<FreezeFrameReading>> read_freeze_frame(elm327::Elm327& elm,
                                                                        std::uint8_t pid,
                                                                        std::uint8_t frame_number);

// --- Vehicle information (service 09) ------------------------------------------

struct EcuText {
    std::uint32_t ecu;
    std::string text;
    std::vector<std::uint8_t> raw;
};

/// Decodes 09 02 (VIN). Returns only well-formed 17-character VINs.
[[nodiscard]] std::vector<EcuText> decode_vin(std::span<const EcuMessage> messages, bool can);

/// Decodes 09 04 (calibration IDs) and 09 0A (ECU name): fixed-size text fields.
[[nodiscard]] std::vector<EcuText> decode_text_items(std::span<const EcuMessage> messages,
                                                     std::uint8_t pid, std::size_t item_size,
                                                     bool can);

struct VehicleInfo {
    std::vector<EcuText> vin;  ///< One per ECU that reports it.
    std::vector<EcuText> calibration_ids;
    std::vector<EcuText> ecu_names;
};

/// Best effort: items the vehicle does not support are simply left empty.
[[nodiscard]] Result<VehicleInfo> read_vehicle_info(elm327::Elm327& elm);

}  // namespace capo::obd
