#include "capo/obd/obd.hpp"

#include "capo/vehicle/vin.hpp"

#include <gtest/gtest.h>

#include <algorithm>
#include <cmath>
#include <string>
#include <string_view>
#include <vector>

namespace {

using capo::elm327::EcuMessage;
using capo::obd::DtcKind;
using Bytes = std::vector<std::uint8_t>;

TEST(ObdDtcs, LegacyThreeCodesPerMessageWithPadding) {
    const std::vector<EcuMessage> msgs{
        {.ecu = 0x10, .data = Bytes{0x43, 0x01, 0x33, 0x03, 0x00, 0x00, 0x00}},
        {.ecu = 0x10, .data = Bytes{0x43, 0x01, 0x71, 0x00, 0x00, 0x00, 0x00}}};
    const auto r = capo::obd::decode_dtcs(msgs, DtcKind::Stored, false);
    ASSERT_TRUE(r.ok());
    ASSERT_EQ(r.value().size(), 3U);
    EXPECT_EQ(r.value()[0].code.to_string(), "P0133");
    EXPECT_EQ(r.value()[1].code.to_string(), "P0300");
    EXPECT_EQ(r.value()[2].code.to_string(), "P0171");
}

TEST(ObdDtcs, CanCountIsHonoured) {
    const std::vector<EcuMessage> msgs{
        {.ecu = 0x7E8, .data = Bytes{0x47, 0x01, 0xC1, 0x00, 0x00, 0x00}}};  // 1 code + padding
    const auto r = capo::obd::decode_dtcs(msgs, DtcKind::Pending, true);
    ASSERT_TRUE(r.ok());
    ASSERT_EQ(r.value().size(), 1U);
    EXPECT_EQ(r.value()[0].code.to_string(), "U0100");
    EXPECT_EQ(r.value()[0].kind, DtcKind::Pending);
}

TEST(ObdDtcs, DuplicatesAreMerged) {
    const std::vector<EcuMessage> msgs{
        {.ecu = 0x10, .data = Bytes{0x43, 0x01, 0x33, 0x01, 0x33, 0x00, 0x00}}};
    const auto r = capo::obd::decode_dtcs(msgs, DtcKind::Stored, false);
    ASSERT_TRUE(r.ok());
    EXPECT_EQ(r.value().size(), 1U);
}

TEST(ObdDtcs, NegativeAndWrongAnswers) {
    const std::vector<EcuMessage> neg{{.ecu = 0x7E8, .data = Bytes{0x7F, 0x03, 0x11}}};
    EXPECT_EQ(capo::obd::decode_dtcs(neg, DtcKind::Stored, true).error().code,
              capo::ErrorCode::NegativeResponse);
    const std::vector<EcuMessage> other{{.ecu = 0x7E8, .data = Bytes{0x41, 0x00, 0x00}}};
    EXPECT_FALSE(capo::obd::decode_dtcs(other, DtcKind::Stored, true).ok());
    const std::vector<EcuMessage> odd{{.ecu = 0x10, .data = Bytes{0x43, 0x01, 0x33, 0x01}}};
    EXPECT_FALSE(capo::obd::decode_dtcs(odd, DtcKind::Stored, false).ok());
}

TEST(ObdPids, SupportedBitmap) {
    // BE 3F A8 13 -> 01 03 04 05 06 07 0B 0C 0D 0E 0F 10 11 13 15 1C 1F, and 20 (next range)
    const std::vector<EcuMessage> msgs{
        {.ecu = 0x7E8, .data = Bytes{0x41, 0x00, 0xBE, 0x3F, 0xA8, 0x13}}};
    std::vector<capo::obd::SupportedPids> out;
    std::vector<std::uint32_t> cont;
    capo::obd::decode_supported_pids(msgs, 0x00, out, cont);
    ASSERT_EQ(out.size(), 1U);
    EXPECT_EQ(out[0].pids, (Bytes{0x01, 0x03, 0x04, 0x05, 0x06, 0x07, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F,
                                  0x10, 0x11, 0x13, 0x15, 0x1C, 0x1F}));
    EXPECT_EQ(cont, (std::vector<std::uint32_t>{0x7E8}));
}

double value_of(std::uint8_t pid, Bytes data) {
    data.insert(data.begin(), {0x41, pid});
    const std::vector<EcuMessage> msgs{{.ecu = 0x7E8, .data = data}};
    const auto r = capo::obd::decode_pid(msgs, pid);
    return r.at(0).value.value();
}

TEST(ObdPids, J1979Scalings) {
    EXPECT_DOUBLE_EQ(value_of(0x0C, {0x1A, 0xF8}), 1726.0);               // rpm
    EXPECT_DOUBLE_EQ(value_of(0x05, {0x7B}), 83.0);                       // coolant °C
    EXPECT_DOUBLE_EQ(value_of(0x0D, {0x3C}), 60.0);                       // km/h
    EXPECT_DOUBLE_EQ(value_of(0x06, {0x80}), 0.0);                        // fuel trim %
    EXPECT_DOUBLE_EQ(value_of(0x0E, {0x80}), 0.0);                        // timing advance
    EXPECT_DOUBLE_EQ(value_of(0x14, {0x5A, 0xFF}), 0.45);                 // O2 volts
    EXPECT_DOUBLE_EQ(value_of(0x42, {0x31, 0x2A}), 12.586);               // module voltage
    EXPECT_DOUBLE_EQ(value_of(0xA6, {0x00, 0x01, 0xE2, 0x40}), 12345.6);  // odometer
    EXPECT_NEAR(value_of(0x11, {0xFF}), 100.0, 1e-9);
}

TEST(ObdPids, ShortAnswerHasNoValueButKeepsRawBytes) {
    const std::vector<EcuMessage> msgs{{.ecu = 0x7E8, .data = Bytes{0x41, 0x0C, 0x1A}}};
    const auto r = capo::obd::decode_pid(msgs, 0x0C);
    ASSERT_EQ(r.size(), 1U);
    EXPECT_FALSE(r[0].value.has_value());
    EXPECT_EQ(r[0].raw, (Bytes{0x1A}));
}

// SAE J1979 service 02 answer: 42 <PID> <frame> <data...>.
TEST(ObdFreezeFrame, DecodesRequestedFrameAndKeepsEcu) {
    const std::vector<EcuMessage> messages{
        {.ecu = 0x7E8, .data = Bytes{0x42, 0x0C, 0x00, 0x1A, 0xF8}},
        {.ecu = 0x7E9, .data = Bytes{0x42, 0x0C, 0x01, 0x00, 0x00}},  // other frame
        {.ecu = 0x7E9, .data = Bytes{0x42, 0x0D, 0x00, 0x3C}},        // other PID
        {.ecu = 0x7E9, .data = Bytes{0x41, 0x0C, 0x1A, 0xF8}}};       // service 01

    const auto readings = capo::obd::decode_freeze_frame(messages, 0x0C, 0x00);

    ASSERT_EQ(readings.size(), 1U);
    EXPECT_EQ(readings[0].ecu, 0x7E8U);
    EXPECT_EQ(readings[0].frame_number, 0x00);
    EXPECT_EQ(readings[0].pid, 0x0C);
    EXPECT_EQ(readings[0].raw, (Bytes{0x1A, 0xF8}));
    ASSERT_TRUE(readings[0].value.has_value());
    EXPECT_DOUBLE_EQ(*readings[0].value, 1726.0);
}

// With PID != frame the order matters: an answer laid out as
// "42 <frame> <PID>" must not be accepted.
TEST(ObdFreezeFrame, PidComesBeforeFrameNumber) {
    const std::vector<EcuMessage> swapped{{.ecu = 0x7E8, .data = Bytes{0x42, 0x01, 0x05, 0x7B}}};
    EXPECT_TRUE(capo::obd::decode_freeze_frame(swapped, 0x05, 0x01).empty());

    const std::vector<EcuMessage> right{{.ecu = 0x7E8, .data = Bytes{0x42, 0x05, 0x01, 0x7B}}};
    const auto readings = capo::obd::decode_freeze_frame(right, 0x05, 0x01);
    ASSERT_EQ(readings.size(), 1U);
    EXPECT_EQ(readings[0].frame_number, 0x01);
    ASSERT_TRUE(readings[0].value.has_value());
    EXPECT_DOUBLE_EQ(*readings[0].value, 83.0);  // coolant: A - 40
}

TEST(ObdFreezeFrame, EveryAnsweringEcuIsReported) {
    const std::vector<EcuMessage> messages{{.ecu = 0x7E8, .data = Bytes{0x42, 0x0D, 0x00, 0x3C}},
                                           {.ecu = 0x7E9, .data = Bytes{0x42, 0x0D, 0x00, 0x00}}};

    const auto readings = capo::obd::decode_freeze_frame(messages, 0x0D, 0x00);

    ASSERT_EQ(readings.size(), 2U);
    EXPECT_EQ(readings[0].ecu, 0x7E8U);
    EXPECT_DOUBLE_EQ(*readings[0].value, 60.0);
    EXPECT_EQ(readings[1].ecu, 0x7E9U);
    EXPECT_DOUBLE_EQ(*readings[1].value, 0.0);
}

TEST(ObdFreezeFrame, UnknownAndShortPidsKeepRawBytesWithoutDecodedValue) {
    const std::vector<EcuMessage> messages{
        {.ecu = 0x7E8, .data = Bytes{0x42, 0xF0, 0x02, 0xDE, 0xAD}},
        {.ecu = 0x7E9, .data = Bytes{0x42, 0x0C, 0x02, 0x1A}}};

    const auto unknown = capo::obd::decode_freeze_frame(messages, 0xF0, 0x02);
    ASSERT_EQ(unknown.size(), 1U);
    EXPECT_EQ(unknown[0].raw, (Bytes{0xDE, 0xAD}));
    EXPECT_FALSE(unknown[0].value.has_value());

    const auto short_reading = capo::obd::decode_freeze_frame(messages, 0x0C, 0x02);
    ASSERT_EQ(short_reading.size(), 1U);
    EXPECT_EQ(short_reading[0].raw, (Bytes{0x1A}));
    EXPECT_FALSE(short_reading[0].value.has_value());
}

TEST(ObdFreezeFrame, NoMatchingAnswerReturnsNoReadings) {
    const std::vector<EcuMessage> messages{
        {.ecu = 0x7E8, .data = Bytes{0x42, 0x0C, 0x00}},  // no data bytes
        {.ecu = 0x7E9, .data = Bytes{0x42, 0x0C, 0x01, 0x1A, 0xF8}},
        {.ecu = 0x7EA, .data = Bytes{0x7F, 0x02, 0x12}}};

    EXPECT_TRUE(capo::obd::decode_freeze_frame(messages, 0x0C, 0x00).empty());
    EXPECT_TRUE(capo::obd::decode_freeze_frame({}, 0x0C, 0x00).empty());
}

TEST(ObdVin, LegacyFiveMessages) {
    // ISO 9141: 5 messages with sequence numbers, first one padded with zeros.
    const std::vector<EcuMessage> msgs{
        {.ecu = 0x10, .data = Bytes{0x49, 0x02, 0x02, 0x41, 0x41, 0x30, 0x35}},
        {.ecu = 0x10, .data = Bytes{0x49, 0x02, 0x01, 0x00, 0x00, 0x00, 0x39}},
        {.ecu = 0x10, .data = Bytes{0x49, 0x02, 0x03, 0x55, 0x37, 0x43, 0x50}},
        {.ecu = 0x10, .data = Bytes{0x49, 0x02, 0x04, 0x31, 0x32, 0x33, 0x34}},
        {.ecu = 0x10, .data = Bytes{0x49, 0x02, 0x05, 0x35, 0x36, 0x00, 0x00}},
    };
    // 9 AA05 U7CP 1234 56 -> only 15 chars: not a valid VIN, must be rejected.
    EXPECT_TRUE(capo::obd::decode_vin(msgs, false).empty());
    const std::vector<EcuMessage> good{
        {.ecu = 0x10, .data = Bytes{0x49, 0x02, 0x01, 0x00, 0x00, 0x00, 0x39}},
        {.ecu = 0x10, .data = Bytes{0x49, 0x02, 0x02, 0x42, 0x57, 0x41, 0x41}},
        {.ecu = 0x10, .data = Bytes{0x49, 0x02, 0x03, 0x30, 0x35, 0x55, 0x37}},
        {.ecu = 0x10, .data = Bytes{0x49, 0x02, 0x04, 0x43, 0x50, 0x31, 0x32}},
        {.ecu = 0x10, .data = Bytes{0x49, 0x02, 0x05, 0x33, 0x34, 0x35, 0x36}},
    };
    const auto vin = capo::obd::decode_vin(good, false);
    ASSERT_EQ(vin.size(), 1U);
    EXPECT_EQ(vin[0].text, "9BWAA05U7CP123456");
}

TEST(ObdVin, CalibrationIds) {
    Bytes data{0x49, 0x04, 0x01};
    for (const char c : std::string("0261S12345\0\0\0\0\0\0", 16)) {
        data.push_back(static_cast<std::uint8_t>(c));
    }
    const std::vector<EcuMessage> msgs{{.ecu = 0x7E8, .data = data}};
    const auto ids = capo::obd::decode_text_items(msgs, 0x04, 16, true);
    ASSERT_EQ(ids.size(), 1U);
    EXPECT_EQ(ids[0].text, "0261S12345");
}

TEST(VinDecode, BrazilianVehicles) {
    const auto vw = capo::vehicle::decode_vin("9BWAA05U7CP123456", 2026);
    ASSERT_TRUE(vw.has_value());
    EXPECT_EQ(vw->manufacturer, "Volkswagen do Brasil");
    EXPECT_EQ(vw->country, "Brasil");
    EXPECT_EQ(vw->model_year, 2012);
    EXPECT_EQ(vw->model_year_alternative, 1982);
    const auto newer = capo::vehicle::decode_vin("9BGKS48U0TB123456", 2026);
    ASSERT_TRUE(newer.has_value());
    EXPECT_EQ(newer->model_year, 2026);  // T = 1996 or 2026
    const auto next = capo::vehicle::decode_vin("9BDXXXXXXVX123456", 2026);
    EXPECT_EQ(next->model_year, 2027);  // V = 1997 or 2027 (sold in 2026)
    const auto unknown = capo::vehicle::decode_vin("ZZZAA05U7CP123456", 2026);
    ASSERT_TRUE(unknown.has_value());
    EXPECT_TRUE(unknown->manufacturer.empty());
    EXPECT_FALSE(capo::vehicle::decode_vin("9BWAA05U7CP12345", 2026).has_value());
    EXPECT_FALSE(capo::vehicle::decode_vin("9BWAA05U7CP12345O", 2026).has_value());
}

// find_pid must not depend on how a standard library implements std::array
// iterators (pointers in libstdc++/libc++, classes in MSVC's STL).
TEST(ObdPids, FindPidReturnsTheTableEntry) {
    const auto defs = capo::obd::pid_definitions();
    ASSERT_FALSE(defs.empty());
    for (const auto& def : defs) {
        EXPECT_EQ(capo::obd::find_pid(def.pid), &def) << "PID " << int{def.pid};
    }
    for (int pid = 0; pid <= 0xFF; ++pid) {
        const auto p = static_cast<std::uint8_t>(pid);
        if (std::ranges::none_of(defs, [p](const auto& d) { return d.pid == p; })) {
            EXPECT_EQ(capo::obd::find_pid(p), nullptr) << "PID " << pid;
        }
    }
}

// Service 09 PID 02 over CAN: one ISO-TP message, "49 02 01" then the text.
std::vector<EcuMessage> can_vin(std::string_view text) {
    Bytes data{0x49, 0x02, 0x01};
    for (const char c : text) {
        data.push_back(static_cast<std::uint8_t>(c));
    }
    return {{.ecu = 0x7E8, .data = data}};
}

// ISO 3779: digits and capital letters except I, O and Q. Any other byte in a
// VIN position rejects the answer (decode_vin uses vehicle::is_valid_vin).
TEST(ObdVin, AcceptsOnlyVinCharacters) {
    const std::string valid = "9BWAA05U7CP123456";
    for (int b = 1; b <= 0xFF; ++b) {
        std::string vin = valid;
        vin[10] = static_cast<char>(b);
        const bool allowed =
            (b >= '0' && b <= '9') || (b >= 'A' && b <= 'Z' && b != 'I' && b != 'O' && b != 'Q');
        EXPECT_EQ(capo::obd::decode_vin(can_vin(vin), true).size(), allowed ? 1U : 0U)
            << "byte " << b;
    }
}

TEST(ObdVin, KeepsTheLast17CharactersAndRejectsShortAnswers) {
    const auto longer = capo::obd::decode_vin(can_vin("X9BWAA05U7CP123456"), true);
    ASSERT_EQ(longer.size(), 1U);
    EXPECT_EQ(longer[0].text, "9BWAA05U7CP123456");
    EXPECT_TRUE(capo::obd::decode_vin(can_vin("9BWAA05U7CP12345"), true).empty());
    EXPECT_TRUE(capo::obd::decode_vin(can_vin("9bwaa05u7cp123456"), true).empty());
}

}  // namespace
