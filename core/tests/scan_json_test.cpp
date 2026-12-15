#include "capo/diag/scan.hpp"

#include <gtest/gtest.h>

#include <string>

namespace {

using capo::diag::ScanReport;
using capo::diag::to_json;
using capo::dtc::CodeOrigin;
using capo::obd::DtcKind;

// Adapter-supplied text (identity, status lines) is untrusted: the JSON must
// stay valid UTF-8 whatever bytes the adapter sends, or the data library
// rejects the whole scan when importing it.
std::string json_with_identity(const std::string& identity) {
    ScanReport r;
    r.adapter_identity = identity;
    return to_json(r);
}

TEST(ScanJson, KeepsValidUtf8) {
    const auto json = json_with_identity("Adaptador ação °C λ");
    EXPECT_NE(json.find(R"("adapter_identity":"Adaptador ação °C λ")"), std::string::npos);
}

TEST(ScanJson, ReplacesInvalidBytes) {
    const auto json = json_with_identity("ELM327 v1.5\xFF\xFE");
    EXPECT_NE(json.find(R"("adapter_identity":"ELM327 v1.5\ufffd\ufffd")"), std::string::npos);
}

TEST(ScanJson, ReplacesTruncatedSequence) {
    // "ç" is C3 A7; a lone C3 at the end of the text is incomplete.
    const auto json = json_with_identity("ELM\xC3");
    EXPECT_NE(json.find(R"("adapter_identity":"ELM\ufffd")"), std::string::npos);
}

TEST(ScanJson, ReplacesOverlongAndSurrogateEncodings) {
    // C0 AF: overlong '/'; ED A0 80: UTF-16 surrogate D800; F4 90 80 80: above U+10FFFF.
    const auto json = json_with_identity(
        "a\xC0\xAF"
        "b\xED\xA0\x80"
        "c\xF4\x90\x80\x80"
        "d");
    EXPECT_EQ(json.find('\xC0'), std::string::npos);
    EXPECT_EQ(json.find('\xED'), std::string::npos);
    EXPECT_EQ(json.find('\xF4'), std::string::npos);
    EXPECT_NE(
        json.find(
            R"("adapter_identity":"a\ufffd\ufffdb\ufffd\ufffd\ufffdc\ufffd\ufffd\ufffd\ufffdd")"),
        std::string::npos);
}

// json_string() consumes the input in steps of different sizes: one escaped
// ASCII byte, a whole multi-byte character, or one maximal ill-formed subpart.
// Interleaving them checks that no byte is skipped or emitted twice.
TEST(ScanJson, InterleavesAsciiValidAndInvalidSequences) {
    const auto json = json_with_identity(
        "\""                // escaped quote
        "\xC3\xA7"          // ç
        "\xE2\x82"          // € cut short by the next byte: one U+FFFD
        "\""                // escaped quote right after it
        "\xF0\x9F\x9A\x97"  // U+1F697, 4 bytes
        "\x80"              // stray continuation byte
        "\\"                // escaped backslash
        "\xE2\x82\xAC"      // €
        "\n"                // escaped newline
        "\xF0\x9F\x9A");    // truncated at the end: one U+FFFD
    EXPECT_NE(json.find(R"j("adapter_identity":"\"ç\ufffd\"🚗\ufffd\\€\n\ufffd")j"),
              std::string::npos)
        << json;
}

TEST(ScanJson, EscapesControlCharacters) {
    const auto json = json_with_identity(std::string("A\"B\\C\x01"));
    EXPECT_NE(json.find(R"("adapter_identity":"A\"B\\C\u0001")"), std::string::npos);
}

TEST(ScanJson, WarningsAreSanitisedToo) {
    ScanReport r;
    r.warnings.emplace_back("DTC Pendente: BusError (CAN ERROR \x91)");
    const auto json = to_json(r);
    EXPECT_NE(json.find(R"j("DTC Pendente: BusError (CAN ERROR \ufffd)")j"), std::string::npos);
}

// Every field of a full report, in the order the data library reads them
// (ext-data/src/scan_json.rs). Guards the layout against refactoring.
ScanReport full_report() {
    ScanReport r;
    r.started_at = "2026-12-14T10:00:00Z";
    r.finished_at = "2026-12-14T10:00:09Z";
    r.transport = "127.0.0.1:35000";
    r.adapter_identity = "ELM327 v1.5";
    r.adapter_description = "OBDII to RS232 Interpreter";
    r.battery_voltage = 12.6;
    r.protocol = "ISO 15765-4 CAN (11 bits, 500 kbaud)";
    r.vin = "9BWZZZ377VT004251";
    r.vin_info = capo::vehicle::VinInfo{};
    r.vin_info->wmi = "9BW";
    r.vin_info->manufacturer = "Volkswagen do Brasil";
    r.vin_info->country = "Brasil";
    r.vin_info->model_year = 2027;
    r.vin_info->model_year_alternative = 1997;
    r.mil_on = true;
    r.dtc_count_reported = 2;
    r.dtcs.push_back({.ecu = "7E8",
                      .code = "P0133",
                      .kind = DtcKind::Stored,
                      .origin = CodeOrigin::Generic,
                      .description = "Sonda lenta"});
    r.dtcs.push_back({.ecu = "7E9",
                      .code = "P1234",
                      .kind = DtcKind::Pending,
                      .origin = CodeOrigin::ManufacturerSpecific,
                      .description = std::nullopt});
    capo::diag::Reading rd;
    rd.ecu = "7E8";
    rd.service = 1;
    rd.pid = 0x0C;
    rd.name = "Rotação do motor";
    rd.unit = "rpm";
    rd.value = 812.5;
    rd.raw_hex = "0C B2";
    r.readings.push_back(rd);
    rd.pid = 0x99;
    rd.name = "";
    rd.unit = "";
    rd.value = std::nullopt;
    rd.raw_hex = "01";
    r.readings.push_back(rd);
    r.ecu_info.push_back({"7E8", "vin", "9BWZZZ377VT004251", "01 39"});
    r.ecu_info.push_back({"7E8", "supported_pids_01", "0C 0D", {}});
    r.warnings.emplace_back("PID 42: NoData");
    r.warnings.emplace_back("status MIL (01 01): Timeout");
    return r;
}

TEST(ScanJson, FullReportLayout) {
    EXPECT_EQ(
        to_json(full_report()),
        R"json({"started_at":"2026-12-14T10:00:00Z","finished_at":"2026-12-14T10:00:09Z","transport":"127.0.0.1:35000","adapter_identity":"ELM327 v1.5","adapter_description":"OBDII to RS232 Interpreter","battery_voltage":12.6,"protocol":"ISO 15765-4 CAN (11 bits, 500 kbaud)","vin":"9BWZZZ377VT004251","vin_info":{"wmi":"9BW","manufacturer":"Volkswagen do Brasil","country":"Brasil","model_year":2027,"model_year_alternative":1997},"mil_on":true,"dtc_count_reported":2,"dtcs":[{"ecu":"7E8","code":"P0133","kind":"stored","origin":"generic","description":"Sonda lenta"},{"ecu":"7E9","code":"P1234","kind":"pending","origin":"manufacturer","description":null}],"readings":[{"ecu":"7E8","service":1,"pid":12,"name":"Rotação do motor","unit":"rpm","value":812.5,"raw_hex":"0C B2"},{"ecu":"7E8","service":1,"pid":153,"name":"","unit":"","value":null,"raw_hex":"01"}],"ecu_info":[{"ecu":"7E8","key":"vin","value":"9BWZZZ377VT004251","raw_hex":"01 39"},{"ecu":"7E8","key":"supported_pids_01","value":"0C 0D","raw_hex":""}],"warnings":["PID 42: NoData","status MIL (01 01): Timeout"]})json");
}

TEST(ScanJson, EmptyReportUsesNullsAndEmptyLists) {
    EXPECT_EQ(
        to_json(ScanReport{}),
        R"json({"started_at":"","finished_at":"","transport":"","adapter_identity":"","adapter_description":"","battery_voltage":null,"protocol":"","vin":null,"vin_info":null,"mil_on":null,"dtc_count_reported":0,"dtcs":[],"readings":[],"ecu_info":[],"warnings":[]})json");
}

}  // namespace

// Numbers are written with the shortest text that reads back as the same
// double: odometer values (PID 0xA6, 0.1 km) must not be rounded.
TEST(ScanJson, NumbersRoundTripWithoutRounding) {
    auto reading = [](double v) {
        capo::diag::Reading r;
        r.ecu = "7E8";
        r.pid = 0xA6;
        r.value = v;
        return capo::diag::to_json(std::vector<capo::diag::Reading>{r});
    };
    EXPECT_NE(reading(123456.7).find(R"("value":123456.7,)"), std::string::npos);
    EXPECT_NE(reading(429496729.5).find(R"("value":429496729.5,)"), std::string::npos);
    EXPECT_NE(reading(812.5).find(R"("value":812.5,)"), std::string::npos);
    EXPECT_NE(reading(0.1).find(R"("value":0.1,)"), std::string::npos);
    EXPECT_NE(reading(-40).find(R"("value":-40,)"), std::string::npos);
}
