#include "capo/diag/scan.hpp"

#include <algorithm>
#include <array>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <string>

namespace capo::diag {
namespace {

bool is_fatal(const Error& e) {
    return e.code == ErrorCode::Disconnected || e.code == ErrorCode::NotOpen;
}

std::string warning(std::string_view step, const Error& e) {
    std::string w(step);
    w += ": ";
    w += to_string(e.code);
    if (!e.detail.empty()) {
        w += " (" + e.detail + ")";
    }
    return w;
}

// Length of the well-formed UTF-8 sequence starting at s[i] (Unicode 15,
// table 3-7: no overlong forms, surrogates or code points above U+10FFFF).
// When ill-formed, returns 0 and sets `skip` to the maximal subpart to replace
// with a single U+FFFD (Unicode 3.9, "substitution of maximal subparts").
std::size_t utf8_sequence(std::string_view s, std::size_t i, std::size_t& skip) {
    const auto lead = static_cast<unsigned char>(s[i]);
    std::size_t need = 0;
    unsigned char lo = 0x80;
    unsigned char hi = 0xBF;
    if (lead >= 0xC2 && lead <= 0xDF) {
        need = 1;
    } else if (lead >= 0xE0 && lead <= 0xEF) {
        need = 2;
        lo = lead == 0xE0 ? 0xA0 : 0x80;
        hi = lead == 0xED ? 0x9F : 0xBF;
    } else if (lead >= 0xF0 && lead <= 0xF4) {
        need = 3;
        lo = lead == 0xF0 ? 0x90 : 0x80;
        hi = lead == 0xF4 ? 0x8F : 0xBF;
    } else {
        skip = 1;  // stray continuation byte, C0/C1, F5..FF
        return 0;
    }
    for (std::size_t j = 1; j <= need; ++j) {
        if (i + j >= s.size()) {
            skip = j;
            return 0;
        }
        const auto b = static_cast<unsigned char>(s[i + j]);
        if (b < (j == 1 ? lo : 0x80) || b > (j == 1 ? hi : 0xBF)) {
            skip = j;
            return 0;
        }
    }
    return need + 1;
}

// Text from the adapter (identity, status lines) is untrusted: invalid UTF-8
// becomes U+FFFD so the document stays valid JSON for the data library.
void json_string(std::string& out, std::string_view s) {
    out.push_back('"');
    for (std::size_t i = 0; i < s.size(); ++i) {
        const char c = s[i];
        if (static_cast<unsigned char>(c) >= 0x80) {
            std::size_t skip = 0;
            if (const auto len = utf8_sequence(s, i, skip); len != 0) {
                out.append(s.substr(i, len));
                i += len - 1;
            } else {
                out += "\\ufffd";
                i += skip - 1;
            }
            continue;
        }
        switch (c) {
            case '"':
                out += "\\\"";
                break;
            case '\\':
                out += "\\\\";
                break;
            case '\n':
                out += "\\n";
                break;
            case '\r':
                out += "\\r";
                break;
            case '\t':
                out += "\\t";
                break;
            default:
                if (static_cast<unsigned char>(c) < 0x20) {
                    std::array<char, 8> buf{};
                    // NOLINTNEXTLINE(cppcoreguidelines-pro-type-vararg,hicpp-vararg)
                    std::snprintf(buf.data(), buf.size(), "\\u%04x",
                                  static_cast<unsigned>(static_cast<unsigned char>(c)));
                    out += buf.data();
                } else {
                    out.push_back(c);
                }
        }
    }
    out.push_back('"');
}

void json_number(std::string& out, double v) {
    if (!std::isfinite(v)) {
        out += "null";
        return;
    }
    std::array<char, 32> buf{};
    // NOLINTNEXTLINE(cppcoreguidelines-pro-type-vararg,hicpp-vararg)
    std::snprintf(buf.data(), buf.size(), "%.6g", v);
    out += buf.data();
}

void key(std::string& out, std::string_view k) {
    json_string(out, k);
    out.push_back(':');
}

const char* kind_key(obd::DtcKind k) {
    switch (k) {
        case obd::DtcKind::Stored:
            return "stored";
        case obd::DtcKind::Pending:
            return "pending";
        case obd::DtcKind::Permanent:
            return "permanent";
    }
    return "stored";
}

void reading_json(std::string& out, const Reading& r) {
    out += '{';
    key(out, "ecu");
    json_string(out, r.ecu);
    out += ',';
    key(out, "service");
    out += std::to_string(r.service);
    out += ',';
    key(out, "pid");
    out += std::to_string(r.pid);
    out += ',';
    key(out, "name");
    json_string(out, r.name);
    out += ',';
    key(out, "unit");
    json_string(out, r.unit);
    out += ',';
    key(out, "value");
    if (r.value) {
        json_number(out, *r.value);
    } else {
        out += "null";
    }
    out += ',';
    key(out, "raw_hex");
    json_string(out, r.raw_hex);
    out += '}';
}

}  // namespace

std::string to_hex(std::span<const std::uint8_t> bytes) {
    constexpr std::string_view kDigits = "0123456789ABCDEF";
    std::string s;
    s.reserve(bytes.size() * 3);
    for (const auto b : bytes) {
        if (!s.empty()) {
            s.push_back(' ');
        }
        s.push_back(kDigits[b >> 4U]);
        s.push_back(kDigits[b & 0x0FU]);
    }
    return s;
}

std::string utc_now_iso8601() {
    const auto now = std::chrono::floor<std::chrono::seconds>(std::chrono::system_clock::now());
    const auto days = std::chrono::floor<std::chrono::days>(now);
    const std::chrono::year_month_day ymd{days};
    const std::chrono::hh_mm_ss hms{now - days};
    std::array<char, 32> buf{};
    // NOLINTNEXTLINE(cppcoreguidelines-pro-type-vararg,hicpp-vararg)
    std::snprintf(buf.data(), buf.size(), "%04d-%02u-%02uT%02d:%02d:%02dZ",
                  static_cast<int>(ymd.year()), static_cast<unsigned>(ymd.month()),
                  static_cast<unsigned>(ymd.day()), static_cast<int>(hms.hours().count()),
                  static_cast<int>(hms.minutes().count()), static_cast<int>(hms.seconds().count()));
    return buf.data();
}

int current_year() {
    const auto days = std::chrono::floor<std::chrono::days>(std::chrono::system_clock::now());
    return static_cast<int>(std::chrono::year_month_day{days}.year());
}

std::vector<Reading> to_readings(const std::vector<obd::PidReading>& readings,
                                 elm327::Protocol protocol) {
    std::vector<Reading> out;
    out.reserve(readings.size());
    for (const auto& r : readings) {
        Reading row;
        row.ecu = elm327::format_ecu(r.ecu, protocol);
        row.pid = r.pid;
        if (const auto* def = obd::find_pid(r.pid)) {
            row.name = std::string(def->name_pt);
            row.unit = std::string(def->unit);
        }
        row.value = r.value;
        row.raw_hex = to_hex(r.raw);
        out.push_back(std::move(row));
    }
    return out;
}

Result<ScanReport> run_scan(elm327::Elm327& elm, const elm327::AdapterInfo& adapter,
                            const Progress& progress) {
    auto step = [&](std::string_view s) {
        if (progress) {
            progress(s);
        }
    };
    ScanReport report;
    report.started_at = utc_now_iso8601();
    report.transport = elm.transport_description();
    report.adapter_identity = adapter.identity;
    report.adapter_description = adapter.description;
    report.battery_voltage = adapter.battery_voltage;

    if (!elm.vehicle_connected()) {
        step("Conectando ao veículo");
        auto p = elm.connect_vehicle();
        if (!p) {
            return std::move(p).error();
        }
    }
    const auto protocol = elm.protocol();
    report.protocol = elm327::protocol_name(protocol);
    auto ecu = [&](std::uint32_t id) { return elm327::format_ecu(id, protocol); };

    step("Lendo identificação do veículo");
    auto info = obd::read_vehicle_info(elm);
    if (!info) {
        return std::move(info).error();
    }
    for (const auto& v : info.value().vin) {
        report.ecu_info.push_back({ecu(v.ecu), "vin", v.text, to_hex(v.raw)});
        if (!report.vin) {
            report.vin = v.text;
        }
    }
    for (const auto& c : info.value().calibration_ids) {
        report.ecu_info.push_back({ecu(c.ecu), "calibration_id", c.text, to_hex(c.raw)});
    }
    for (const auto& n : info.value().ecu_names) {
        report.ecu_info.push_back({ecu(n.ecu), "ecu_name", n.text, to_hex(n.raw)});
    }
    if (report.vin) {
        report.vin_info = vehicle::decode_vin(*report.vin, current_year());
    }

    step("Lendo status da luz de injeção (MIL)");
    if (auto status = obd::read_monitor_status(elm); status) {
        bool mil = false;
        for (const auto& s : status.value()) {
            mil = mil || s.mil_on;
            report.dtc_count_reported += s.dtc_count;
        }
        report.mil_on = mil;
    } else if (is_fatal(status.error())) {
        return std::move(status).error();
    } else {
        report.warnings.push_back(warning("status MIL (01 01)", status.error()));
    }

    for (const auto kind : {obd::DtcKind::Stored, obd::DtcKind::Pending, obd::DtcKind::Permanent}) {
        step(std::string("Lendo códigos de falha: ") + obd::kind_name_pt(kind));
        auto dtcs = obd::read_dtcs(elm, kind);
        if (!dtcs) {
            if (is_fatal(dtcs.error())) {
                return std::move(dtcs).error();
            }
            report.warnings.push_back(
                warning(std::string("DTC ") + obd::kind_name_pt(kind), dtcs.error()));
            continue;
        }
        for (const auto& d : dtcs.value()) {
            DtcEntry e{.ecu = ecu(d.ecu),
                       .code = d.code.to_string(),
                       .kind = kind,
                       .origin = dtc::origin(d.code),
                       .description = std::nullopt};
            if (const auto text = dtc::describe(d.code)) {
                e.description = std::string(*text);
            }
            report.dtcs.push_back(std::move(e));
        }
    }

    step("Lendo PIDs suportados");
    auto supported = obd::read_supported_pids(elm);
    if (!supported) {
        if (is_fatal(supported.error())) {
            return std::move(supported).error();
        }
        report.warnings.push_back(warning("PIDs suportados", supported.error()));
    } else {
        std::vector<std::uint8_t> wanted;
        for (const auto& s : supported.value()) {
            std::string list;
            for (const auto pid : s.pids) {
                if (!list.empty()) {
                    list += ' ';
                }
                list += to_hex(std::span(&pid, 1));
                if (obd::find_pid(pid) != nullptr &&
                    std::ranges::find(wanted, pid) == wanted.end()) {
                    wanted.push_back(pid);
                }
            }
            report.ecu_info.push_back({ecu(s.ecu), "supported_pids_01", list, {}});
        }
        std::ranges::sort(wanted);
        step("Lendo dados atuais dos sensores");
        for (const auto pid : wanted) {
            auto r = obd::read_pid(elm, pid);
            if (!r) {
                if (is_fatal(r.error())) {
                    return std::move(r).error();
                }
                report.warnings.push_back(warning("PID " + to_hex(std::span(&pid, 1)), r.error()));
                continue;
            }
            auto rows = to_readings(r.value(), protocol);
            report.readings.insert(report.readings.end(), rows.begin(), rows.end());
        }
    }
    report.finished_at = utc_now_iso8601();
    return report;
}

std::string to_json(const std::vector<Reading>& readings) {
    std::string out = "[";
    for (std::size_t i = 0; i < readings.size(); ++i) {
        if (i != 0) {
            out += ',';
        }
        reading_json(out, readings[i]);
    }
    out += ']';
    return out;
}

std::string to_json(const ScanReport& r) {
    std::string out = "{";
    auto field = [&](std::string_view k, std::string_view v) {
        key(out, k);
        json_string(out, v);
        out += ',';
    };
    field("started_at", r.started_at);
    field("finished_at", r.finished_at);
    field("transport", r.transport);
    field("adapter_identity", r.adapter_identity);
    field("adapter_description", r.adapter_description);
    key(out, "battery_voltage");
    if (r.battery_voltage) {
        json_number(out, *r.battery_voltage);
    } else {
        out += "null";
    }
    out += ',';
    field("protocol", r.protocol);
    key(out, "vin");
    if (r.vin) {
        json_string(out, *r.vin);
    } else {
        out += "null";
    }
    out += ',';
    key(out, "vin_info");
    if (r.vin_info) {
        out += '{';
        field("wmi", r.vin_info->wmi);
        field("manufacturer", r.vin_info->manufacturer);
        field("country", r.vin_info->country);
        key(out, "model_year");
        out += r.vin_info->model_year ? std::to_string(*r.vin_info->model_year) : "null";
        out += ',';
        key(out, "model_year_alternative");
        out += r.vin_info->model_year_alternative
                   ? std::to_string(*r.vin_info->model_year_alternative)
                   : "null";
        out += '}';
    } else {
        out += "null";
    }
    out += ',';
    key(out, "mil_on");
    out += r.mil_on ? (*r.mil_on ? "true" : "false") : "null";
    out += ',';
    key(out, "dtc_count_reported");
    out += std::to_string(r.dtc_count_reported);
    out += ',';
    key(out, "dtcs");
    out += '[';
    for (std::size_t i = 0; i < r.dtcs.size(); ++i) {
        const auto& d = r.dtcs[i];
        if (i != 0) {
            out += ',';
        }
        out += '{';
        field("ecu", d.ecu);
        field("code", d.code);
        field("kind", kind_key(d.kind));
        field("origin", d.origin == dtc::CodeOrigin::Generic ? "generic" : "manufacturer");
        key(out, "description");
        if (d.description) {
            json_string(out, *d.description);
        } else {
            out += "null";
        }
        out += '}';
    }
    out += "],";
    key(out, "readings");
    out += to_json(r.readings);
    out += ',';
    key(out, "ecu_info");
    out += '[';
    for (std::size_t i = 0; i < r.ecu_info.size(); ++i) {
        const auto& e = r.ecu_info[i];
        if (i != 0) {
            out += ',';
        }
        out += '{';
        field("ecu", e.ecu);
        field("key", e.key);
        field("value", e.value);
        key(out, "raw_hex");
        json_string(out, e.raw_hex);
        out += '}';
    }
    out += "],";
    key(out, "warnings");
    out += '[';
    for (std::size_t i = 0; i < r.warnings.size(); ++i) {
        if (i != 0) {
            out += ',';
        }
        json_string(out, r.warnings[i]);
    }
    out += "]}";
    return out;
}

}  // namespace capo::diag
