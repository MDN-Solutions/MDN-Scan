#include "capo/dtc/descriptions.hpp"
#include "capo/dtc/dtc.hpp"

#include <gtest/gtest.h>

#include <array>
#include <cstddef>
#include <cstdint>
#include <optional>
#include <string>
#include <string_view>

namespace {

using capo::dtc::CodeOrigin;
using capo::dtc::Dtc;
using capo::dtc::DtcSystem;

Dtc make(DtcSystem system, std::uint8_t second, std::uint16_t suffix) {
    const auto dtc = Dtc::create(system, second, suffix);
    EXPECT_TRUE(dtc.has_value());
    return dtc.value();
}

Dtc p(std::uint8_t second, std::uint16_t suffix) {
    return make(DtcSystem::Powertrain, second, suffix);
}

TEST(DtcDescriptionsTest, DescribesKnownGenericCodes) {
    const auto p0133 = capo::dtc::describe(p(0, 0x133));
    ASSERT_TRUE(p0133.has_value());
    EXPECT_EQ(*p0133, "Sonda lambda - resposta lenta (banco 1, sensor 1)");

    const auto p0300 = capo::dtc::describe(p(0, 0x300));
    ASSERT_TRUE(p0300.has_value());
    EXPECT_EQ(*p0300, "Falha de ignição aleatória/em múltiplos cilindros detectada");

    const auto p0420 = capo::dtc::describe(p(0, 0x420));
    ASSERT_TRUE(p0420.has_value());
    EXPECT_EQ(*p0420, "Eficiência do catalisador abaixo do limite (banco 1)");

    const auto p0171 = capo::dtc::describe(p(0, 0x171));
    ASSERT_TRUE(p0171.has_value());
    EXPECT_EQ(*p0171, "Sistema muito pobre (banco 1)");
}

TEST(DtcDescriptionsTest, DescribesFirstAndLastEntriesAndOtherSystems) {
    EXPECT_TRUE(capo::dtc::describe(make(DtcSystem::Chassis, 0, 0x035)).has_value());
    EXPECT_TRUE(capo::dtc::describe(make(DtcSystem::Network, 0, 0x100)).has_value());
    EXPECT_TRUE(capo::dtc::describe(make(DtcSystem::Network, 0, 0x164)).has_value());
    EXPECT_TRUE(capo::dtc::describe(p(2, 0xA00)).has_value());
}

TEST(DtcDescriptionsTest, UnknownGenericCodeReturnsNullopt) {
    // P0000 and P0FFF are generic codes that are not in the database.
    EXPECT_EQ(capo::dtc::origin(p(0, 0x000)), CodeOrigin::Generic);
    EXPECT_FALSE(capo::dtc::describe(p(0, 0x000)).has_value());
    EXPECT_FALSE(capo::dtc::describe(p(0, 0xFFF)).has_value());
    EXPECT_FALSE(capo::dtc::describe(make(DtcSystem::Body, 0, 0x000)).has_value());
}

TEST(DtcDescriptionsTest, ManufacturerCodesAreNeverDescribed) {
    // P1133 shares its suffix with P0133 but belongs to the manufacturer.
    EXPECT_FALSE(capo::dtc::describe(p(1, 0x133)).has_value());
    EXPECT_FALSE(capo::dtc::describe(make(DtcSystem::Network, 1, 0x100)).has_value());
}

TEST(DtcDescriptionsTest, ClassifiesPowertrainRanges) {
    EXPECT_EQ(capo::dtc::origin(p(0, 0x133)), CodeOrigin::Generic);
    EXPECT_EQ(capo::dtc::origin(p(1, 0x000)), CodeOrigin::ManufacturerSpecific);
    EXPECT_EQ(capo::dtc::origin(p(1, 0x234)), CodeOrigin::ManufacturerSpecific);
    EXPECT_EQ(capo::dtc::origin(p(1, 0xFFF)), CodeOrigin::ManufacturerSpecific);
    EXPECT_EQ(capo::dtc::origin(p(2, 0x100)), CodeOrigin::Generic);
    EXPECT_EQ(capo::dtc::origin(p(3, 0x000)), CodeOrigin::ManufacturerSpecific);
    EXPECT_EQ(capo::dtc::origin(p(3, 0x3FF)), CodeOrigin::ManufacturerSpecific);
    EXPECT_EQ(capo::dtc::origin(p(3, 0x400)), CodeOrigin::Generic);
    EXPECT_EQ(capo::dtc::origin(p(3, 0xFFF)), CodeOrigin::Generic);
}

TEST(DtcDescriptionsTest, ClassifiesChassisBodyNetworkRanges) {
    for (const DtcSystem system : {DtcSystem::Chassis, DtcSystem::Body, DtcSystem::Network}) {
        EXPECT_EQ(capo::dtc::origin(make(system, 0, 0x100)), CodeOrigin::Generic);
        EXPECT_EQ(capo::dtc::origin(make(system, 1, 0x100)), CodeOrigin::ManufacturerSpecific);
        EXPECT_EQ(capo::dtc::origin(make(system, 2, 0x100)), CodeOrigin::ManufacturerSpecific);
        EXPECT_EQ(capo::dtc::origin(make(system, 3, 0x100)), CodeOrigin::Generic);
    }
    EXPECT_EQ(capo::dtc::origin(make(DtcSystem::Network, 0, 0x100)), CodeOrigin::Generic);
    EXPECT_EQ(capo::dtc::origin(make(DtcSystem::Network, 1, 0x234)),
              CodeOrigin::ManufacturerSpecific);
    EXPECT_EQ(capo::dtc::origin(make(DtcSystem::Body, 1, 0x234)), CodeOrigin::ManufacturerSpecific);
    EXPECT_EQ(capo::dtc::origin(make(DtcSystem::Chassis, 2, 0x234)),
              CodeOrigin::ManufacturerSpecific);
}

// Walks every possible code. If the table were unsorted the binary search would
// miss entries, and duplicates would make the count differ, so finding exactly
// description_count() codes, in increasing order, proves the table is sorted
// and unique. It also checks that only generic codes are described.
TEST(DtcDescriptionsTest, TableIsSortedUniqueAndFullyReachable) {
    constexpr std::array kSystems = {
        DtcSystem::Body,
        DtcSystem::Chassis,
        DtcSystem::Powertrain,
        DtcSystem::Network,
    };  // ASCII order: B, C, P, U
    std::size_t found = 0;
    std::string previous;
    for (const DtcSystem system : kSystems) {
        for (std::uint8_t second = 0; second <= 3; ++second) {
            for (std::uint16_t suffix = 0; suffix <= 0xFFF; ++suffix) {
                const Dtc dtc = make(system, second, suffix);
                const auto description = capo::dtc::describe(dtc);
                if (!description.has_value()) {
                    continue;
                }
                ++found;
                EXPECT_FALSE(description->empty()) << dtc.to_string();
                EXPECT_EQ(capo::dtc::origin(dtc), CodeOrigin::Generic) << dtc.to_string();
                const std::string code = dtc.to_string();
                EXPECT_LT(previous, code);
                previous = code;
            }
        }
    }
    EXPECT_EQ(found, capo::dtc::description_count());
    EXPECT_GE(capo::dtc::description_count(), 300U);
}

}  // namespace
