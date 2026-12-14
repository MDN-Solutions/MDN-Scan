#include "capo/dtc/dtc.hpp"

#include <iomanip>
#include <sstream>

namespace capo::dtc {
Dtc::Dtc(DtcSystem system, std::uint8_t second_character, std::uint16_t suffix)
    : system_(system), second_character_(second_character), suffix_(suffix) {}

std::optional<Dtc> Dtc::create(DtcSystem system, std::uint8_t second_character,
                               std::uint16_t suffix) {
    if (system != DtcSystem::Powertrain && system != DtcSystem::Chassis &&
        system != DtcSystem::Body && system != DtcSystem::Network) {
        return std::nullopt;
    }

    if (second_character > 0x03) {
        return std::nullopt;
    }

    if (suffix > 0xFFF) {
        return std::nullopt;
    }

    return Dtc(system, second_character, suffix);
}

std::optional<Dtc> Dtc::from_bytes(std::uint8_t a, std::uint8_t b) noexcept {
    if (a == 0 && b == 0) {
        return std::nullopt;
    }
    const auto system = static_cast<DtcSystem>((a >> 6U) & 0x03U);
    const auto second = static_cast<std::uint8_t>((a >> 4U) & 0x03U);
    const auto suffix = static_cast<std::uint16_t>(((a & 0x0FU) << 8U) | b);
    return Dtc(system, second, suffix);
}

std::string Dtc::to_string() const {
    std::string result;

    // Adds the first character based on the DTC system
    switch (system_) {
        case DtcSystem::Powertrain:
            result += "P";
            break;
        case DtcSystem::Chassis:
            result += "C";
            break;
        case DtcSystem::Body:
            result += "B";
            break;
        case DtcSystem::Network:
            result += "U";
            break;

        default:
            return "";
    }
    // Adds the second character
    result += std::to_string(second_character_);

    // Adds the suffix with 3 hexadecimal digits
    std::ostringstream oss;  // creates an output stream to format the suffix
    oss << std::uppercase << std::hex << std::setfill('0') << std::setw(3) << suffix_;

    result += oss.str();

    return result;
}
}  // namespace capo::dtc
