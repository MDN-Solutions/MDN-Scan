// Mileage reading (mdn-scan km read) against a scripted ELM327. These are
// simulations of adapter answers, not tests on a real vehicle.

#include "capo/diag/mileage.hpp"

#include "fake_transport.hpp"

#include <gtest/gtest.h>

#include <algorithm>
#include <memory>
#include <string>

namespace {

using capo::ErrorCode;
using capo::diag::MileageRead;
using capo::elm327::Elm327;
using capo::test::FakeState;
using capo::test::FakeTransport;

// CAN vehicle declaring 0x31 (range 0x21-0x40) and 0xA6 (range 0xA1-0xC0),
// but not 0x21.
std::shared_ptr<FakeState> car() {
    auto s = std::make_shared<FakeState>();
    s->script = {
        {"ATZ", "ELM327 v1.5"},
        {"ATE0", "OK"},
        {"ATL0", "OK"},
        {"ATS1", "OK"},
        {"ATH1", "OK"},
        {"ATAT1", "OK"},
        {"ATSP0", "OK"},
        {"ATI", "ELM327 v1.5"},
        {"AT@1", "OBDII to RS232 Interpreter"},
        {"ATRV", "12.6V"},
        {"0100", "7E8 06 41 00 BE 3F A8 13"},
        {"ATDPN", "A6"},
        {"0120", "7E8 06 41 20 00 00 80 01"},
        {"0140", "7E8 06 41 40 00 00 00 01"},
        {"0160", "7E8 06 41 60 00 00 00 01"},
        {"0180", "7E8 06 41 80 00 00 00 01"},
        {"01A0", "7E8 06 41 A0 04 00 00 00"},
        {"01A6", "7E8 06 41 A6 00 12 D6 87"},
        {"0131", "7E8 04 41 31 05 DC"},
        {"0902",
         "7E8 10 14 49 02 01 39 42 57\r7E8 21 41 41 30 35 55 37 43\r7E8 22 50 31 32 33 34 35 36"},
    };
    return s;
}

capo::Result<MileageRead> read(const std::shared_ptr<FakeState>& s) {
    Elm327 elm(std::make_unique<FakeTransport>(s), capo::elm327::Options{});
    auto info = elm.initialize();
    EXPECT_TRUE(info.ok());
    return capo::diag::read_mileage(elm, info.value());
}

bool was_sent(const FakeState& s, std::string_view cmd) {
    return std::ranges::find(s.sent, cmd) != s.sent.end();
}

TEST(Mileage, ReadsOnlyTheDeclaredPids) {
    auto s = car();
    auto r = read(s);
    ASSERT_TRUE(r.ok()) << r.error().detail;
    const auto& m = r.value();
    ASSERT_EQ(m.readings.size(), 2U);
    EXPECT_EQ(m.readings[0].pid, 0xA6);
    EXPECT_EQ(m.readings[0].ecu, "7E8");
    EXPECT_EQ(m.readings[0].raw_hex, "00 12 D6 87");
    ASSERT_TRUE(m.readings[0].value.has_value());
    EXPECT_DOUBLE_EQ(*m.readings[0].value, 123456.7);
    EXPECT_EQ(m.readings[1].pid, 0x31);
    EXPECT_DOUBLE_EQ(m.readings[1].value.value_or(0), 1500.0);
    EXPECT_EQ(m.unsupported_pids, std::vector<std::uint8_t>{0x21});
    EXPECT_FALSE(was_sent(*s, "0121")) << "an undeclared PID must not be requested";
    EXPECT_EQ(m.vin, "9BWAA05U7CP123456");
    EXPECT_TRUE(m.warnings.empty());
}

TEST(Mileage, SendsOnlyReadOnlyServices) {
    auto s = car();
    ASSERT_TRUE(read(s).ok());
    for (const auto& cmd : s->sent) {
        if (cmd.starts_with("AT")) {
            continue;
        }
        EXPECT_TRUE(cmd.starts_with("01") || cmd.starts_with("09")) << cmd;
    }
}

TEST(Mileage, ShortAnswerKeepsRawBytesWithoutValue) {
    auto s = car();
    s->script["01A6"] = "7E8 04 41 A6 00 12";
    auto r = read(s);
    ASSERT_TRUE(r.ok());
    const auto& m = r.value();
    ASSERT_FALSE(m.readings.empty());
    EXPECT_EQ(m.readings[0].pid, 0xA6);
    EXPECT_FALSE(m.readings[0].value.has_value());
    EXPECT_EQ(m.readings[0].raw_hex, "00 12");
    ASSERT_EQ(m.warnings.size(), 1U);
    EXPECT_NE(m.warnings[0].find("menos de 4 bytes"), std::string::npos) << m.warnings[0];
}

TEST(Mileage, NoAnswerIsAWarningNotAFailure) {
    auto s = car();
    s->script["0131"] = "NO DATA";
    s->script.erase("01A6");  // adapter silent: request times out
    auto r = read(s);
    ASSERT_TRUE(r.ok()) << r.error().detail;
    EXPECT_TRUE(r.value().readings.empty());
    EXPECT_EQ(r.value().warnings.size(), 2U);
}

TEST(Mileage, VehicleWithoutTheseRangesDeclaresNothing) {
    auto s = car();
    s->script["0100"] = "7E8 06 41 00 BE 3F A8 12";  // no 0x20 range
    auto r = read(s);
    ASSERT_TRUE(r.ok());
    EXPECT_TRUE(r.value().readings.empty());
    EXPECT_EQ(r.value().unsupported_pids.size(), 3U);
}

TEST(Mileage, LostAdapterEndsTheSession) {
    auto s = car();
    Elm327 elm(std::make_unique<FakeTransport>(s), capo::elm327::Options{});
    auto info = elm.initialize();
    ASSERT_TRUE(info.ok());
    s->disconnect_on_next_read = true;
    auto r = capo::diag::read_mileage(elm, info.value());
    ASSERT_FALSE(r.ok());
    EXPECT_EQ(r.error().code, ErrorCode::Disconnected);
}

TEST(Mileage, JsonIsTheDocumentTheDatabaseImports) {
    MileageRead m;
    m.started_at = "2026-12-13T17:00:00Z";
    m.finished_at = "2026-12-13T17:00:03Z";
    m.transport = "fake";
    m.adapter_identity = "ELM327 v1.5";
    m.protocol = "ISO 15765-4 CAN (11 bit, 500 kbaud)";
    m.vin = "9BWZZZ377VT004251";
    m.readings.push_back({.ecu = "7E8",
                          .service = 1,
                          .pid = 0xA6,
                          .name = "Odômetro",
                          .unit = "km",
                          .value = 123456.7,
                          .raw_hex = "00 12 D6 87"});
    m.unsupported_pids = {0x21};
    m.warnings = {"PID 31: \"NO DATA\""};
    // Same text as ext-data/tests/mileage.rs `parses_the_core_document`.
    EXPECT_EQ(capo::diag::to_json(m),
              R"j({"format":"mdn-scan/mileage-read","version":1,)j"
              R"j("started_at":"2026-12-13T17:00:00Z","finished_at":"2026-12-13T17:00:03Z",)j"
              R"j("transport":"fake","adapter_identity":"ELM327 v1.5",)j"
              R"j("protocol":"ISO 15765-4 CAN (11 bit, 500 kbaud)","vin":"9BWZZZ377VT004251",)j"
              R"j("readings":[{"ecu":"7E8","service":1,"pid":166,"name":"Odômetro","unit":"km",)j"
              R"j("value":123456.7,"raw_hex":"00 12 D6 87"}],"unsupported_pids":[33],)j"
              R"j("warnings":["PID 31: \"NO DATA\""]})j");
    m.vin.reset();
    EXPECT_NE(capo::diag::to_json(m).find(R"("vin":null)"), std::string::npos);
}

}  // namespace
