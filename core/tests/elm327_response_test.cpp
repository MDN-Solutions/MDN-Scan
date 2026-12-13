#include "capo/elm327/response.hpp"

#include <gtest/gtest.h>

#include <vector>

namespace {

using capo::ErrorCode;
using capo::elm327::EcuMessage;
using capo::elm327::parse_protocol_number;
using capo::elm327::parse_response;
using capo::elm327::Protocol;

using Bytes = std::vector<std::uint8_t>;

TEST(Elm327Response, Can11BitSingleFramesFromTwoEcus) {
    const auto r = parse_response("7E8 06 41 00 BE 3F A8 13\r7E9 06 41 00 98 18 80 11\r",
                                  Protocol::Can11Bit500k);
    ASSERT_TRUE(r.ok()) << r.error().detail;
    ASSERT_EQ(r.value().size(), 2U);
    EXPECT_EQ(r.value()[0], (EcuMessage{0x7E8, Bytes{0x41, 0x00, 0xBE, 0x3F, 0xA8, 0x13}}));
    EXPECT_EQ(r.value()[1].ecu, 0x7E9U);
}

TEST(Elm327Response, CanIgnoresPaddingAfterSingleFrameLength) {
    const auto r = parse_response("7E8 03 41 0D 32 AA AA AA AA", Protocol::Can11Bit500k);
    ASSERT_TRUE(r.ok());
    EXPECT_EQ(r.value()[0].data, (Bytes{0x41, 0x0D, 0x32}));
}

TEST(Elm327Response, CanReassemblesMultiFrameVin) {
    const auto r = parse_response(
        "7E8 10 14 49 02 01 39 42 57\r"
        "7E8 21 41 41 30 35 55 37 43\r"
        "7E8 22 50 31 32 33 34 35 36\r",
        Protocol::Can11Bit500k);
    ASSERT_TRUE(r.ok()) << r.error().detail;
    ASSERT_EQ(r.value().size(), 1U);
    const auto& d = r.value()[0].data;
    ASSERT_EQ(d.size(), 20U);
    EXPECT_EQ(std::string(d.begin() + 3, d.end()), "9BWAA05U7CP123456");
}

TEST(Elm327Response, CanInterleavedMultiFrameFromTwoEcus) {
    const auto r = parse_response(
        "7E8 10 0A 43 04 01 33 04 20\r"
        "7E9 02 43 00\r"
        "7E8 21 03 00 01 71 00 00 00\r",
        Protocol::Can11Bit500k);
    ASSERT_TRUE(r.ok()) << r.error().detail;
    ASSERT_EQ(r.value().size(), 2U);
    EXPECT_EQ(r.value()[0], (EcuMessage{0x7E9, Bytes{0x43, 0x00}}));
    EXPECT_EQ(r.value()[1].data,
              (Bytes{0x43, 0x04, 0x01, 0x33, 0x04, 0x20, 0x03, 0x00, 0x01, 0x71}));
}

TEST(Elm327Response, CanLostFrameIsAnError) {
    const auto r = parse_response(
        "7E8 10 14 49 02 01 39 42 57\r"
        "7E8 22 50 31 32 33 34 35 36\r",
        Protocol::Can11Bit500k);
    ASSERT_FALSE(r.ok());
    EXPECT_EQ(r.error().code, ErrorCode::UnexpectedResponse);
}

TEST(Elm327Response, CanIncompleteTransferIsAnError) {
    const auto r = parse_response("7E8 10 14 49 02 01 39 42 57\r7E8 21 41 41 30 35 55 37 43\r",
                                  Protocol::Can11Bit500k);
    ASSERT_FALSE(r.ok());
    EXPECT_EQ(r.error().code, ErrorCode::UnexpectedResponse);
}

TEST(Elm327Response, Can29BitHeader) {
    const auto r = parse_response("18 DA F1 10 04 43 01 01 33", Protocol::Can29Bit500k);
    ASSERT_TRUE(r.ok()) << r.error().detail;
    EXPECT_EQ(r.value()[0], (EcuMessage{0x18DAF110, Bytes{0x43, 0x01, 0x01, 0x33}}));
}

TEST(Elm327Response, Iso9141DropsHeaderAndChecksum) {
    const auto r = parse_response("SEARCHING...\r48 6B 10 43 01 33 04 20 00 00 C3\r",
                                  Protocol::Iso9141);
    ASSERT_TRUE(r.ok()) << r.error().detail;
    EXPECT_EQ(r.value()[0], (EcuMessage{0x10, Bytes{0x43, 0x01, 0x33, 0x04, 0x20, 0x00, 0x00}}));
}

TEST(Elm327Response, KwpUsesLengthFromFormatByte) {
    const auto r =
        parse_response("BUS INIT: ...OK\r84 F1 11 41 0C 1A F8 B5\r", Protocol::KwpFast);
    ASSERT_TRUE(r.ok()) << r.error().detail;
    EXPECT_EQ(r.value()[0], (EcuMessage{0x11, Bytes{0x41, 0x0C, 0x1A, 0xF8}}));
}

TEST(Elm327Response, StatusLinesBecomeErrors) {
    EXPECT_EQ(parse_response("NO DATA", Protocol::Can11Bit500k).error().code, ErrorCode::NoData);
    EXPECT_EQ(parse_response("SEARCHING...\rUNABLE TO CONNECT", Protocol::Can11Bit500k)
                  .error()
                  .code,
              ErrorCode::UnableToConnect);
    EXPECT_EQ(parse_response("BUS INIT: ...ERROR", Protocol::Iso9141).error().code,
              ErrorCode::UnableToConnect);
    EXPECT_EQ(parse_response("CAN ERROR", Protocol::Can11Bit500k).error().code,
              ErrorCode::BusError);
    EXPECT_EQ(parse_response("?", Protocol::Can11Bit500k).error().code, ErrorCode::AdapterError);
}

TEST(Elm327Response, BufferFullWinsOverPartialData) {
    const auto r = parse_response("7E8 06 41 00 BE 3F A8 13\rBUFFER FULL", Protocol::Can11Bit500k);
    ASSERT_FALSE(r.ok());
    EXPECT_EQ(r.error().code, ErrorCode::AdapterError);
}

TEST(Elm327Response, CorruptedLineIsDropped) {
    const auto only_bad = parse_response("7E8 06 41 00 BE <DATA ERROR", Protocol::Can11Bit500k);
    EXPECT_FALSE(only_bad.ok());
    const auto mixed = parse_response("7E9 03 41 0D 32\r7E8 06 41 00 <RX ERROR",
                                      Protocol::Can11Bit500k);
    ASSERT_TRUE(mixed.ok());
    EXPECT_EQ(mixed.value().size(), 1U);
}

TEST(Elm327Response, GarbageIsRejected) {
    EXPECT_FALSE(parse_response("ZZ TOP", Protocol::Can11Bit500k).ok());
    EXPECT_FALSE(parse_response("", Protocol::Can11Bit500k).ok());
    EXPECT_FALSE(parse_response("7E8 00 41", Protocol::Can11Bit500k).ok());
    EXPECT_FALSE(parse_response("7E8 07 41 00", Protocol::Can11Bit500k).ok());
}

TEST(Elm327Response, ProtocolNumber) {
    EXPECT_EQ(parse_protocol_number("A6"), Protocol::Can11Bit500k);
    EXPECT_EQ(parse_protocol_number("3"), Protocol::Iso9141);
    EXPECT_EQ(parse_protocol_number(" A5 "), Protocol::KwpFast);
    EXPECT_FALSE(parse_protocol_number("X").has_value());
    EXPECT_FALSE(parse_protocol_number("").has_value());
}

TEST(Elm327Response, FormatEcu) {
    EXPECT_EQ(capo::elm327::format_ecu(0x7E8, Protocol::Can11Bit500k), "7E8");
    EXPECT_EQ(capo::elm327::format_ecu(0x18DAF110, Protocol::Can29Bit500k), "18DAF110");
    EXPECT_EQ(capo::elm327::format_ecu(0x10, Protocol::Iso9141), "10");
}

}  // namespace
