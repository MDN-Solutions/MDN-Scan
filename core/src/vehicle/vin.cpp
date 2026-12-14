#include "capo/vehicle/vin.hpp"

#include <algorithm>
#include <array>
#include <string>

namespace capo::vehicle {
namespace {

struct Wmi {
    std::string_view code;
    std::string_view name;
};

// Only manufacturer codes confirmed on vehicles sold in Brazil. Extend with
// evidence (a VIN photographed on the vehicle), never by guessing.
constexpr std::array<Wmi, 21> kWmis{{
    {.code = "9BW", .name = "Volkswagen do Brasil"},
    {.code = "9BG", .name = "General Motors do Brasil (Chevrolet)"},
    {.code = "9BD", .name = "Fiat (Brasil)"},
    {.code = "988", .name = "Stellantis Goiana-PE (Jeep/Fiat/Ram)"},
    {.code = "9BH", .name = "Hyundai Motor Brasil"},
    {.code = "9BF", .name = "Ford do Brasil"},
    {.code = "9BR", .name = "Toyota do Brasil"},
    {.code = "93H", .name = "Honda (Brasil)"},
    {.code = "93Y", .name = "Renault do Brasil"},
    {.code = "94D", .name = "Nissan do Brasil"},
    {.code = "935", .name = "Citroën (Brasil)"},
    {.code = "936", .name = "Peugeot (Brasil)"},
    {.code = "9BM", .name = "Mercedes-Benz do Brasil"},
    {.code = "8AW", .name = "Volkswagen Argentina"},
    {.code = "8AP", .name = "Fiat Argentina"},
    {.code = "8AG", .name = "General Motors Argentina (Chevrolet)"},
    {.code = "8AF", .name = "Ford Argentina"},
    {.code = "3VW", .name = "Volkswagen México"},
    {.code = "WVW", .name = "Volkswagen (Alemanha)"},
    {.code = "KMH", .name = "Hyundai (Coreia do Sul)"},
    {.code = "MAL", .name = "Hyundai (Índia)"},
}};

std::string_view country_of(std::string_view vin) {
    const char a = vin[0];
    const char b = vin[1];
    if (a == '9' && b >= 'A' && b <= 'E') {
        return "Brasil";
    }
    if (a == '9' && b >= '3' && b <= '9') {
        return "Brasil";
    }
    if (a == '8' && b >= 'A' && b <= 'E') {
        return "Argentina";
    }
    if (a == '3' && b >= 'A' && b <= 'W') {
        return "México";
    }
    if (a == 'W') {
        return "Alemanha";
    }
    if (a == 'K' && b >= 'L' && b <= 'R') {
        return "Coreia do Sul";
    }
    return {};
}

std::optional<int> year_cycle_offset(char c) {
    // ISO 3779 / 49 CFR 565: A=1980 ... Y=2000 (no I, O, Q, U, Z), 1=2001 ... 9=2009.
    constexpr std::string_view kLetters = "ABCDEFGHJKLMNPRSTVWXY";
    if (const auto pos = kLetters.find(c); pos != std::string_view::npos) {
        return static_cast<int>(pos);
    }
    if (c >= '1' && c <= '9') {
        return 21 + (c - '1');
    }
    return std::nullopt;
}

}  // namespace

bool is_valid_vin(std::string_view vin) noexcept {
    return vin.size() == 17 && std::ranges::all_of(vin, [](char c) {
               return (c >= '0' && c <= '9') ||
                      (c >= 'A' && c <= 'Z' && c != 'I' && c != 'O' && c != 'Q');
           });
}

std::optional<VinInfo> decode_vin(std::string_view vin, int current_year) {
    if (!is_valid_vin(vin)) {
        return std::nullopt;
    }
    VinInfo info;
    info.wmi = std::string(vin.substr(0, 3));
    for (const auto& w : kWmis) {
        if (w.code == info.wmi) {
            info.manufacturer = std::string(w.name);
            break;
        }
    }
    info.country = std::string(country_of(vin));
    if (const auto offset = year_cycle_offset(vin[9])) {
        int year = 1980 + *offset;
        while (year + 30 <= current_year + 1) {
            year += 30;
        }
        info.model_year = year;
        if (year - 30 >= 1980) {
            info.model_year_alternative = year - 30;
        }
    }
    return info;
}

}  // namespace capo::vehicle
