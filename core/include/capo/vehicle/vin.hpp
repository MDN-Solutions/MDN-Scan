#pragma once

#include <optional>
#include <string>
#include <string_view>

namespace capo::vehicle {

/// True for 17 characters from [A-HJ-NPR-Z0-9] (ISO 3779: no I, O or Q).
[[nodiscard]] bool is_valid_vin(std::string_view vin) noexcept;

struct VinInfo {
    std::string wmi;           ///< World manufacturer identifier (first 3 characters).
    std::string manufacturer;  ///< Empty when the WMI is not in the offline table.
    std::string country;       ///< From the first two characters, when known.
    std::optional<int> model_year;
    /// Same model-year code 30 years earlier, when that is also a plausible
    /// year (>= 1980). The VIN alone cannot tell them apart: show both, or
    /// let the mechanic confirm against the vehicle documents.
    std::optional<int> model_year_alternative;
};

/// Decodes what can be decoded offline and without guessing: the WMI from a
/// table of known codes and the model year from position 10. The model year
/// code repeats every 30 years; the most recent year not after
/// `current_year + 1` is chosen.
[[nodiscard]] std::optional<VinInfo> decode_vin(std::string_view vin, int current_year);

}  // namespace capo::vehicle
