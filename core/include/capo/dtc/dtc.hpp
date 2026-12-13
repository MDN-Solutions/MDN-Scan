#pragma once
#include <compare>
#include <cstdint>
#include <optional>
#include <string>

namespace capo::dtc {

enum class DtcSystem : std::uint8_t {
    Powertrain = 0b00,  // motor e transmission 00
    Chassis = 0b01,     // suspension and brakes 01
    Body = 0b10,        // body and lighting systems 02
    Network = 0b11      // communication between systems 03
};

class Dtc {
public:
    // public method that creates a DTC object
    static std::optional<Dtc> create(DtcSystem system, std::uint8_t second_character,
                                     std::uint16_t suffix);
    // Decodes the two bytes of an OBD-II DTC (SAE J2012 / ISO 15031-6), as returned
    // by services 03, 07 and 0A: A7-A6 = system, A5-A4 = second character,
    // A3-A0 + B = the three hexadecimal digits. 0x0000 means "no code" (padding).
    static std::optional<Dtc> from_bytes(std::uint8_t a, std::uint8_t b) noexcept;
    // getters
    DtcSystem system() const noexcept { return system_; }
    std::uint8_t second_character() const noexcept { return second_character_; }
    std::uint16_t suffix() const noexcept { return suffix_; }

    std::string to_string() const;

    friend bool operator==(const Dtc&, const Dtc&) = default;

    // private constructor to force the use of the create method
private:
    DtcSystem system_;
    std::uint8_t second_character_;
    std::uint16_t suffix_;

    Dtc(DtcSystem system, std::uint8_t second_character, std::uint16_t suffix);
};
}  // namespace capo::dtc
