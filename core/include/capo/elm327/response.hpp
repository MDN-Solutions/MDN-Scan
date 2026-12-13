#pragma once

#include "capo/result.hpp"

#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace capo::elm327 {

/// Vehicle protocols, numbered as the ELM327 reports them (AT DPN).
enum class Protocol : std::uint8_t {
    Unknown = 0,
    J1850Pwm = 1,
    J1850Vpw = 2,
    Iso9141 = 3,
    Kwp5Baud = 4,
    KwpFast = 5,
    Can11Bit500k = 6,
    Can29Bit500k = 7,
    Can11Bit250k = 8,
    Can29Bit250k = 9,
    J1939 = 10,
    UserCan1 = 11,
    UserCan2 = 12,
};

[[nodiscard]] const char* protocol_name(Protocol protocol) noexcept;
[[nodiscard]] bool is_can(Protocol protocol) noexcept;

/// Parses the answer to "AT DPN": "6", "A6" (automatic, found 6), "A0"...
[[nodiscard]] std::optional<Protocol> parse_protocol_number(std::string_view text) noexcept;

/// One complete message from one ECU (CAN messages are already reassembled
/// from their ISO-TP frames). `data` starts at the service byte (e.g. 0x41).
struct EcuMessage {
    std::uint32_t ecu;  ///< CAN identifier (0x7E8, 0x18DAF110) or K-line/J1850 source address.
    std::vector<std::uint8_t> data;

    friend bool operator==(const EcuMessage&, const EcuMessage&) = default;
};

/// Formats an ECU address the way mechanics see it in other tools ("7E8", "18DAF110", "10").
[[nodiscard]] std::string format_ecu(std::uint32_t ecu, Protocol protocol);

/// If `line` is an ELM327 status/error line, returns the matching error.
[[nodiscard]] std::optional<Error> classify_status_line(std::string_view line);

/// Parses what the ELM327 printed for one OBD request, with headers on (AT H1)
/// and spaces on (AT S1), without the final '>' prompt. Pure function: no I/O.
///
/// Corrupted lines (marked by the adapter with "<DATA ERROR", "<RX ERROR") are
/// dropped; if nothing valid remains the error is returned. Incomplete ISO-TP
/// transfers are an error: a partial VIN or DTC list must never be shown as
/// if it were complete.
[[nodiscard]] Result<std::vector<EcuMessage>> parse_response(std::string_view text,
                                                             Protocol protocol);

}  // namespace capo::elm327
