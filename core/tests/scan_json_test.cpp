#include "capo/diag/scan.hpp"

#include <gtest/gtest.h>

#include <string>

namespace {

using capo::diag::ScanReport;
using capo::diag::to_json;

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

}  // namespace
