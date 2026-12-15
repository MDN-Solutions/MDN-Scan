#include "capo/elm327/elm327.hpp"
#include "capo/obd/obd.hpp"
#include "fake_transport.hpp"

#include <gtest/gtest.h>

#include <array>
#include <memory>

namespace {

using capo::ErrorCode;
using capo::elm327::Elm327;
using capo::elm327::Protocol;
using capo::test::FakeState;
using capo::test::FakeTransport;

std::shared_ptr<FakeState> can_car() {
    auto s = std::make_shared<FakeState>();
    s->echo = true;  // a freshly powered ELM327 echoes until ATE0
    s->script = {
        {"ATZ", "\rELM327 v1.5"},
        {"ATE0", "OK"},
        {"ATL0", "OK"},
        {"ATS1", "OK"},
        {"ATH1", "OK"},
        {"ATAT1", "OK"},
        {"ATSP0", "OK"},
        {"ATI", "ELM327 v1.5"},
        {"AT@1", "OBDII to RS232 Interpreter"},
        {"ATRV", "12.6V"},
        {"0100", "SEARCHING...\r7E8 06 41 00 BE 3F A8 13"},
        {"ATDPN", "A6"},
        {"0101", "7E8 06 41 01 82 07 65 04"},
        {"03", "7E8 06 43 02 01 33 04 20"},
        {"07", "NO DATA"},
        {"0A", "7E8 02 4A 00"},
        {"010C", "7E8 04 41 0C 1A F8"},
        {"0902",
         "7E8 10 14 49 02 01 39 42 57\r7E8 21 41 41 30 35 55 37 43\r7E8 22 50 31 32 33 34 35 36"},
    };
    return s;
}

std::unique_ptr<Elm327> make(const std::shared_ptr<FakeState>& s) {
    const capo::elm327::Options o;
    return std::make_unique<Elm327>(std::make_unique<FakeTransport>(s), o);
}

TEST(Elm327Driver, InitializeConfiguresAdapter) {
    auto s = can_car();
    auto elm = make(s);
    auto info = elm->initialize();
    ASSERT_TRUE(info.ok()) << info.error().detail;
    EXPECT_EQ(info.value().identity, "ELM327 v1.5");
    EXPECT_EQ(info.value().description, "OBDII to RS232 Interpreter");
    ASSERT_TRUE(info.value().battery_voltage.has_value());
    EXPECT_DOUBLE_EQ(*info.value().battery_voltage, 12.6);
    EXPECT_NE(std::ranges::find(s->sent, "ATH1"), s->sent.end());
}

TEST(Elm327Driver, NonElmDeviceIsRejected) {
    auto s = std::make_shared<FakeState>();
    s->script = {{"ATZ", "Hello from a GPS"}};
    auto elm = make(s);
    auto info = elm->initialize();
    ASSERT_FALSE(info.ok());
    EXPECT_EQ(info.error().code, ErrorCode::NotAnElm327);
}

TEST(Elm327Driver, FullReadOnlySession) {
    auto s = can_car();
    auto elm = make(s);
    ASSERT_TRUE(elm->initialize().ok());
    auto p = elm->connect_vehicle();
    ASSERT_TRUE(p.ok()) << p.error().detail;
    EXPECT_EQ(p.value(), Protocol::Can11Bit500k);

    auto status = capo::obd::read_monitor_status(*elm);
    ASSERT_TRUE(status.ok());
    EXPECT_TRUE(status.value()[0].mil_on);
    EXPECT_EQ(status.value()[0].dtc_count, 2);

    auto stored = capo::obd::read_dtcs(*elm, capo::obd::DtcKind::Stored);
    ASSERT_TRUE(stored.ok()) << stored.error().detail;
    ASSERT_EQ(stored.value().size(), 2U);
    EXPECT_EQ(stored.value()[0].code.to_string(), "P0133");
    EXPECT_EQ(stored.value()[1].code.to_string(), "P0420");

    auto pending = capo::obd::read_dtcs(*elm, capo::obd::DtcKind::Pending);
    ASSERT_TRUE(pending.ok());
    EXPECT_TRUE(pending.value().empty());

    auto permanent = capo::obd::read_dtcs(*elm, capo::obd::DtcKind::Permanent);
    ASSERT_TRUE(permanent.ok());
    EXPECT_TRUE(permanent.value().empty());

    auto rpm = capo::obd::read_pid(*elm, 0x0C);
    ASSERT_TRUE(rpm.ok());
    EXPECT_DOUBLE_EQ(*rpm.value()[0].value, 1726.0);

    auto info = capo::obd::read_vehicle_info(*elm);
    ASSERT_TRUE(info.ok());
    ASSERT_EQ(info.value().vin.size(), 1U);
    EXPECT_EQ(info.value().vin[0].text, "9BWAA05U7CP123456");
}

TEST(Elm327Driver, ReadsFreezeFrameWithServicePidAndFrame) {
    auto s = can_car();
    s->script["020C00"] = "7E8 05 42 0C 00 1A F8";
    auto elm = make(s);
    ASSERT_TRUE(elm->initialize().ok());
    ASSERT_TRUE(elm->connect_vehicle().ok());

    const auto readings = capo::obd::read_freeze_frame(*elm, 0x0C, 0x00);

    ASSERT_TRUE(readings.ok()) << readings.error().detail;
    ASSERT_EQ(readings.value().size(), 1U);
    EXPECT_EQ(readings.value()[0].ecu, 0x7E8U);
    EXPECT_DOUBLE_EQ(*readings.value()[0].value, 1726.0);
    EXPECT_NE(std::ranges::find(s->sent, "020C00"), s->sent.end());
}

TEST(Elm327Driver, FreezeFrameOtherThanZeroIsRequested) {
    auto s = can_car();
    s->script["020501"] = "7E8 04 42 05 01 7B";
    auto elm = make(s);
    ASSERT_TRUE(elm->initialize().ok());
    ASSERT_TRUE(elm->connect_vehicle().ok());

    const auto readings = capo::obd::read_freeze_frame(*elm, 0x05, 0x01);

    ASSERT_TRUE(readings.ok()) << readings.error().detail;
    ASSERT_EQ(readings.value().size(), 1U);
    EXPECT_EQ(readings.value()[0].frame_number, 0x01);
    EXPECT_DOUBLE_EQ(*readings.value()[0].value, 83.0);
}

TEST(Elm327Driver, FreezeFrameNegativeResponseIsReported) {
    auto s = can_car();
    s->script["020C00"] = "7E8 03 7F 02 12";
    auto elm = make(s);
    ASSERT_TRUE(elm->initialize().ok());
    ASSERT_TRUE(elm->connect_vehicle().ok());

    const auto readings = capo::obd::read_freeze_frame(*elm, 0x0C, 0x00);

    ASSERT_FALSE(readings.ok());
    EXPECT_EQ(readings.error().code, ErrorCode::NegativeResponse);
}

// A vehicle with no stored freeze frame answers without the data bytes.
TEST(Elm327Driver, FreezeFrameWithoutDataIsUnexpectedResponse) {
    auto s = can_car();
    s->script["020C00"] = "7E8 03 42 0C 00";
    auto elm = make(s);
    ASSERT_TRUE(elm->initialize().ok());
    ASSERT_TRUE(elm->connect_vehicle().ok());

    const auto readings = capo::obd::read_freeze_frame(*elm, 0x0C, 0x00);

    ASSERT_FALSE(readings.ok());
    EXPECT_EQ(readings.error().code, ErrorCode::UnexpectedResponse);
}

TEST(Elm327Driver, FreezeFrameNoDataIsAnError) {
    auto s = can_car();
    s->script["020C00"] = "NO DATA";
    auto elm = make(s);
    ASSERT_TRUE(elm->initialize().ok());
    ASSERT_TRUE(elm->connect_vehicle().ok());

    EXPECT_FALSE(capo::obd::read_freeze_frame(*elm, 0x0C, 0x00).ok());
}

TEST(Elm327Driver, IgnitionOffReportsUnableToConnect) {
    auto s = can_car();
    s->script["0100"] = "SEARCHING...\rUNABLE TO CONNECT";
    auto elm = make(s);
    ASSERT_TRUE(elm->initialize().ok());
    auto p = elm->connect_vehicle();
    ASSERT_FALSE(p.ok());
    EXPECT_EQ(p.error().code, ErrorCode::UnableToConnect);
    EXPECT_FALSE(elm->vehicle_connected());
}

TEST(Elm327Driver, WriteServicesAreRejectedBeforeReachingTheCar) {
    auto s = can_car();
    auto elm = make(s);
    ASSERT_TRUE(elm->initialize().ok());
    ASSERT_TRUE(elm->connect_vehicle().ok());
    const auto sent_before = s->sent.size();
    // 04 clear DTCs, 08 control, 10 session, 11 reset, 14 UDS clear, 27 security
    // access, 2E write data, 31 routine, 34 download, 3B KWP write.
    constexpr std::array<std::uint8_t, 11> kWrites{0x04, 0x08, 0x10, 0x11, 0x14, 0x27,
                                                   0x2E, 0x31, 0x34, 0x3B, 0x85};
    for (const std::uint8_t service : kWrites) {
        const std::array<std::uint8_t, 2> req{service, 0x00};
        auto r = elm->request(req);
        ASSERT_FALSE(r.ok());
        EXPECT_EQ(r.error().code, ErrorCode::Rejected) << int(service);
    }
    EXPECT_EQ(s->sent.size(), sent_before);  // nothing went to the adapter
}

TEST(Elm327Driver, TimeoutThenRecovers) {
    auto s = can_car();
    auto elm = make(s);
    ASSERT_TRUE(elm->initialize().ok());
    ASSERT_TRUE(elm->connect_vehicle().ok());
    const std::array<std::uint8_t, 2> unknown{0x01, 0x5C};  // not in the script: no answer
    auto r = elm->request(unknown);
    ASSERT_FALSE(r.ok());
    EXPECT_EQ(r.error().code, ErrorCode::Timeout);
    // The next request first interrupts the adapter, then works normally.
    auto rpm = capo::obd::read_pid(*elm, 0x0C);
    ASSERT_TRUE(rpm.ok()) << rpm.error().detail;
}

TEST(Elm327Driver, UnpluggedAdapterIsReportedAndClosed) {
    auto s = can_car();
    auto elm = make(s);
    ASSERT_TRUE(elm->initialize().ok());
    ASSERT_TRUE(elm->connect_vehicle().ok());
    s->disconnect_on_next_read = true;
    auto rpm = capo::obd::read_pid(*elm, 0x0C);
    ASSERT_FALSE(rpm.ok());
    EXPECT_EQ(rpm.error().code, ErrorCode::Disconnected);
    EXPECT_FALSE(elm->is_open());
    EXPECT_FALSE(elm->vehicle_connected());
    auto again = capo::obd::read_pid(*elm, 0x0C);
    EXPECT_FALSE(again.ok());
}

TEST(Elm327Driver, RunawayOutputIsBounded) {
    auto s = can_car();
    s->script["0101"] = std::string(100000, 'A');
    capo::elm327::Options o;
    o.max_response_bytes = 1024;
    Elm327 elm(std::make_unique<FakeTransport>(s), o);
    ASSERT_TRUE(elm.initialize().ok());
    ASSERT_TRUE(elm.connect_vehicle().ok());
    auto r = capo::obd::read_monitor_status(elm);
    ASSERT_FALSE(r.ok());
    EXPECT_EQ(r.error().code, ErrorCode::AdapterError);
}

}  // namespace
