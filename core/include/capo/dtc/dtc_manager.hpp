#pragma once

#include "capo/dtc/dtc.hpp"

#include <vector>

namespace capo::dtc {

class DtcManager {
public:
    void add_dtc(const Dtc& dtc);
    void remove_dtc(const Dtc& dtc);
    [[nodiscard]] bool has_dtc(const Dtc& dtc) const;
    void clear();

private:
    std::vector<Dtc> dtcs_;
};

}  // namespace capo::dtc
