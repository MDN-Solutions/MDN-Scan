#pragma once

#include "capo/result.hpp"

#include <string>

namespace capo::diag {

/// Message for the mechanic (pt-BR), with what to check, followed by the
/// technical detail in brackets.
[[nodiscard]] std::string explain_pt(const Error& e);

}  // namespace capo::diag
