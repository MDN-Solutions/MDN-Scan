#include "capo/obd/obd.hpp"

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
    {0x04, 1, "Carga calculada do motor", "%", [](auto d) { return a(d) * 100.0 / 255.0; }},
    {0x05, 1, "Temperatura do líquido de arrefecimento", "°C", [](auto d) { return a(d) - 40.0; }},
    {0x06, 1, "Correção de combustível curto prazo (banco 1)", "%",
     [](auto d) { return a(d) * 100.0 / 128.0 - 100.0; }},
    {0x07, 1, "Correção de combustível longo prazo (banco 1)", "%",
     [](auto d) { return a(d) * 100.0 / 128.0 - 100.0; }},
    {0x08, 1, "Correção de combustível curto prazo (banco 2)", "%",
     [](auto d) { return a(d) * 100.0 / 128.0 - 100.0; }},
    {0x09, 1, "Correção de combustível longo prazo (banco 2)", "%",
     [](auto d) { return a(d) * 100.0 / 128.0 - 100.0; }},
    {0x0A, 1, "Pressão de combustível", "kPa", [](auto d) { return a(d) * 3.0; }},
    {0x0B, 1, "Pressão absoluta do coletor (MAP)", "kPa", [](auto d) { return a(d); }},
    {0x0C, 2, "Rotação do motor", "rpm", [](auto d) { return word(d) / 4.0; }},
    {0x0D, 1, "Velocidade do veículo", "km/h", [](auto d) { return a(d); }},
    {0x0E, 1, "Avanço de ignição", "°", [](auto d) { return a(d) / 2.0 - 64.0; }},
    {0x0F, 1, "Temperatura do ar de admissão", "°C", [](auto d) { return a(d) - 40.0; }},
    {0x10, 2, "Fluxo de ar (MAF)", "g/s", [](auto d) { return word(d) / 100.0; }},
    {0x11, 1, "Posição da borboleta", "%", [](auto d) { return a(d) * 100.0 / 255.0; }},
    {0x14, 2, "Sonda lambda B1S1 (tensão)", "V", [](auto d) { return a(d) / 200.0; }},
    {0x15, 2, "Sonda lambda B1S2 (tensão)", "V", [](auto d) { return a(d) / 200.0; }},
    {0x16, 2, "Sonda lambda B1S3 (tensão)", "V", [](auto d) { return a(d) / 200.0; }},
    {0x17, 2, "Sonda lambda B1S4 (tensão)", "V", [](auto d) { return a(d) / 200.0; }},
    {0x18, 2, "Sonda lambda B2S1 (tensão)", "V", [](auto d) { return a(d) / 200.0; }},
    {0x19, 2, "Sonda lambda B2S2 (tensão)", "V", [](auto d) { return a(d) / 200.0; }},
    {0x1F, 2, "Tempo desde a partida", "s", [](auto d) { return word(d); }},
    {0x21, 2, "Distância percorrida com a MIL acesa", "km", [](auto d) { return word(d); }},
    {0x22, 2, "Pressão do rail (relativa ao vácuo)", "kPa", [](auto d) { return word(d) * 0.079; }},
    {0x23, 2, "Pressão do rail de combustível", "kPa", [](auto d) { return word(d) * 10.0; }},
    {0x2C, 1, "EGR comandada", "%", [](auto d) { return a(d) * 100.0 / 255.0; }},
    {0x2E, 1, "Purga do canister comandada", "%", [](auto d) { return a(d) * 100.0 / 255.0; }},
    {0x2F, 1, "Nível de combustível", "%", [](auto d) { return a(d) * 100.0 / 255.0; }},
    {0x30, 1, "Aquecimentos desde a limpeza dos códigos", "", [](auto d) { return a(d); }},
    {0x31, 2, "Distância desde a limpeza dos códigos", "km", [](auto d) { return word(d); }},
    {0x33, 1, "Pressão barométrica", "kPa", [](auto d) { return a(d); }},
    {0x3C, 2, "Temperatura do catalisador B1S1", "°C",
     [](auto d) { return word(d) / 10.0 - 40.0; }},
    {0x3D, 2, "Temperatura do catalisador B2S1", "°C",
     [](auto d) { return word(d) / 10.0 - 40.0; }},
    {0x42, 2, "Tensão do módulo de controle", "V", [](auto d) { return word(d) / 1000.0; }},
    {0x43, 2, "Carga absoluta", "%", [](auto d) { return word(d) * 100.0 / 255.0; }},
    {0x44, 2, "Lambda comandada", "λ", [](auto d) { return word(d) * 2.0 / 65536.0; }},
    {0x45, 1, "Posição relativa da borboleta", "%", [](auto d) { return a(d) * 100.0 / 255.0; }},
    {0x46, 1, "Temperatura ambiente", "°C", [](auto d) { return a(d) - 40.0; }},
    {0x49, 1, "Posição do pedal do acelerador D", "%", [](auto d) { return a(d) * 100.0 / 255.0; }},
    {0x4C, 1, "Atuador da borboleta comandado", "%", [](auto d) { return a(d) * 100.0 / 255.0; }},
    {0x4D, 2, "Tempo com a MIL acesa", "min", [](auto d) { return word(d); }},
    {0x4E, 2, "Tempo desde a limpeza dos códigos", "min", [](auto d) { return word(d); }},
    {0x5C, 1, "Temperatura do óleo do motor", "°C", [](auto d) { return a(d) - 40.0; }},
    {0x5E, 2, "Consumo de combustível do motor", "L/h", [](auto d) { return word(d) / 20.0; }},
    {0xA6, 4, "Odômetro (informado pela ECU)", "km",
     [](auto d) {
         const auto v = (static_cast<std::uint32_t>(d[0]) << 24U) |
                        (static_cast<std::uint32_t>(d[1]) << 16U) |
                        (static_cast<std::uint32_t>(d[2]) << 8U) | d[3];
         return static_cast<double>(v) / 10.0;
     }},
}};

bool vin_char(char c) {
    return (c >= '0' && c <= '9') || (c >= 'A' && c <= 'Z' && c != 'I' && c != 'O' && c != 'Q');
}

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
        std::size_t first = 1;
        std::size_t end = m.data.size();
        if (can) {
            if (m.data.size() < 2) {
                return make_error(ErrorCode::UnexpectedResponse, "DTC answer without count");
            }
            first = 2;
            end = std::min(m.data.size(), first + static_cast<std::size_t>(m.data[1]) * 2);
        }
        if ((end - first) % 2 != 0) {
            return make_error(ErrorCode::UnexpectedResponse, "odd DTC byte count");
        }
        for (std::size_t i = first; i + 1 < end; i += 2) {
            if (auto code = dtc::Dtc::from_bytes(m.data[i], m.data[i + 1])) {
                out.push_back({.ecu = m.ecu, .code = *code, .kind = kind});
            }
        }
    }
    if (!any_positive && any_negative) {
        return make_error(ErrorCode::NegativeResponse, "ECU refused the DTC request");
    }
    if (!any_positive) {
        return make_error(ErrorCode::UnexpectedResponse, "no DTC answer");
    }
    // Some ECUs repeat a code in several messages: keep each code once per ECU.
    std::vector<EcuDtc> unique;
    for (const auto& d : out) {
        if (std::ranges::none_of(
                unique, [&](const EcuDtc& u) { return u.ecu == d.ecu && u.code == d.code; })) {
            unique.push_back(d);
        }
    }
    return unique;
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
    const auto* it = std::ranges::find(kPids, pid, &PidDefinition::pid);
    return it == kPids.end() ? nullptr : &*it;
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
        if (chars.size() == 17 && std::ranges::all_of(chars, vin_char)) {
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
            const std::span<const std::uint8_t> item(bytes.data() + i, item_size);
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
