#include "capo/dtc/dtc.hpp"
#include <iostream>
#include <iomanip>

namespace capo::dtc {
    Dtc::Dtc(
        DtcSystem system,
        std::uint8_t second_character,
        std::uint16_t suffix
    ) : system_(system), second_character_(second_character), suffix_(suffix) {}

    std::optional<Dtc> Dtc::create(
        DtcSystem system,
        std::uint8_t second_character,
        std::uint16_t suffix
    ) {
        if (system != DtcSystem::Powertrain && system != DtcSystem::Chassis && system != DtcSystem::Body && system != DtcSystem::Network) {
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

    std::string Dtc::to_string() const {
        std::string result;

        // Adiciona o primeiro caractere baseado no sistema que o DTC pertence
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
        
        default:
            return "";
        }
        // Adiciona o segundo caractere
        result += std::to_string(second_character_);

        // Adiciona o sufixo com 3 dígitos hexadecimais
        std::ostringstream oss; // cria um stream de saída para formatar o sufixo
        oss << std::uppercase
        << std::hex
        << std::setfill('0')
        << std::setw(3)
        << suffix_;

    result += oss.str();

        return result;

    }
}


    


