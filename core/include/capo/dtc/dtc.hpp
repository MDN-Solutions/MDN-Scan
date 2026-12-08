#pragma once
#include <string>
#include <cstdint>
#include <optional>

namespace capo::dtc {

enum class DtcSystem : std::uint8_t {
    Powertrain = 0b00, // motor e transmissao 00
    Chassis = 0b01, // suspensao e freios 01
    Body = 0b10, // carroceria e sistemas de iluminacao 02
    Network = 0b11 // comunicacao entre sistemas 03
};


class Dtc {
    // método publico que cria um DTC
public:
    static std::optional<Dtc> create(
        DtcSystem system,
        std::uint8_t second_character,
        std::uint16_t suffix
    );
    // getters
    DtcSystem system() const noexcept { return system_; }
    std::uint8_t second_character() const noexcept { return second_character_; }
    std::uint16_t suffix() const noexcept { return suffix_; }

    std::string to_string() const;

    // privatiza o construtor para forçar o uso do método create
private:
    DtcSystem system_;
    std::uint8_t second_character_;
    std::uint16_t suffix_;

    Dtc(
        DtcSystem system,
        std::uint8_t second_character,
        std::uint16_t suffix
        );
    };
}// namespace capo::dtc