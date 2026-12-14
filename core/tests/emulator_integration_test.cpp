// Integration test against the ELM327-emulator (Python, "car" scenario) over
// TCP. Skipped unless MDN_SCAN_OBD_ENDPOINT is set, e.g.:
//   elm -n 35000 -s car -b elm.out &
//   MDN_SCAN_OBD_ENDPOINT=127.0.0.1:35000 ctest --preset dev -L integration

#include "capo/diag/scan.hpp"
#include "capo/elm327/elm327.hpp"
#include "capo/obd/obd.hpp"

#include <gtest/gtest.h>

#include <array>
#include <cstddef>
#include <cstdlib>
#include <memory>
#include <string>

namespace {

std::string endpoint() {
    constexpr const char* kName = "MDN_SCAN_OBD_ENDPOINT";
#ifdef _WIN32
    // MSVC deprecates getenv (C4996, an error under /sdl /WX): the pointer it
    // returns can be invalidated by another thread. _dupenv_s returns a copy.
    char* raw = nullptr;
    std::size_t size = 0;
    if (_dupenv_s(&raw, &size, kName) != 0 || raw == nullptr) {
        return {};
    }
    const std::unique_ptr<char, decltype(&std::free)> copy(raw, &std::free);
    return std::string(copy.get());
#else
    const char* e = std::getenv(kName);  // NOLINT(concurrency-mt-unsafe)
    return e == nullptr ? std::string{} : std::string(e);
#endif
}

TEST(EmulatorIntegration, FullScan) {
    const auto ep = endpoint();
    if (ep.empty()) {
        GTEST_SKIP() << "MDN_SCAN_OBD_ENDPOINT not set";
    }
    auto adapter = capo::elm327::open_tcp_adapter(ep);
    ASSERT_TRUE(adapter.ok()) << adapter.error().detail;
    EXPECT_NE(adapter.value().info.identity.find("ELM327"), std::string::npos);

    auto report = capo::diag::run_scan(*adapter.value().elm, adapter.value().info);
    ASSERT_TRUE(report.ok()) << report.error().detail;
    const auto& r = report.value();
    EXPECT_TRUE(capo::elm327::is_can(adapter.value().elm->protocol()));
    ASSERT_TRUE(r.vin.has_value());
    EXPECT_EQ(r.vin->size(), 17U);
    ASSERT_TRUE(r.mil_on.has_value());
    EXPECT_FALSE(r.readings.empty());
    for (const auto& reading : r.readings) {
        EXPECT_FALSE(reading.raw_hex.empty());
    }
    const auto json = capo::diag::to_json(r);
    EXPECT_EQ(json.front(), '{');
    EXPECT_EQ(json.back(), '}');
}

TEST(EmulatorIntegration, WriteServiceNeverReachesTheCar) {
    const auto ep = endpoint();
    if (ep.empty()) {
        GTEST_SKIP() << "MDN_SCAN_OBD_ENDPOINT not set";
    }
    auto adapter = capo::elm327::open_tcp_adapter(ep);
    ASSERT_TRUE(adapter.ok());
    auto& elm = *adapter.value().elm;
    ASSERT_TRUE(elm.connect_vehicle().ok());
    constexpr std::array<std::uint8_t, 1> kClear{0x04};
    auto r = elm.request(kClear);
    ASSERT_FALSE(r.ok());
    EXPECT_EQ(r.error().code, capo::ErrorCode::Rejected);
    // The session is still usable afterwards.
    EXPECT_TRUE(capo::obd::read_pid(elm, 0x0C).ok());
}

}  // namespace
