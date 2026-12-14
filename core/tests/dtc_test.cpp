#include "capo/dtc/dtc.hpp"

#include <gtest/gtest.h>

using capo::dtc::Dtc;
using capo::dtc::DtcSystem;
using namespace capo::dtc;

TEST(DtcTest, CreatesValidDtc) {
    const auto result = Dtc::create(DtcSystem::Powertrain, 0, 0x301);

    EXPECT_TRUE(result.has_value());
}

TEST(DtcTest, AcceptsMaximumValidValues) {
    const auto result = Dtc::create(DtcSystem::Chassis, 3, 0xFFF);

    EXPECT_TRUE(result.has_value());
}

TEST(DtcTest, RejectsInvalidSystem) {
<<<<<<< HEAD
=======
    // NOLINT(clang-analyzer-optin.core.EnumCastOutOfRange) // typos:ignore
>>>>>>> 3b3bc7f (fix(dtc): fixing clang tidy)
    const auto result = Dtc::create(static_cast<DtcSystem>(4), 0, 0x301);

    EXPECT_FALSE(result.has_value());
}

TEST(DtcTest, RejectsInvalidSecondCharacter) {
    const auto result = Dtc::create(DtcSystem::Powertrain, 4, 0x301);

    EXPECT_FALSE(result.has_value());
}

TEST(DtcTest, RejectsInvalidSuffix) {
    const auto result = Dtc::create(DtcSystem::Powertrain, 0, 0x1000);

    EXPECT_FALSE(result.has_value());
}

TEST(DtcTest, ConvertsPowertrainCode) {
    const auto dtc = Dtc::create(DtcSystem::Powertrain, 1, 0x02A);

    ASSERT_TRUE(dtc.has_value());
    EXPECT_EQ(dtc.value().to_string(), "P102A");
}

TEST(DtcTest, ConvertsChassisCode) {
    const auto dtc = Dtc::create(DtcSystem::Chassis, 1, 0x02A);

    ASSERT_TRUE(dtc.has_value());
    EXPECT_EQ(dtc.value().to_string(), "C102A");
}

TEST(DtcTest, DecodesObdBytes) {
    // Examples from SAE J2012: 0x0133 -> P0133, 0x4123 -> C0123, 0x9234 -> B1234, 0xC100 -> U0100.
    EXPECT_EQ(Dtc::from_bytes(0x01, 0x33)->to_string(), "P0133");
    EXPECT_EQ(Dtc::from_bytes(0x41, 0x23)->to_string(), "C0123");
    EXPECT_EQ(Dtc::from_bytes(0x92, 0x34)->to_string(), "B1234");
    EXPECT_EQ(Dtc::from_bytes(0xC1, 0x00)->to_string(), "U0100");
    EXPECT_EQ(Dtc::from_bytes(0x34, 0x20)->to_string(), "P3420");
    EXPECT_EQ(Dtc::from_bytes(0xFF, 0xFF)->to_string(), "U3FFF");
}

TEST(DtcTest, ZeroBytesAreNoCode) { EXPECT_FALSE(Dtc::from_bytes(0x00, 0x00).has_value()); }
