#include <gtest/gtest.h>

#include "capo/dtc/dtc.hpp"

using capo::dtc::Dtc;
using capo::dtc::DtcSystem;
using namespace capo::dtc;

TEST(DtcTest, CreatesValidDtc) {
    const auto result = Dtc::create(
        DtcSystem::Powertrain,
        0,
        0x301
    );

    EXPECT_TRUE(result.has_value());
}

TEST(DtcTest, AcceptsMaximumValidValues) {
    const auto result = Dtc::create(
        DtcSystem::Chassis,
        3,
        0xFFF
    );

    EXPECT_TRUE(result.has_value());
}

TEST(DtcTest, RejectsInvalidSystem) {
    const auto result = Dtc::create(
        static_cast<DtcSystem>(4),
        0,
        0x301
    );

    EXPECT_FALSE(result.has_value());
}

TEST(DtcTest, RejectsInvalidSecondCharacter) {
    const auto result = Dtc::create(
        DtcSystem::Powertrain,
        4,
        0x301
    );

    EXPECT_FALSE(result.has_value());
}

TEST(DtcTest, RejectsInvalidSuffix) {
    const auto result = Dtc::create(
        DtcSystem::Powertrain,
        0,
        0x1000
    );

    EXPECT_FALSE(result.has_value());
}

TEST(DtcTest, ConvertsPowertrainCode) {
    const auto dtc = Dtc::create(
        DtcSystem::Powertrain,
        1,
        0x02A
    );

    ASSERT_TRUE(dtc.has_value());
    EXPECT_EQ(dtc->to_string(), "P102A");
}

TEST(DtcTest, ConvertsChassisCode) {
    const auto dtc = Dtc::create(
        DtcSystem::Chassis,
        1,
        0x02A
    );

    ASSERT_TRUE(dtc.has_value());
    EXPECT_EQ(dtc->to_string(), "C102A");
}

