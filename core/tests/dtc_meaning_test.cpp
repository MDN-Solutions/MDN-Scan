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
        {.code = "P013A",
         .must_have = {"rico para pobre", "lenta", "banco 1, sensor 2"},
         .must_not_have = {"nenhuma atividade"}},
        {.code = "P013B",
         .must_have = {"pobre para rico", "lenta", "banco 1, sensor 2"},
         .must_not_have = {"aquecedor"}},
        {.code = "P015A",
         .must_have = {"rico para pobre", "atrasada", "banco 1, sensor 1"},
         .must_not_have = {"banco 2"}},
        {.code = "P015B",
         .must_have = {"pobre para rico", "atrasada", "banco 1, sensor 1"},
         .must_not_have = {"banco 2"}},
        {.code = "P020A",
         .must_have = {"Ponto de injeção", "cilindro 1"},
         .must_not_have = {"bico"}},
        {.code = "P020B",
         .must_have = {"Ponto de injeção", "cilindro 2"},
         .must_not_have = {"bico"}},
        {.code = "P020C",
         .must_have = {"Ponto de injeção", "cilindro 3"},
         .must_not_have = {"bico"}},
        {.code = "P023A",
         .must_have = {"intercooler", "circuito aberto"},
         .must_not_have = {"sobrealimentação"}},
        {.code = "P023B",
         .must_have = {"intercooler", "sinal baixo"},
         .must_not_have = {"sobrealimentação"}},
        {.code = "P023C",
         .must_have = {"intercooler", "sinal alto"},
         .must_not_have = {"sobrealimentação"}},
        {.code = "P026A",
         .must_have = {"Eficiência do intercooler"},
         .must_not_have = {"cilindro"}},
        {.code = "P026B",
         .must_have = {"Ponto de injeção", "desempenho"},
         .must_not_have = {"cilindro"}},
        {.code = "P026C",
         .must_have = {"Quantidade", "abaixo do esperado"},
         .must_not_have = {"cilindro"}},
        {.code = "P026D",
         .must_have = {"Quantidade", "acima do esperado"},
         .must_not_have = {"cilindro"}},
        {.code = "P026E",
         .must_have = {"intercooler", "desempenho"},
         .must_not_have = {"cilindro"}},
        {.code = "P026F",
         .must_have = {"termostática", "desempenho"},
         .must_not_have = {"cilindro"}},
        {.code = "P030A",
         .must_have = {"ignição A", "circuito aberto"},
         .must_not_have = {"cilindro"}},
        {.code = "P030B", .must_have = {"ignição A", "sinal baixo"}, .must_not_have = {"cilindro"}},
        {.code = "P030C", .must_have = {"ignição A", "sinal alto"}, .must_not_have = {"cilindro"}},
        {.code = "P035A",
         .must_have = {"ignição E", "circuito aberto"},
         .must_not_have = {"Bobina"}},
        {.code = "P035B", .must_have = {"ignição E", "sinal baixo"}, .must_not_have = {"Bobina"}},
        {.code = "P035C", .must_have = {"ignição E", "sinal alto"}, .must_not_have = {"Bobina"}},
        {.code = "P075A", .must_have = {"marcha G"}, .must_not_have = {"marcha C", "marcha D"}},
        {.code = "P075B",
         .must_have = {"marcha G", "travado desligado"},
         .must_not_have = {"marcha C"}},
        {.code = "P075C",
         .must_have = {"marcha G", "travado ligado"},
         .must_not_have = {"marcha C"}},
        {.code = "P075D", .must_have = {"marcha G", "elétrica"}, .must_not_have = {"marcha C"}},
        {.code = "P075E", .must_have = {"marcha G", "intermitente"}, .must_not_have = {"marcha C"}},
        {.code = "P075F",
         .must_have = {"fluido da transmissão", "muito alto"},
         .must_not_have = {"Solenoide"}},
    });
}

// Ranges that had been shifted by the extrapolation above.
TEST(DtcMeaningTest, ShiftedRangesPointToTheRightCylinderAndSolenoid) {
    expect_all({
        {.code = "P0270",
         .must_have = {"cilindro 4", "sinal baixo"},
         .must_not_have = {"cilindro 7", "cilindro 6"}},
        {.code = "P0271",
         .must_have = {"cilindro 4", "sinal alto"},
         .must_not_have = {"cilindro 7", "cilindro 6"}},
        {.code = "P0272",
         .must_have = {"cilindro 4", "balanceamento"},
         .must_not_have = {"cilindro 7", "cilindro 6"}},
        {.code = "P0273",
         .must_have = {"cilindro 5", "sinal baixo"},
         .must_not_have = {"cilindro 7"}},
        {.code = "P0274",
         .must_have = {"cilindro 5", "sinal alto"},
         .must_not_have = {"cilindro 7"}},
        {.code = "P0275",
         .must_have = {"cilindro 5", "balanceamento"},
         .must_not_have = {"cilindro 7"}},
        {.code = "P0276",
         .must_have = {"cilindro 6", "sinal baixo"},
         .must_not_have = {"cilindro 8"}},
        {.code = "P0277",
         .must_have = {"cilindro 6", "sinal alto"},
         .must_not_have = {"cilindro 8"}},
        {.code = "P0278",
         .must_have = {"cilindro 6", "balanceamento"},
         .must_not_have = {"cilindro 8"}},
        {.code = "P0760", .must_have = {"marcha C"}, .must_not_have = {"marcha D", "marcha E"}},
        {.code = "P0761",
         .must_have = {"marcha C", "travado desligado"},
         .must_not_have = {"marcha D"}},
        {.code = "P0762",
         .must_have = {"marcha C", "travado ligado"},
         .must_not_have = {"marcha D"}},
        {.code = "P0763", .must_have = {"marcha C", "elétrica"}, .must_not_have = {"marcha D"}},
        {.code = "P0764", .must_have = {"marcha C", "intermitente"}, .must_not_have = {"marcha D"}},
        {.code = "P0765", .must_have = {"marcha D"}, .must_not_have = {"marcha E"}},
        {.code = "P0766",
         .must_have = {"marcha D", "travado desligado"},
         .must_not_have = {"marcha E"}},
        {.code = "P0767",
         .must_have = {"marcha D", "travado ligado"},
         .must_not_have = {"marcha E"}},
        {.code = "P0768", .must_have = {"marcha D", "elétrica"}, .must_not_have = {"marcha E"}},
    });
}

// C0035/C0040/C0045 used to describe wheel speed sensors, which is not the
// generic J2012 meaning.
TEST(DtcMeaningTest, ChassisCodesUseGenericJ2012Meaning) {
    expect_all({
        {.code = "C0035",
         .must_have = {"Alimentação", "roda dianteira direita"},
         .must_not_have = {"esquerda"}},
        {.code = "C0040", .must_have = {"pedal de freio A"}, .must_not_have = {"roda"}},
        {.code = "C0045", .must_have = {"pressão do freio B"}, .must_not_have = {"roda"}},
    });
}

TEST(DtcMeaningTest, CodesMissingBeforeTheAuditAreDescribed) {
    expect_all({
        {.code = "P0140",
         .must_have = {"nenhuma atividade", "banco 1, sensor 2"},
         .must_not_have = {}},
        {.code = "P0141", .must_have = {"aquecedor", "banco 1, sensor 2"}, .must_not_have = {}},
        {.code = "P0160",
         .must_have = {"nenhuma atividade", "banco 2, sensor 2"},
         .must_not_have = {}},
        {.code = "P0161", .must_have = {"aquecedor", "banco 2, sensor 2"}, .must_not_have = {}},
        {.code = "P0210",
         .must_have = {"bico injetor", "circuito aberto", "cilindro 10"},
         .must_not_have = {}},
        {.code = "P0211",
         .must_have = {"bico injetor", "circuito aberto", "cilindro 11"},
         .must_not_have = {}},
        {.code = "P0212",
         .must_have = {"bico injetor", "circuito aberto", "cilindro 12"},
         .must_not_have = {}},
        {.code = "P0240",
         .must_have = {"sobrealimentação B", "faixa/desempenho"},
         .must_not_have = {}},
        {.code = "P0241", .must_have = {"sobrealimentação B", "sinal baixo"}, .must_not_have = {}},
        {.code = "P0242", .must_have = {"sobrealimentação B", "sinal alto"}, .must_not_have = {}},
        {.code = "P0279", .must_have = {"cilindro 7", "sinal baixo"}, .must_not_have = {}},
        {.code = "P0280", .must_have = {"cilindro 7", "sinal alto"}, .must_not_have = {}},
        {.code = "P0281", .must_have = {"cilindro 7", "balanceamento"}, .must_not_have = {}},
        {.code = "P0282", .must_have = {"cilindro 8", "sinal baixo"}, .must_not_have = {}},
        {.code = "P0283", .must_have = {"cilindro 8", "sinal alto"}, .must_not_have = {}},
        {.code = "P0284", .must_have = {"cilindro 8", "balanceamento"}, .must_not_have = {}},
        {.code = "P0310", .must_have = {"Falha de ignição", "cilindro 10"}, .must_not_have = {}},
        {.code = "P0311", .must_have = {"Falha de ignição", "cilindro 11"}, .must_not_have = {}},
        {.code = "P0312", .must_have = {"Falha de ignição", "cilindro 12"}, .must_not_have = {}},
        {.code = "P0360", .must_have = {"Bobina de ignição J", "primário"}, .must_not_have = {}},
        {.code = "P0361", .must_have = {"Bobina de ignição K", "primário"}, .must_not_have = {}},
        {.code = "P0362", .must_have = {"Bobina de ignição L", "primário"}, .must_not_have = {}},
        {.code = "P0769", .must_have = {"marcha D", "intermitente"}, .must_not_have = {}},
        {.code = "P0770",
         .must_have = {"marcha E"},
         .must_not_have = {"desempenho", "travado", "elétrica", "intermitente"}},
        {.code = "P0771", .must_have = {"marcha E", "travado desligado"}, .must_not_have = {}},
        {.code = "P0772", .must_have = {"marcha E", "travado ligado"}, .must_not_have = {}},
        {.code = "P0773", .must_have = {"marcha E", "elétrica"}, .must_not_have = {}},
        {.code = "P0774", .must_have = {"marcha E", "intermitente"}, .must_not_have = {}},
    });
}

// Correct before, but the current J2012 revision adds a qualifier or renames.
TEST(DtcMeaningTest, RevisedTitlesFollowCurrentJ2012) {
    expect_all({
        {.code = "P0110",
         .must_have = {"Sensor 1", "ar de admissão", "banco 1"},
         .must_not_have = {}},
        {.code = "P0111",
         .must_have = {"Sensor 1", "ar de admissão", "faixa/desempenho", "banco 1"},
         .must_not_have = {}},
        {.code = "P0112",
         .must_have = {"Sensor 1", "ar de admissão", "sinal baixo", "banco 1"},
         .must_not_have = {}},
        {.code = "P0113",
         .must_have = {"Sensor 1", "ar de admissão", "sinal alto", "banco 1"},
         .must_not_have = {}},
        {.code = "P0114",
         .must_have = {"Sensor 1", "ar de admissão", "intermitente", "banco 1"},
         .must_not_have = {}},
        {.code = "P0115", .must_have = {"Sensor 1", "arrefecimento"}, .must_not_have = {}},
        {.code = "P0116",
         .must_have = {"Sensor 1", "arrefecimento", "faixa/desempenho"},
         .must_not_have = {}},
        {.code = "P0117",
         .must_have = {"Sensor 1", "arrefecimento", "sinal baixo"},
         .must_not_have = {}},
        {.code = "P0118",
         .must_have = {"Sensor 1", "arrefecimento", "sinal alto"},
         .must_not_have = {}},
        {.code = "P0119",
         .must_have = {"Sensor 1", "arrefecimento", "intermitente"},
         .must_not_have = {}},
        {.code = "P0425", .must_have = {"catalisador", "banco 1, sensor 1"}, .must_not_have = {}},
        {.code = "P0426",
         .must_have = {"catalisador", "faixa/desempenho", "banco 1, sensor 1"},
         .must_not_have = {}},
        {.code = "P0427",
         .must_have = {"catalisador", "sinal baixo", "banco 1, sensor 1"},
         .must_not_have = {}},
        {.code = "P0428",
         .must_have = {"catalisador", "sinal alto", "banco 1, sensor 1"},
         .must_not_have = {}},
        {.code = "P2279", .must_have = {"admissão de ar", "banco 1"}, .must_not_have = {}},
        {.code = "P0350",
         .must_have = {"bobinas de ignição", "circuito aberto"},
         .must_not_have = {}},
        {.code = "P0351",
         .must_have = {"Bobina de ignição A", "primário/circuito aberto"},
         .must_not_have = {"secundário"}},
        {.code = "P0352",
         .must_have = {"Bobina de ignição B", "primário/circuito aberto"},
         .must_not_have = {"secundário"}},
        {.code = "P0353",
         .must_have = {"Bobina de ignição C", "primário/circuito aberto"},
         .must_not_have = {"secundário"}},
        {.code = "P0354",
         .must_have = {"Bobina de ignição D", "primário/circuito aberto"},
         .must_not_have = {"secundário"}},
        {.code = "P0355",
         .must_have = {"Bobina de ignição E", "primário/circuito aberto"},
         .must_not_have = {"secundário"}},
        {.code = "P0356",
         .must_have = {"Bobina de ignição F", "primário/circuito aberto"},
         .must_not_have = {"secundário"}},
        {.code = "P0357",
         .must_have = {"Bobina de ignição G", "primário/circuito aberto"},
         .must_not_have = {"secundário"}},
        {.code = "P0358",
         .must_have = {"Bobina de ignição H", "primário/circuito aberto"},
         .must_not_have = {"secundário"}},
        {.code = "P0359",
         .must_have = {"Bobina de ignição I", "primário/circuito aberto"},
         .must_not_have = {"secundário"}},
        {.code = "P0381", .must_have = {"vela aquecedora", "circuito aberto"}, .must_not_have = {}},
        {.code = "P0403", .must_have = {"EGR", "circuito aberto"}, .must_not_have = {}},
        {.code = "P0449", .must_have = {"respiro", "circuito aberto"}, .must_not_have = {}},
        {.code = "P0650", .must_have = {"MIL", "circuito aberto"}, .must_not_have = {}},
        {.code = "P0654",
         .must_have = {"rotação do motor", "circuito aberto"},
         .must_not_have = {}},
        {.code = "P0421",
         .must_have = {"catalisador 1", "banco 1"},
         .must_not_have = {"aquecimento"}},
        {.code = "P0422",
         .must_have = {"catalisador 2", "banco 1"},
         .must_not_have = {"principal"}},
        {.code = "P0431",
         .must_have = {"catalisador 1", "banco 2"},
         .must_not_have = {"aquecimento"}},
        {.code = "P0432",
         .must_have = {"catalisador 2", "banco 2"},
         .must_not_have = {"principal"}},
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
