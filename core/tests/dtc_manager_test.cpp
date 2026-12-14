#include "capo/dtc/dtc_manager.hpp"

#include <gtest/gtest.h>

#include <cstdint>

namespace {

using capo::dtc::Dtc;
using capo::dtc::DtcManager;
using capo::dtc::DtcSystem;

Dtc make_dtc(std::uint8_t second_character, std::uint16_t suffix) {
    return *Dtc::create(DtcSystem::Powertrain, second_character, suffix);
}

TEST(DtcManagerTest, AddsAndFindsDtc) {
    DtcManager manager;
    const Dtc code = make_dtc(0, 0x133);

    EXPECT_FALSE(manager.has_dtc(code));
    manager.add_dtc(code);
    EXPECT_TRUE(manager.has_dtc(code));
}

TEST(DtcManagerTest, AddingSameDtcTwiceKeepsItPresent) {
    DtcManager manager;
    const Dtc code = make_dtc(0, 0x133);

    manager.add_dtc(code);
    manager.add_dtc(code);
    EXPECT_TRUE(manager.has_dtc(code));
    manager.remove_dtc(code);
    EXPECT_FALSE(manager.has_dtc(code));
}

TEST(DtcManagerTest, RemovesOnlyMatchingDtc) {
    DtcManager manager;
    const Dtc first = make_dtc(0, 0x133);
    const Dtc second = make_dtc(0, 0x171);
    manager.add_dtc(first);
    manager.add_dtc(second);

    manager.remove_dtc(first);

    EXPECT_FALSE(manager.has_dtc(first));
    EXPECT_TRUE(manager.has_dtc(second));
}

TEST(DtcManagerTest, ClearRemovesAllDtcsAndCanBeRepeated) {
    DtcManager manager;
    const Dtc first = make_dtc(0, 0x133);
    const Dtc second = make_dtc(0, 0x171);
    manager.add_dtc(first);
    manager.add_dtc(second);

    manager.clear();
    manager.clear();

    EXPECT_FALSE(manager.has_dtc(first));
    EXPECT_FALSE(manager.has_dtc(second));
}

}  // namespace
