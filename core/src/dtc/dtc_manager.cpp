#include "capo/dtc/dtc_manager.hpp"

#include <algorithm>

namespace capo::dtc {

void DtcManager::add_dtc(const Dtc& dtc) {
    if (!has_dtc(dtc)) {
        dtcs_.push_back(dtc);
    }
}

void DtcManager::remove_dtc(const Dtc& dtc) {
    std::erase(dtcs_, dtc);
}

bool DtcManager::has_dtc(const Dtc& dtc) const {
    return std::ranges::find(dtcs_, dtc) != dtcs_.end();
}

void DtcManager::clear() { dtcs_.clear(); }

}  // namespace capo::dtc

