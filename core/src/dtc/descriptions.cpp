#include "capo/dtc/descriptions.hpp"

#include <algorithm>
#include <array>
#include <functional>
#include <string_view>


namespace capo::dtc {
namespace {

struct DtcEntry {
    std::string_view code;
    std::string_view description;
    bool confirmed;
};

// Generated from tools/dtc/generic_dtc_ptbr.tsv by tools/dtc/gen_dtc_table.py.
constexpr auto kTable = std::to_array<DtcEntry>({
#include "dtc_descriptions_table.inc"
});

// The lookup is a binary search, so the table must be strictly increasing.
static_assert(std::ranges::adjacent_find(kTable, std::ranges::greater_equal{}, &DtcEntry::code) ==
                  kTable.end(),
              "dtc_descriptions_table.inc must be sorted by code without duplicates");
static_assert(std::ranges::all_of(kTable,
                                  [](const DtcEntry& e) {
                                      return e.code.size() == 5 && !e.description.empty();
                                  }),
              "every entry needs a 5-character code and a description");

constexpr std::size_t kCodeLength = 5;
using CodeBuffer = std::array<char, kCodeLength>;

constexpr char system_letter(DtcSystem system) noexcept {
    switch (system) {
        case DtcSystem::Powertrain:
            return 'P';
        case DtcSystem::Chassis:
            return 'C';
        case DtcSystem::Body:
            return 'B';
        case DtcSystem::Network:
            return 'U';
    }
    return '?';
}

constexpr char hex_digit(unsigned value) noexcept {
    const unsigned nibble = value & 0xFU;
    return static_cast<char>(nibble < 10U ? '0' + nibble : 'A' + (nibble - 10U));
}

// Builds the 5-character code ("P0133") without heap allocation.
CodeBuffer format_code(const Dtc& dtc) noexcept {
    const unsigned suffix = dtc.suffix();
    return CodeBuffer{
        system_letter(dtc.system()), hex_digit(dtc.second_character()),
        hex_digit(suffix >> 8U),     hex_digit(suffix >> 4U),
        hex_digit(suffix),
    };
}

}  // namespace

CodeOrigin origin(const Dtc& dtc) noexcept {
    const std::uint8_t second = dtc.second_character();
    switch (dtc.system()) {
        case DtcSystem::Powertrain:
            // P1xxx and P3000-P33FF are reserved for manufacturers; P0, P2 and
            // P3400-P3FFF are controlled by SAE.
            if (second == 1) {
                return CodeOrigin::ManufacturerSpecific;
            }
            if (second == 3 && dtc.suffix() < 0x400U) {
                return CodeOrigin::ManufacturerSpecific;
            }
            return CodeOrigin::Generic;
        case DtcSystem::Chassis:
        case DtcSystem::Body:
        case DtcSystem::Network:
            // C1/C2, B1/B2 and U1/U2 are manufacturer ranges; 0 and 3 are SAE.
            return (second == 1 || second == 2) ? CodeOrigin::ManufacturerSpecific
                                                : CodeOrigin::Generic;
    }
    return CodeOrigin::ManufacturerSpecific;
}

std::optional<Description> lookup(const Dtc& dtc) noexcept {
    if (origin(dtc) != CodeOrigin::Generic) {
        return std::nullopt;
    }
    const CodeBuffer buffer = format_code(dtc);
    const std::string_view code(buffer.data(), buffer.size());

    // Codes are unique, so the range holds at most one entry.
    const auto match = std::ranges::equal_range(kTable, code, {}, &DtcEntry::code);
    if (match.empty()) {
        return std::nullopt;
    }
    return Description{.text = match.front().description, .confirmed = match.front().confirmed};
}

std::optional<std::string_view> describe(const Dtc& dtc) noexcept {
    const auto found = lookup(dtc);
    if (!found) {
        return std::nullopt;
    }
    return found->text;
}

std::size_t description_count() noexcept { return kTable.size(); }

}  // namespace capo::dtc
