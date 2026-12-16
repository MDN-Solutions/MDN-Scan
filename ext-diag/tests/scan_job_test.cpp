#include "scan_job.hpp"

#include "fake_transport.hpp"

#include <gtest/gtest.h>

#include <atomic>
#include <memory>
#include <string>
#include <string_view>
#include <vector>

namespace {

using capo::elm327::Elm327;
using capo::test::FakeState;
using capo::test::FakeTransport;
using mdn_diag::Connection;

std::shared_ptr<FakeState> can_car() {
    auto s = std::make_shared<FakeState>();
    s->script = {
        {"0100", "7E8 06 41 00 00 00 00 00"},
        {"ATDPN", "A6"},
        {"0101", "7E8 06 41 01 81 07 65 04"},
        {"03", "7E8 04 43 01 01 33"},
        {"07", "NO DATA"},
        {"0A", "NO DATA"},
    };
    return s;
}

TEST(ScanJob, RejectsBadConnectionsBeforeOpeningAnything) {
    const std::atomic<bool> cancel{false};
    const std::vector<Connection> bad = {
        {},
        {.port = "COM3", .tcp = "127.0.0.1:35000", .baud_rate = {}},
        {.port = {}, .tcp = "sem-porta", .baud_rate = {}},
        {.port = {}, .tcp = "127.0.0.1:35000", .baud_rate = 38400},
    };
    for (const auto& connection : bad) {
        int steps = 0;
        const auto out = mdn_diag::run(connection, cancel, [&](std::string_view) { ++steps; });
        EXPECT_EQ(out.error, "invalid_argument");
        EXPECT_FALSE(out.message.empty());
        EXPECT_TRUE(out.json.empty());
        EXPECT_EQ(steps, 0);
    }
}

TEST(ScanJob, MissingPortIsAnErrorNotAnEmptyReport) {
    const std::atomic<bool> cancel{false};
    const auto out = mdn_diag::run(
        Connection{.port = "mdn-scan-no-such-port", .tcp = {}, .baud_rate = 38400}, cancel, {});
    EXPECT_FALSE(out.ok());
    EXPECT_TRUE(out.json.empty());
    EXPECT_FALSE(out.message.empty());
}

TEST(ScanJob, ReturnsTheReportJsonAndProgress) {
    auto s = can_car();
    Elm327 elm(std::make_unique<FakeTransport>(s));
    const std::atomic<bool> cancel{false};
    std::vector<std::string> steps;
    const auto out =
        mdn_diag::run(elm, {}, cancel, [&](std::string_view step) { steps.emplace_back(step); });
    ASSERT_TRUE(out.ok()) << out.error << ": " << out.message;
    EXPECT_NE(out.json.find("P0133"), std::string::npos) << out.json;
    EXPECT_FALSE(steps.empty());
}

TEST(ScanJob, VehicleNotAnsweringIsAnError) {
    auto s = can_car();
    s->script["0100"] = "UNABLE TO CONNECT";
    Elm327 elm(std::make_unique<FakeTransport>(s));
    const std::atomic<bool> cancel{false};
    const auto out = mdn_diag::run(elm, {}, cancel, {});
    EXPECT_EQ(out.error, "unable_to_connect");
    EXPECT_TRUE(out.json.empty());
}

TEST(ScanJob, CancelStopsBeforeTheNextStep) {
    auto s = can_car();
    Elm327 elm(std::make_unique<FakeTransport>(s));
    std::atomic<bool> cancel{false};
    int steps = 0;
    const auto out = mdn_diag::run(elm, {}, cancel, [&](std::string_view) {
        ++steps;
        cancel.store(true);
    });
    EXPECT_EQ(out.error, "cancelled");
    EXPECT_TRUE(out.json.empty());
    EXPECT_EQ(steps, 1);

    const Connection unused{.port = "mdn-scan-no-such-port", .tcp = {}, .baud_rate = {}};
    EXPECT_EQ(mdn_diag::run(unused, cancel, {}).error, "cancelled");
}

}  // namespace
