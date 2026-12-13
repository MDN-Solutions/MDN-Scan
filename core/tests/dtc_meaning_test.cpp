// Checks the MEANING of the DTC descriptions fixed or added by the 2026-12-13
// audit (tools/dtc/audit/). The expected terms below were written by hand from
// the reference titles in tools/dtc/sources.toml; they are deliberately not
// generated from generic_dtc_ptbr.tsv, so a wrong edit to the TSV fails here.
//
// Passing these tests does not make the database complete or authoritative:
// it only pins the codes that were reviewed.

#include "capo/dtc/descriptions.hpp"
#include "capo/dtc/dtc.hpp"

#include <gtest/gtest.h>

#include <cstddef>
#include <cstdint>
#include <initializer_list>
#include <optional>
#include <string>
#include <string_view>

namespace {

using capo::dtc::Dtc;
using capo::dtc::DtcSystem;

int hex_value(char c) {
    if (c >= '0' && c <= '9') {
        return c - '0';
    }
    if (c >= 'A' && c <= 'F') {
        return c - 'A' + 10;
    }
    return -1;
}

// "P013A" -> Dtc. Fails the current test on malformed input.
std::optional<Dtc> parse(std::string_view code) {
    if (code.size() != 5) {
        ADD_FAILURE() << "bad code " << code;
        return std::nullopt;
    }
    DtcSystem system{};
    switch (code[0]) {
        case 'P':
            system = DtcSystem::Powertrain;
            break;
        case 'C':
            system = DtcSystem::Chassis;
            break;
        case 'B':
            system = DtcSystem::Body;
            break;
        case 'U':
            system = DtcSystem::Network;
            break;
        default:
            ADD_FAILURE() << "bad system in " << code;
            return std::nullopt;
    }
    unsigned suffix = 0;
    for (std::size_t i = 2; i < 5; ++i) {
        const int digit = hex_value(code[i]);
        if (digit < 0) {
            ADD_FAILURE() << "bad digit in " << code;
            return std::nullopt;
        }
        suffix = (suffix << 4U) | static_cast<unsigned>(digit);
    }
    const auto dtc = Dtc::create(system, static_cast<std::uint8_t>(code[1] - '0'),
                                 static_cast<std::uint16_t>(suffix));
    if (!dtc) {
        ADD_FAILURE() << "invalid code " << code;
    }
    return dtc;
}

struct Meaning {
    std::string_view code;
    std::initializer_list<std::string_view> must_have;
    std::initializer_list<std::string_view> must_not_have;
};

void expect_meaning(const Meaning& m) {
    const auto dtc = parse(m.code);
    ASSERT_TRUE(dtc.has_value());
    const auto text = capo::dtc::describe(*dtc);
    ASSERT_TRUE(text.has_value()) << m.code << " has no description";
    for (const std::string_view term : m.must_have) {
        EXPECT_NE(text->find(term), std::string_view::npos)
            << m.code << ": \"" << *text << "\" lacks \"" << term << "\"";
    }
    for (const std::string_view term : m.must_not_have) {
        EXPECT_EQ(text->find(term), std::string_view::npos)
            << m.code << ": \"" << *text << "\" still has \"" << term << "\"";
    }
}

void expect_all(std::initializer_list<Meaning> meanings) {
    for (const Meaning& m : meanings) {
        SCOPED_TRACE(std::string(m.code));
        expect_meaning(m);
    }
}

// Hex-suffixed codes that had been filled by extrapolating the decimal series
// (e.g. P026A..P026F as "injector cylinders 4/5"). Each has its own J2012 meaning.
TEST(DtcMeaningTest, HexCodesHaveTheirOwnJ2012Meaning) {
    expect_all({
        {"P013A", {"rico para pobre", "lenta", "banco 1, sensor 2"}, {"nenhuma atividade"}},
        {"P013B", {"pobre para rico", "lenta", "banco 1, sensor 2"}, {"aquecedor"}},
        {"P015A", {"rico para pobre", "atrasada", "banco 1, sensor 1"}, {"banco 2"}},
        {"P015B", {"pobre para rico", "atrasada", "banco 1, sensor 1"}, {"banco 2"}},
        {"P020A", {"Ponto de injeção", "cilindro 1"}, {"bico"}},
        {"P020B", {"Ponto de injeção", "cilindro 2"}, {"bico"}},
        {"P020C", {"Ponto de injeção", "cilindro 3"}, {"bico"}},
        {"P023A", {"intercooler", "circuito aberto"}, {"sobrealimentação"}},
        {"P023B", {"intercooler", "sinal baixo"}, {"sobrealimentação"}},
        {"P023C", {"intercooler", "sinal alto"}, {"sobrealimentação"}},
        {"P026A", {"Eficiência do intercooler"}, {"cilindro"}},
        {"P026B", {"Ponto de injeção", "desempenho"}, {"cilindro"}},
        {"P026C", {"Quantidade", "abaixo do esperado"}, {"cilindro"}},
        {"P026D", {"Quantidade", "acima do esperado"}, {"cilindro"}},
        {"P026E", {"intercooler", "desempenho"}, {"cilindro"}},
        {"P026F", {"termostática", "desempenho"}, {"cilindro"}},
        {"P030A", {"ignição A", "circuito aberto"}, {"cilindro"}},
        {"P030B", {"ignição A", "sinal baixo"}, {"cilindro"}},
        {"P030C", {"ignição A", "sinal alto"}, {"cilindro"}},
        {"P035A", {"ignição E", "circuito aberto"}, {"Bobina"}},
        {"P035B", {"ignição E", "sinal baixo"}, {"Bobina"}},
        {"P035C", {"ignição E", "sinal alto"}, {"Bobina"}},
        {"P075A", {"marcha G"}, {"marcha C", "marcha D"}},
        {"P075B", {"marcha G", "travado desligado"}, {"marcha C"}},
        {"P075C", {"marcha G", "travado ligado"}, {"marcha C"}},
        {"P075D", {"marcha G", "elétrica"}, {"marcha C"}},
        {"P075E", {"marcha G", "intermitente"}, {"marcha C"}},
        {"P075F", {"fluido da transmissão", "muito alto"}, {"Solenoide"}},
    });
}

// Ranges that had been shifted by the extrapolation above.
TEST(DtcMeaningTest, ShiftedRangesPointToTheRightCylinderAndSolenoid) {
    expect_all({
        {"P0270", {"cilindro 4", "sinal baixo"}, {"cilindro 7", "cilindro 6"}},
        {"P0271", {"cilindro 4", "sinal alto"}, {"cilindro 7", "cilindro 6"}},
        {"P0272", {"cilindro 4", "balanceamento"}, {"cilindro 7", "cilindro 6"}},
        {"P0273", {"cilindro 5", "sinal baixo"}, {"cilindro 7"}},
        {"P0274", {"cilindro 5", "sinal alto"}, {"cilindro 7"}},
        {"P0275", {"cilindro 5", "balanceamento"}, {"cilindro 7"}},
        {"P0276", {"cilindro 6", "sinal baixo"}, {"cilindro 8"}},
        {"P0277", {"cilindro 6", "sinal alto"}, {"cilindro 8"}},
        {"P0278", {"cilindro 6", "balanceamento"}, {"cilindro 8"}},
        {"P0760", {"marcha C"}, {"marcha D", "marcha E"}},
        {"P0761", {"marcha C", "travado desligado"}, {"marcha D"}},
        {"P0762", {"marcha C", "travado ligado"}, {"marcha D"}},
        {"P0763", {"marcha C", "elétrica"}, {"marcha D"}},
        {"P0764", {"marcha C", "intermitente"}, {"marcha D"}},
        {"P0765", {"marcha D"}, {"marcha E"}},
        {"P0766", {"marcha D", "travado desligado"}, {"marcha E"}},
        {"P0767", {"marcha D", "travado ligado"}, {"marcha E"}},
        {"P0768", {"marcha D", "elétrica"}, {"marcha E"}},
    });
}

// C0035/C0040/C0045 used to describe wheel speed sensors, which is not the
// generic J2012 meaning.
TEST(DtcMeaningTest, ChassisCodesUseGenericJ2012Meaning) {
    expect_all({
        {"C0035", {"Alimentação", "roda dianteira direita"}, {"esquerda"}},
        {"C0040", {"pedal de freio A"}, {"roda"}},
        {"C0045", {"pressão do freio B"}, {"roda"}},
    });
}

TEST(DtcMeaningTest, CodesMissingBeforeTheAuditAreDescribed) {
    expect_all({
        {"P0140", {"nenhuma atividade", "banco 1, sensor 2"}, {}},
        {"P0141", {"aquecedor", "banco 1, sensor 2"}, {}},
        {"P0160", {"nenhuma atividade", "banco 2, sensor 2"}, {}},
        {"P0161", {"aquecedor", "banco 2, sensor 2"}, {}},
        {"P0210", {"bico injetor", "circuito aberto", "cilindro 10"}, {}},
        {"P0211", {"bico injetor", "circuito aberto", "cilindro 11"}, {}},
        {"P0212", {"bico injetor", "circuito aberto", "cilindro 12"}, {}},
        {"P0240", {"sobrealimentação B", "faixa/desempenho"}, {}},
        {"P0241", {"sobrealimentação B", "sinal baixo"}, {}},
        {"P0242", {"sobrealimentação B", "sinal alto"}, {}},
        {"P0279", {"cilindro 7", "sinal baixo"}, {}},
        {"P0280", {"cilindro 7", "sinal alto"}, {}},
        {"P0281", {"cilindro 7", "balanceamento"}, {}},
        {"P0282", {"cilindro 8", "sinal baixo"}, {}},
        {"P0283", {"cilindro 8", "sinal alto"}, {}},
        {"P0284", {"cilindro 8", "balanceamento"}, {}},
        {"P0310", {"Falha de ignição", "cilindro 10"}, {}},
        {"P0311", {"Falha de ignição", "cilindro 11"}, {}},
        {"P0312", {"Falha de ignição", "cilindro 12"}, {}},
        {"P0360", {"Bobina de ignição J", "primário"}, {}},
        {"P0361", {"Bobina de ignição K", "primário"}, {}},
        {"P0362", {"Bobina de ignição L", "primário"}, {}},
        {"P0769", {"marcha D", "intermitente"}, {}},
        {"P0770", {"marcha E"}, {"desempenho", "travado", "elétrica", "intermitente"}},
        {"P0771", {"marcha E", "travado desligado"}, {}},
        {"P0772", {"marcha E", "travado ligado"}, {}},
        {"P0773", {"marcha E", "elétrica"}, {}},
        {"P0774", {"marcha E", "intermitente"}, {}},
    });
}

// Correct before, but the current J2012 revision adds a qualifier or renames.
TEST(DtcMeaningTest, RevisedTitlesFollowCurrentJ2012) {
    expect_all({
        {"P0110", {"Sensor 1", "ar de admissão", "banco 1"}, {}},
        {"P0111", {"Sensor 1", "ar de admissão", "faixa/desempenho", "banco 1"}, {}},
        {"P0112", {"Sensor 1", "ar de admissão", "sinal baixo", "banco 1"}, {}},
        {"P0113", {"Sensor 1", "ar de admissão", "sinal alto", "banco 1"}, {}},
        {"P0114", {"Sensor 1", "ar de admissão", "intermitente", "banco 1"}, {}},
        {"P0115", {"Sensor 1", "arrefecimento"}, {}},
        {"P0116", {"Sensor 1", "arrefecimento", "faixa/desempenho"}, {}},
        {"P0117", {"Sensor 1", "arrefecimento", "sinal baixo"}, {}},
        {"P0118", {"Sensor 1", "arrefecimento", "sinal alto"}, {}},
        {"P0119", {"Sensor 1", "arrefecimento", "intermitente"}, {}},
        {"P0425", {"catalisador", "banco 1, sensor 1"}, {}},
        {"P0426", {"catalisador", "faixa/desempenho", "banco 1, sensor 1"}, {}},
        {"P0427", {"catalisador", "sinal baixo", "banco 1, sensor 1"}, {}},
        {"P0428", {"catalisador", "sinal alto", "banco 1, sensor 1"}, {}},
        {"P2279", {"admissão de ar", "banco 1"}, {}},
        {"P0350", {"bobinas de ignição", "circuito aberto"}, {}},
        {"P0351", {"Bobina de ignição A", "primário/circuito aberto"}, {"secundário"}},
        {"P0352", {"Bobina de ignição B", "primário/circuito aberto"}, {"secundário"}},
        {"P0353", {"Bobina de ignição C", "primário/circuito aberto"}, {"secundário"}},
        {"P0354", {"Bobina de ignição D", "primário/circuito aberto"}, {"secundário"}},
        {"P0355", {"Bobina de ignição E", "primário/circuito aberto"}, {"secundário"}},
        {"P0356", {"Bobina de ignição F", "primário/circuito aberto"}, {"secundário"}},
        {"P0357", {"Bobina de ignição G", "primário/circuito aberto"}, {"secundário"}},
        {"P0358", {"Bobina de ignição H", "primário/circuito aberto"}, {"secundário"}},
        {"P0359", {"Bobina de ignição I", "primário/circuito aberto"}, {"secundário"}},
        {"P0381", {"vela aquecedora", "circuito aberto"}, {}},
        {"P0403", {"EGR", "circuito aberto"}, {}},
        {"P0449", {"respiro", "circuito aberto"}, {}},
        {"P0650", {"MIL", "circuito aberto"}, {}},
        {"P0654", {"rotação do motor", "circuito aberto"}, {}},
        {"P0421", {"catalisador 1", "banco 1"}, {"aquecimento"}},
        {"P0422", {"catalisador 2", "banco 1"}, {"principal"}},
        {"P0431", {"catalisador 1", "banco 2"}, {"aquecimento"}},
        {"P0432", {"catalisador 2", "banco 2"}, {"principal"}},
    });
}

TEST(DtcMeaningTest, SingleSourceDescriptionIsNotConfirmed) {
    const auto c0050 = capo::dtc::lookup(*parse("C0050"));
    ASSERT_TRUE(c0050.has_value());
    EXPECT_FALSE(c0050->confirmed);

    const auto p0133 = capo::dtc::lookup(*parse("P0133"));
    ASSERT_TRUE(p0133.has_value());
    EXPECT_TRUE(p0133->confirmed);
    EXPECT_EQ(capo::dtc::describe(*parse("P0133")), p0133->text);
}

TEST(DtcMeaningTest, ManufacturerCodesAreNotGivenTheGenericMeaning) {
    // P1270 / C1035 share suffixes with generic entries but belong to the
    // manufacturer; the generic text must never be used for them.
    EXPECT_FALSE(capo::dtc::lookup(*parse("P1270")).has_value());
    EXPECT_FALSE(capo::dtc::lookup(*parse("C1035")).has_value());
    EXPECT_FALSE(capo::dtc::lookup(*parse("U1100")).has_value());
}

// Guards against silently losing entries: 603 audited - 0 removed + 28 added.
TEST(DtcMeaningTest, DatabaseSizeAfterAudit) { EXPECT_EQ(capo::dtc::description_count(), 631U); }

}  // namespace
