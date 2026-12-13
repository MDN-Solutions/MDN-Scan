#pragma once

#include "capo/dtc/dtc.hpp"

#include <cstddef>
#include <cstdint>
#include <optional>
#include <string_view>

namespace capo::dtc {

// Who defines the meaning of a DTC, according to SAE J2012 / ISO 15031-6.
enum class CodeOrigin : std::uint8_t {
    Generic,               // defined by the standard: same meaning on every vehicle
    ManufacturerSpecific,  // defined by the vehicle manufacturer
};

// SAE J2012 classification of the code range:
//   P0xxx          generic
//   P1xxx          manufacturer
//   P2xxx          generic
//   P3000-P33FF    manufacturer
//   P3400-P3FFF    generic
//   C0xxx, C3xxx   generic (C3 reserved by SAE)
//   C1xxx, C2xxx   manufacturer
//   B0xxx, B3xxx   generic (B3 reserved by SAE)
//   B1xxx, B2xxx   manufacturer
//   U0xxx, U3xxx   generic (U3 reserved by SAE)
//   U1xxx, U2xxx   manufacturer
[[nodiscard]] CodeOrigin origin(const Dtc& dtc) noexcept;

// Offline description of a generic code.
//
// The text is the GENERIC SAE J2012 meaning. A manufacturer can still document
// the same code differently for a given vehicle, so callers must present it as
// "significado genérico" and never as the definitive diagnosis.
struct Description {
    std::string_view text;  // pt-BR; static storage, valid for the whole program
    // true when at least two independent reference sources back the text
    // (tools/dtc/sources.toml); false when only one source was available.
    bool confirmed = false;
};

// Description of a generic code, or std::nullopt if it is not in the offline
// database (manufacturer-specific codes are never in it).
[[nodiscard]] std::optional<Description> lookup(const Dtc& dtc) noexcept;

// Shorthand for lookup(dtc)->text.
[[nodiscard]] std::optional<std::string_view> describe(const Dtc& dtc) noexcept;

// Number of entries in the database (for diagnostics/tests).
[[nodiscard]] std::size_t description_count() noexcept;

}  // namespace capo::dtc
