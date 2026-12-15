#include "capo/obd/obd.hpp"

#include "capo/vehicle/vin.hpp"

#include <algorithm>
#include <array>
#include <map>
#include <string>

namespace capo::obd {
namespace {

constexpr std::uint8_t kNegativeResponse = 0x7F;

bool is_fatal(const Error& e) {
    return e.code == ErrorCode::Disconnected || e.code == ErrorCode::NotOpen;
}

double word(std::span<const std::uint8_t> d) {
    return static_cast<double>((static_cast<unsigned>(d[0]) << 8U) | d[1]);
}
double a(std::span<const std::uint8_t> d) { return static_cast<double>(d[0]); }

// SAE J1979 / ISO 15031-5 scalings. Only PIDs whose formula is unambiguous.
constexpr std::array<PidDefinition, 44> kPids{{
    {.pid = 0x04,
     .length = 1,
     .name_pt = "Carga calculada do motor",
     .unit = "%",
     .decode = [](auto d) { return a(d) * 100.0 / 255.0; }},
    {.pid = 0x05,
     .length = 1,
     .name_pt = "Temperatura do líquido de arrefecimento",
     .unit = "°C",
     .decode = [](auto d) { return a(d) - 40.0; }},
    {.pid = 0x06,
     .length = 1,
     .name_pt = "Correção de combustível curto prazo (banco 1)",
     .unit = "%",
     .decode = [](auto d) { return (a(d) * 100.0 / 128.0) - 100.0; }},
    {.pid = 0x07,
     .length = 1,
     .name_pt = "Correção de combustível longo prazo (banco 1)",
     .unit = "%",
     .decode = [](auto d) { return (a(d) * 100.0 / 128.0) - 100.0; }},
    {.pid = 0x08,
     .length = 1,
     .name_pt = "Correção de combustível curto prazo (banco 2)",
     .unit = "%",
     .decode = [](auto d) { return (a(d) * 100.0 / 128.0) - 100.0; }},
    {.pid = 0x09,
     .length = 1,
     .name_pt = "Correção de combustível longo prazo (banco 2)",
     .unit = "%",
     .decode = [](auto d) { return (a(d) * 100.0 / 128.0) - 100.0; }},
    {.pid = 0x0A,
     .length = 1,
     .name_pt = "Pressão de combustível",
     .unit = "kPa",
     .decode = [](auto d) { return a(d) * 3.0; }},
    {.pid = 0x0B,
     .length = 1,
     .name_pt = "Pressão absoluta do coletor (MAP)",
     .unit = "kPa",
     .decode = [](auto d) { return a(d); }},
    {.pid = 0x0C,
     .length = 2,
     .name_pt = "Rotação do motor",
     .unit = "rpm",
     .decode = [](auto d) { return word(d) / 4.0; }},
    {.pid = 0x0D,
     .length = 1,
     .name_pt = "Velocidade do veículo",
     .unit = "km/h",
     .decode = [](auto d) { return a(d); }},
    {.pid = 0x0E,
     .length = 1,
     .name_pt = "Avanço de ignição",
     .unit = "°",
     .decode = [](auto d) { return (a(d) / 2.0) - 64.0; }},
    {.pid = 0x0F,
     .length = 1,
     .name_pt = "Temperatura do ar de admissão",
     .unit = "°C",
     .decode = [](auto d) { return a(d) - 40.0; }},
    {.pid = 0x10,
     .length = 2,
     .name_pt = "Fluxo de ar (MAF)",
     .unit = "g/s",
     .decode = [](auto d) { return word(d) / 100.0; }},
    {.pid = 0x11,
     .length = 1,
     .name_pt = "Posição da borboleta",
     .unit = "%",
     .decode = [](auto d) { return a(d) * 100.0 / 255.0; }},
    {.pid = 0x14,
     .length = 2,
     .name_pt = "Sonda lambda B1S1 (tensão)",
     .unit = "V",
     .decode = [](auto d) { return a(d) / 200.0; }},
    {.pid = 0x15,
     .length = 2,
     .name_pt = "Sonda lambda B1S2 (tensão)",
     .unit = "V",
     .decode = [](auto d) { return a(d) / 200.0; }},
    {.pid = 0x16,
     .length = 2,
     .name_pt = "Sonda lambda B1S3 (tensão)",
     .unit = "V",
     .decode = [](auto d) { return a(d) / 200.0; }},
    {.pid = 0x17,
     .length = 2,
     .name_pt = "Sonda lambda B1S4 (tensão)",
     .unit = "V",
     .decode = [](auto d) { return a(d) / 200.0; }},
    {.pid = 0x18,
     .length = 2,
     .name_pt = "Sonda lambda B2S1 (tensão)",
     .unit = "V",
     .decode = [](auto d) { return a(d) / 200.0; }},
    {.pid = 0x19,
     .length = 2,
     .name_pt = "Sonda lambda B2S2 (tensão)",
     .unit = "V",
     .decode = [](auto d) { return a(d) / 200.0; }},
    {.pid = 0x1F,
     .length = 2,
     .name_pt = "Tempo desde a partida",
     .unit = "s",
     .decode = [](auto d) { return word(d); }},
    {.pid = 0x21,
     .length = 2,
     .name_pt = "Distância percorrida com a MIL acesa",
     .unit = "km",
     .decode = [](auto d) { return word(d); }},
    {.pid = 0x22,
     .length = 2,
     .name_pt = "Pressão do rail (relativa ao vácuo)",
     .unit = "kPa",
     .decode = [](auto d) { return word(d) * 0.079; }},
    {.pid = 0x23,
     .length = 2,
     .name_pt = "Pressão do rail de combustível",
     .unit = "kPa",
     .decode = [](auto d) { return word(d) * 10.0; }},
    {.pid = 0x2C,
     .length = 1,
     .name_pt = "EGR comandada",
     .unit = "%",
     .decode = [](auto d) { return a(d) * 100.0 / 255.0; }},
    {.pid = 0x2E,
     .length = 1,
     .name_pt = "Purga do canister comandada",
     .unit = "%",
     .decode = [](auto d) { return a(d) * 100.0 / 255.0; }},
    {.pid = 0x2F,
     .length = 1,
     .name_pt = "Nível de combustível",
     .unit = "%",
     .decode = [](auto d) { return a(d) * 100.0 / 255.0; }},
    {.pid = 0x30,
     .length = 1,
     .name_pt = "Aquecimentos desde a limpeza dos códigos",
     .unit = "",
     .decode = [](auto d) { return a(d); }},
    {.pid = 0x31,
     .length = 2,
     .name_pt = "Distância desde a limpeza dos códigos",
     .unit = "km",
     .decode = [](auto d) { return word(d); }},
    {.pid = 0x33,
     .length = 1,
     .name_pt = "Pressão barométrica",
     .unit = "kPa",
     .decode = [](auto d) { return a(d); }},
    {.pid = 0x3C,
     .length = 2,
     .name_pt = "Temperatura do catalisador B1S1",
     .unit = "°C",
     .decode = [](auto d) { return (word(d) / 10.0) - 40.0; }},
    {.pid = 0x3D,
     .length = 2,
     .name_pt = "Temperatura do catalisador B2S1",
     .unit = "°C",
     .decode = [](auto d) { return (word(d) / 10.0) - 40.0; }},
    {.pid = 0x42,
     .length = 2,
     .name_pt = "Tensão do módulo de controle",
     .unit = "V",
     .decode = [](auto d) { return word(d) / 1000.0; }},
    {.pid = 0x43,
     .length = 2,
     .name_pt = "Carga absoluta",
     .unit = "%",
     .decode = [](auto d) { return word(d) * 100.0 / 255.0; }},
    {.pid = 0x44,
     .length = 2,
     .name_pt = "Lambda comandada",
     .unit = "λ",
     .decode = [](auto d) { return word(d) * 2.0 / 65536.0; }},
    {.pid = 0x45,
     .length = 1,
     .name_pt = "Posição relativa da borboleta",
     .unit = "%",
     .decode = [](auto d) { return a(d) * 100.0 / 255.0; }},
    {.pid = 0x46,
     .length = 1,
     .name_pt = "Temperatura ambiente",
     .unit = "°C",
     .decode = [](auto d) { return a(d) - 40.0; }},
    {.pid = 0x49,
     .length = 1,
     .name_pt = "Posição do pedal do acelerador D",
     .unit = "%",
     .decode = [](auto d) { return a(d) * 100.0 / 255.0; }},
    {.pid = 0x4C,
     .length = 1,
     .name_pt = "Atuador da borboleta comandado",
     .unit = "%",
     .decode = [](auto d) { return a(d) * 100.0 / 255.0; }},
    {.pid = 0x4D,
     .length = 2,
     .name_pt = "Tempo com a MIL acesa",
     .unit = "min",
     .decode = [](auto d) { return word(d); }},
    {.pid = 0x4E,
     .length = 2,
     .name_pt = "Tempo desde a limpeza dos códigos",
     .unit = "min",
     .decode = [](auto d) { return word(d); }},
    {.pid = 0x5C,
     .length = 1,
     .name_pt = "Temperatura do óleo do motor",
     .unit = "°C",
     .decode = [](auto d) { return a(d) - 40.0; }},
    {.pid = 0x5E,
     .length = 2,
     .name_pt = "Consumo de combustível do motor",
     .unit = "L/h",
     .decode = [](auto d) { return word(d) / 20.0; }},
    {.pid = 0xA6,
     .length = 4,
     .name_pt = "Odômetro (informado pela ECU)",
     .unit = "km",
     .decode =
         [](auto d) {
             const auto v = (static_cast<std::uint32_t>(d[0]) << 24U) |
                            (static_cast<std::uint32_t>(d[1]) << 16U) |
                            (static_cast<std::uint32_t>(d[2]) << 8U) | d[3];
             return static_cast<double>(v) / 10.0;
         }},
}};

// K-line/J1850: "49 <pid> <seq> b1 b2 b3 b4" per message, possibly several ECUs.
// CAN: "49 <pid> <count> ...". Returns the payload per ECU.
std::map<std::uint32_t, std::vector<std::uint8_t>> collect_service09(
    std::span<const EcuMessage> messages, std::uint8_t pid, bool can) {
    std::map<std::uint32_t, std::vector<std::uint8_t>> payload;
    if (can) {
        for (const auto& m : messages) {
            if (m.data.size() > 3 && m.data[0] == 0x49 && m.data[1] == pid) {
                auto& out = payload[m.ecu];
                out.insert(out.end(), m.data.begin() + 3, m.data.end());
            }
        }
        return payload;
    }
    std::map<std::uint32_t, std::map<std::uint8_t, std::vector<std::uint8_t>>> parts;
    for (const auto& m : messages) {
        if (m.data.size() > 3 && m.data[0] == 0x49 && m.data[1] == pid) {
            parts[m.ecu][m.data[2]].assign(m.data.begin() + 3, m.data.end());
        }
    }
    for (auto& [ecu, seqs] : parts) {
        auto& out = payload[ecu];
        for (auto& [seq, bytes] : seqs) {
            out.insert(out.end(), bytes.begin(), bytes.end());
        }
    }
    return payload;
}

std::string printable(std::span<const std::uint8_t> bytes) {
    std::string s;
    for (const auto b : bytes) {
        if (b >= 0x20 && b < 0x7F) {
            s.push_back(static_cast<char>(b));
        }
    }
    const auto end = s.find_last_not_of(' ');
    s.resize(end == std::string::npos ? 0 : end + 1);
    const auto begin = s.find_first_not_of(' ');
    return begin == std::string::npos ? std::string{} : s.substr(begin);
}

// Appends the codes of one positive DTC answer. CAN answers carry a count
// byte after the service byte; K-line/J1850 answers are padded with 00 00.
Status decode_dtc_message(const EcuMessage& m, DtcKind kind, bool can, std::vector<EcuDtc>& out) {
    std::size_t first = 1;
    std::size_t end = m.data.size();
    if (can) {
        if (m.data.size() < 2) {
            return make_error(ErrorCode::UnexpectedResponse, "DTC answer without count");
        }
        first = 2;
        end = std::min(m.data.size(), first + (static_cast<std::size_t>(m.data[1]) * 2));
    }
    if ((end - first) % 2 != 0) {
        return make_error(ErrorCode::UnexpectedResponse, "odd DTC byte count");
    }
    for (std::size_t i = first; i + 1 < end; i += 2) {
        if (auto code = dtc::Dtc::from_bytes(m.data[i], m.data[i + 1])) {
            out.push_back({.ecu = m.ecu, .code = *code, .kind = kind});
        }
    }
    return Ok{};
}

// Some ECUs repeat a code in several messages: keep each code once per ECU.
std::vector<EcuDtc> unique_per_ecu(const std::vector<EcuDtc>& dtcs) {
    std::vector<EcuDtc> unique;
    for (const auto& d : dtcs) {
        if (std::ranges::none_of(
                unique, [&](const EcuDtc& u) { return u.ecu == d.ecu && u.code == d.code; })) {
            unique.push_back(d);
        }
    }
    return unique;
}

}  // namespace

std::uint8_t service_for(DtcKind kind) noexcept {
    switch (kind) {
        case DtcKind::Stored:
            return 0x03;
        case DtcKind::Pending:
            return 0x07;
        case DtcKind::Permanent:
            return 0x0A;
    }
    return 0x03;
}

const char* kind_name_pt(DtcKind kind) noexcept {
    switch (kind) {
        case DtcKind::Stored:
            return "Armazenado";
        case DtcKind::Pending:
            return "Pendente";
        case DtcKind::Permanent:
            return "Permanente";
    }
    return "";
}

Result<std::vector<EcuDtc>> decode_dtcs(std::span<const EcuMessage> messages, DtcKind kind,
                                        bool can) {
    const auto service = service_for(kind);
    const auto positive = static_cast<std::uint8_t>(service + 0x40U);
    std::vector<EcuDtc> out;
    bool any_positive = false;
    bool any_negative = false;
    for (const auto& m : messages) {
        if (m.data.size() >= 2 && m.data[0] == kNegativeResponse && m.data[1] == service) {
            any_negative = true;
            continue;
        }
        if (m.data.empty() || m.data[0] != positive) {
            continue;
        }
        any_positive = true;
        if (auto s = decode_dtc_message(m, kind, can, out); !s) {
            return std::move(s).error();
        }
    }
    if (!any_positive && any_negative) {
        return make_error(ErrorCode::NegativeResponse, "ECU refused the DTC request");
    }
    if (!any_positive) {
        return make_error(ErrorCode::UnexpectedResponse, "no DTC answer");
    }
    return unique_per_ecu(out);
}

Result<std::vector<EcuDtc>> read_dtcs(elm327::Elm327& elm, DtcKind kind) {
    const std::array<std::uint8_t, 1> request{service_for(kind)};
    auto messages = elm.request(request);
    if (!messages) {
        if (messages.error().code == ErrorCode::NoData) {
            return std::vector<EcuDtc>{};
        }
        return std::move(messages).error();
    }
    return decode_dtcs(messages.value(), kind, elm327::is_can(elm.protocol()));
}

std::vector<MonitorStatus> decode_monitor_status(std::span<const EcuMessage> messages) {
    std::vector<MonitorStatus> out;
    for (const auto& m : messages) {
        if (m.data.size() >= 6 && m.data[0] == 0x41 && m.data[1] == 0x01) {
            out.push_back({.ecu = m.ecu,
                           .mil_on = (m.data[2] & 0x80U) != 0,
                           .dtc_count = static_cast<std::uint8_t>(m.data[2] & 0x7FU)});
        }
    }
    return out;
}

Result<std::vector<MonitorStatus>> read_monitor_status(elm327::Elm327& elm) {
    constexpr std::array<std::uint8_t, 2> kRequest{0x01, 0x01};
    auto messages = elm.request(kRequest);
    if (!messages) {
        return std::move(messages).error();
    }
    auto status = decode_monitor_status(messages.value());
    if (status.empty()) {
        return make_error(ErrorCode::UnexpectedResponse, "no answer to 01 01");
    }
    return status;
}

void decode_supported_pids(std::span<const EcuMessage> messages, std::uint8_t base,
                           std::vector<SupportedPids>& out, std::vector<std::uint32_t>& continues) {
    for (const auto& m : messages) {
        if (m.data.size() < 6 || m.data[0] != 0x41 || m.data[1] != base) {
            continue;
        }
        auto it = std::ranges::find(out, m.ecu, &SupportedPids::ecu);
        if (it == out.end()) {
            out.push_back({.ecu = m.ecu, .pids = {}});
            it = std::prev(out.end());
        }
        const std::uint32_t mask = (static_cast<std::uint32_t>(m.data[2]) << 24U) |
                                   (static_cast<std::uint32_t>(m.data[3]) << 16U) |
                                   (static_cast<std::uint32_t>(m.data[4]) << 8U) | m.data[5];
        for (unsigned bit = 0; bit < 32; ++bit) {
            if ((mask & (0x80000000U >> bit)) == 0) {
                continue;
            }
            const auto pid = static_cast<std::uint8_t>(base + bit + 1U);
            if (bit == 31) {
                if (std::ranges::find(continues, m.ecu) == continues.end()) {
                    continues.push_back(m.ecu);
                }
            } else if (std::ranges::find(it->pids, pid) == it->pids.end()) {
                it->pids.push_back(pid);
            }
        }
        std::ranges::sort(it->pids);
    }
}

Result<std::vector<SupportedPids>> read_supported_pids(elm327::Elm327& elm) {
    std::vector<SupportedPids> out;
    for (unsigned base = 0; base <= 0xE0; base += 0x20) {
        const std::array<std::uint8_t, 2> request{0x01, static_cast<std::uint8_t>(base)};
        auto messages = elm.request(request);
        if (!messages) {
            if (base == 0 || is_fatal(messages.error())) {
                return std::move(messages).error();
            }
            break;
        }
        std::vector<std::uint32_t> continues;
        decode_supported_pids(messages.value(), static_cast<std::uint8_t>(base), out, continues);
        if (continues.empty()) {
            break;
        }
    }
    if (out.empty()) {
        return make_error(ErrorCode::UnexpectedResponse, "no answer to 01 00");
    }
    return out;
}

std::span<const PidDefinition> pid_definitions() noexcept { return kPids; }

const PidDefinition* find_pid(std::uint8_t pid) noexcept {
    // A loop rather than std::ranges::find: std::array iterators are pointers
    // in libstdc++/libc++ but classes in MSVC, so `auto*` breaks one of them.
    for (const auto& def : kPids) {
        if (def.pid == pid) {
            return &def;
        }
    }
    return nullptr;
}

std::vector<PidReading> decode_pid(std::span<const EcuMessage> messages, std::uint8_t pid) {
    std::vector<PidReading> out;
    const PidDefinition* def = find_pid(pid);
    for (const auto& m : messages) {
        if (m.data.size() < 3 || m.data[0] != 0x41 || m.data[1] != pid) {
            continue;
        }
        PidReading r{.ecu = m.ecu,
                     .pid = pid,
                     .raw = std::vector<std::uint8_t>(m.data.begin() + 2, m.data.end()),
                     .value = std::nullopt};
        if (def != nullptr && r.raw.size() >= def->length) {
            r.value = def->decode(r.raw);
        }
        out.push_back(std::move(r));
    }
    return out;
}

Result<std::vector<PidReading>> read_pid(elm327::Elm327& elm, std::uint8_t pid) {
    const std::array<std::uint8_t, 2> request{0x01, pid};
    auto messages = elm.request(request);
    if (!messages) {
        return std::move(messages).error();
    }
    auto readings = decode_pid(messages.value(), pid);
    if (readings.empty()) {
        return make_error(ErrorCode::UnexpectedResponse, "no answer for this PID");
    }
    return readings;
}

std::vector<FreezeFrameReading> decode_freeze_frame(std::span<const EcuMessage> messages,
                                                    std::uint8_t pid, std::uint8_t frame_number) {
    std::vector<FreezeFrameReading> out;
    const PidDefinition* def = find_pid(pid);
    for (const auto& m : messages) {
        // SAE J1979 service 02: request "02 <PID> <frame>", answer
        // "42 <PID> <frame> <data...>" (the PID comes before the frame).
        if (m.data.size() < 4 || m.data[0] != 0x42 || m.data[1] != pid ||
            m.data[2] != frame_number) {
            continue;
        }
        FreezeFrameReading reading{
            .ecu = m.ecu,
            .frame_number = frame_number,
            .pid = pid,
            .raw = std::vector<std::uint8_t>(m.data.begin() + 3, m.data.end()),
            .value = std::nullopt};
        if (def != nullptr && reading.raw.size() >= def->length) {
            reading.value = def->decode(reading.raw);
        }
        out.push_back(std::move(reading));
    }
    return out;
}

Result<std::vector<FreezeFrameReading>> read_freeze_frame(elm327::Elm327& elm, std::uint8_t pid,
                                                          std::uint8_t frame_number) {
    const std::array<std::uint8_t, 3> request{0x02, pid, frame_number};
    auto messages = elm.request(request);
    if (!messages) {
        return std::move(messages).error();
    }
    auto readings = decode_freeze_frame(messages.value(), pid, frame_number);
    if (!readings.empty()) {
        return readings;
    }
    const bool rejected = std::ranges::any_of(messages.value(), [](const EcuMessage& message) {
        return message.data.size() >= 3 && message.data[0] == kNegativeResponse &&
               message.data[1] == 0x02;
    });
    if (rejected) {
        return make_error(ErrorCode::NegativeResponse, "ECU refused the freeze-frame request");
    }
    return make_error(ErrorCode::UnexpectedResponse, "no answer for freeze-frame PID");
}

std::vector<EcuText> decode_vin(std::span<const EcuMessage> messages, bool can) {
    std::vector<EcuText> out;
    for (auto& [ecu, bytes] : collect_service09(messages, 0x02, can)) {
        std::string chars;
        for (const auto b : bytes) {
            if (b != 0x00) {
                chars.push_back(static_cast<char>(b));
            }
        }
        if (chars.size() > 17) {
            chars = chars.substr(chars.size() - 17);
        }
        if (vehicle::is_valid_vin(chars)) {
            out.push_back({.ecu = ecu, .text = chars, .raw = bytes});
        }
    }
    return out;
}

std::vector<EcuText> decode_text_items(std::span<const EcuMessage> messages, std::uint8_t pid,
                                       std::size_t item_size, bool can) {
    std::vector<EcuText> out;
    if (item_size == 0) {
        return out;
    }
    for (auto& [ecu, bytes] : collect_service09(messages, pid, can)) {
        for (std::size_t i = 0; i + item_size <= bytes.size(); i += item_size) {
            const auto item = std::span<const std::uint8_t>(bytes).subspan(i, item_size);
            auto text = printable(item);
            if (!text.empty()) {
                out.push_back({.ecu = ecu,
                               .text = std::move(text),
                               .raw = std::vector<std::uint8_t>(item.begin(), item.end())});
            }
        }
    }
    return out;
}

Result<VehicleInfo> read_vehicle_info(elm327::Elm327& elm) {
    VehicleInfo info;
    const bool can = elm327::is_can(elm.protocol());
    struct Item {
        std::uint8_t pid;
        std::size_t size;
        std::vector<EcuText>* target;
    };
    const std::array<Item, 3> items{{{.pid = 0x02, .size = 0, .target = &info.vin},
                                     {.pid = 0x04, .size = 16, .target = &info.calibration_ids},
                                     {.pid = 0x0A, .size = 20, .target = &info.ecu_names}}};
    for (const auto& item : items) {
        const std::array<std::uint8_t, 2> request{0x09, item.pid};
        auto messages = elm.request(request);
        if (!messages) {
            if (is_fatal(messages.error())) {
                return std::move(messages).error();
            }
            continue;  // not supported by this vehicle
        }
        *item.target = item.pid == 0x02
                           ? decode_vin(messages.value(), can)
                           : decode_text_items(messages.value(), item.pid, item.size, can);
    }
    return info;
}

}  // namespace capo::obd
