#include "capo/diag/scan.hpp"

#include <algorithm>
#include <array>
#include <charconv>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <string>

namespace capo::diag {

bool is_fatal(const Error& e) {
    return e.code == ErrorCode::Disconnected || e.code == ErrorCode::NotOpen;
}

std::string step_warning(std::string_view step, const Error& e) {
    std::string w(step);
    w += ": ";
    w += to_string(e.code);
    if (!e.detail.empty()) {
        w += " (" + e.detail + ")";
    }
    return w;
}

namespace {

std::string warning(std::string_view step, const Error& e) { return step_warning(step, e); }

// Length of the well-formed UTF-8 sequence starting at s[i] (Unicode 15,
// table 3-7: no overlong forms, surrogates or code points above U+10FFFF).
// When ill-formed, returns 0 and sets `skip` to the maximal subpart to replace
// with a single U+FFFD (Unicode 3.9, "substitution of maximal subparts").
std::size_t utf8_sequence(std::string_view s, std::size_t i, std::size_t& skip) {
    const unsigned lead = static_cast<unsigned char>(s[i]);
    std::size_t need = 0;
    unsigned lo = 0x80U;
    unsigned hi = 0xBFU;
    if (lead >= 0xC2 && lead <= 0xDF) {
        need = 1;
    } else if (lead >= 0xE0 && lead <= 0xEF) {
        need = 2;
        lo = lead == 0xE0 ? 0xA0U : 0x80U;
        hi = lead == 0xED ? 0x9FU : 0xBFU;
    } else if (lead >= 0xF0 && lead <= 0xF4) {
        need = 3;
        lo = lead == 0xF0 ? 0x90U : 0x80U;
        hi = lead == 0xF4 ? 0x8FU : 0xBFU;
    } else {
        skip = 1;  // stray continuation byte, C0/C1, F5..FF
        return 0;
    }
    for (std::size_t j = 1; j <= need; ++j) {
        if (i + j >= s.size()) {
            skip = j;
            return 0;
        }
        const unsigned b = static_cast<unsigned char>(s[i + j]);
        if (b < (j == 1 ? lo : 0x80U) || b > (j == 1 ? hi : 0xBFU)) {
            skip = j;
            return 0;
        }
    }
    return need + 1;
}

// One ASCII character, escaped as JSON requires.
void json_ascii(std::string& out, char c) {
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
            if (const auto u = static_cast<unsigned char>(c); u < 0x20) {
                constexpr std::string_view kDigits = "0123456789abcdef";
                out += "\\u00";
                out.push_back(kDigits[u >> 4U]);
                out.push_back(kDigits[u & 0x0FU]);
            } else {
                out.push_back(c);
            }
    }
}

// Text from the adapter (identity, status lines) is untrusted: invalid UTF-8
// becomes U+FFFD so the document stays valid JSON for the data library.
void json_string(std::string& out, std::string_view s) {
    out.push_back('"');
    std::string_view rest = s;
    while (!rest.empty()) {
        if (static_cast<unsigned char>(rest.front()) < 0x80) {
            json_ascii(out, rest.front());
            rest.remove_prefix(1);
            continue;
        }
        std::size_t skip = 0;
        if (const auto len = utf8_sequence(rest, 0, skip); len != 0) {
            out.append(rest.substr(0, len));
            rest.remove_prefix(len);
        } else {
            out += "\\ufffd";
            rest.remove_prefix(skip);
        }
    }
    out.push_back('"');
}

void json_number(std::string& out, double v) {
    if (!std::isfinite(v)) {
        out += "null";
        return;
    }
    // Shortest text that reads back as the same double (812.5, 12.6,
    // 123456.7): a fixed precision such as %.6g rounded the odometer
    // (PID 0xA6) to whole kilometres, so the value no longer matched its raw
    // bytes.
    std::array<char, 32> buf{};
    const auto [end, ec] = std::to_chars(buf.data(), buf.data() + buf.size(), v);
    if (ec != std::errc{}) {
        out += "null";
        return;
    }
    out.append(buf.data(), end);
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
    static_cast<void>(std::snprintf(
        buf.data(), buf.size(), "%04d-%02u-%02uT%02d:%02d:%02dZ", static_cast<int>(ymd.year()),
        static_cast<unsigned>(ymd.month()), static_cast<unsigned>(ymd.day()),
        static_cast<int>(hms.hours().count()), static_cast<int>(hms.minutes().count()),
        static_cast<int>(hms.seconds().count())));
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

namespace {

void notify(const Progress& progress, std::string_view step) {
    if (progress) {
        progress(step);
    }
}

// Service 09: VIN, calibration IDs and ECU names.
Status read_identification(elm327::Elm327& elm, ScanReport& report) {
    const auto protocol = elm.protocol();
    auto info = obd::read_vehicle_info(elm);
    if (!info) {
        return std::move(info).error();
    }
    for (const auto& v : info.value().vin) {
        report.ecu_info.push_back(
            {elm327::format_ecu(v.ecu, protocol), "vin", v.text, to_hex(v.raw)});
        if (!report.vin) {
            report.vin = v.text;
        }
    }
    for (const auto& c : info.value().calibration_ids) {
        report.ecu_info.push_back(
            {elm327::format_ecu(c.ecu, protocol), "calibration_id", c.text, to_hex(c.raw)});
    }
    for (const auto& n : info.value().ecu_names) {
        report.ecu_info.push_back(
            {elm327::format_ecu(n.ecu, protocol), "ecu_name", n.text, to_hex(n.raw)});
    }
    if (report.vin) {
        report.vin_info = vehicle::decode_vin(*report.vin, current_year());
    }
    return Ok{};
}

// 01 01: MIL and number of confirmed codes. Only a lost adapter is an error;
// anything else becomes a warning and the scan goes on.
Status read_mil_status(elm327::Elm327& elm, ScanReport& report) {
    auto status = obd::read_monitor_status(elm);
    if (!status) {
        if (is_fatal(status.error())) {
            return std::move(status).error();
        }
        report.warnings.push_back(warning("status MIL (01 01)", status.error()));
        return Ok{};
    }
    bool mil = false;
    for (const auto& s : status.value()) {
        mil = mil || s.mil_on;
        report.dtc_count_reported += s.dtc_count;
    }
    report.mil_on = mil;
    return Ok{};
}

Status read_dtcs_of_kind(elm327::Elm327& elm, obd::DtcKind kind, ScanReport& report) {
    auto dtcs = obd::read_dtcs(elm, kind);
    if (!dtcs) {
        if (is_fatal(dtcs.error())) {
            return std::move(dtcs).error();
        }
        report.warnings.push_back(
            warning(std::string("DTC ") + obd::kind_name_pt(kind), dtcs.error()));
        return Ok{};
    }
    for (const auto& d : dtcs.value()) {
        DtcEntry e{.ecu = elm327::format_ecu(d.ecu, elm.protocol()),
                   .code = d.code.to_string(),
                   .kind = kind,
                   .origin = dtc::origin(d.code),
                   .description = std::nullopt};
        if (const auto text = dtc::describe(d.code)) {
            e.description = std::string(*text);
        }
        report.dtcs.push_back(std::move(e));
    }
    return Ok{};
}

// Records the PIDs each ECU supports and returns, sorted and without
// duplicates, those this build knows how to decode.
std::vector<std::uint8_t> decodable_pids(const std::vector<obd::SupportedPids>& supported,
                                         elm327::Protocol protocol, ScanReport& report) {
    std::vector<std::uint8_t> wanted;
    for (const auto& s : supported) {
        std::string list;
        for (const auto pid : s.pids) {
            if (!list.empty()) {
                list += ' ';
            }
            list += to_hex(std::span(&pid, 1));
            if (obd::find_pid(pid) != nullptr && std::ranges::find(wanted, pid) == wanted.end()) {
                wanted.push_back(pid);
            }
        }
        report.ecu_info.push_back(
            {elm327::format_ecu(s.ecu, protocol), "supported_pids_01", list, {}});
    }
    std::ranges::sort(wanted);
    return wanted;
}

// Current values of every supported PID this build can decode.
Status read_sensor_data(elm327::Elm327& elm, ScanReport& report, const Progress& progress) {
    auto supported = obd::read_supported_pids(elm);
    if (!supported) {
        if (is_fatal(supported.error())) {
            return std::move(supported).error();
        }
        report.warnings.push_back(warning("PIDs suportados", supported.error()));
        return Ok{};
    }
    const auto wanted = decodable_pids(supported.value(), elm.protocol(), report);
    notify(progress, "Lendo dados atuais dos sensores");
    for (const auto pid : wanted) {
        auto r = obd::read_pid(elm, pid);
        if (!r) {
            if (is_fatal(r.error())) {
                return std::move(r).error();
            }
            report.warnings.push_back(warning("PID " + to_hex(std::span(&pid, 1)), r.error()));
            continue;
        }
        auto rows = to_readings(r.value(), elm.protocol());
        report.readings.insert(report.readings.end(), rows.begin(), rows.end());
    }
    return Ok{};
}

}  // namespace

Result<ScanReport> run_scan(elm327::Elm327& elm, const elm327::AdapterInfo& adapter,
                            const Progress& progress) {
    ScanReport report;
    report.started_at = utc_now_iso8601();
    report.transport = elm.transport_description();
    report.adapter_identity = adapter.identity;
    report.adapter_description = adapter.description;
    report.battery_voltage = adapter.battery_voltage;

    if (!elm.vehicle_connected()) {
        notify(progress, "Conectando ao veículo");
        auto p = elm.connect_vehicle();
        if (!p) {
            return std::move(p).error();
        }
    }
    report.protocol = elm327::protocol_name(elm.protocol());

    notify(progress, "Lendo identificação do veículo");
    if (auto s = read_identification(elm, report); !s) {
        return std::move(s).error();
    }
    notify(progress, "Lendo status da luz de injeção (MIL)");
    if (auto s = read_mil_status(elm, report); !s) {
        return std::move(s).error();
    }
    for (const auto kind : {obd::DtcKind::Stored, obd::DtcKind::Pending, obd::DtcKind::Permanent}) {
        notify(progress, std::string("Lendo códigos de falha: ") + obd::kind_name_pt(kind));
        if (auto s = read_dtcs_of_kind(elm, kind, report); !s) {
            return std::move(s).error();
        }
    }
    notify(progress, "Lendo PIDs suportados");
    if (auto s = read_sensor_data(elm, report, progress); !s) {
        return std::move(s).error();
    }
    report.finished_at = utc_now_iso8601();
    return report;
}

std::string json_quote(std::string_view s) {
    std::string out;
    json_string(out, s);
    return out;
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

namespace {

// "key":"value", (with the trailing comma).
void string_field(std::string& out, std::string_view k, std::string_view v) {
    key(out, k);
    json_string(out, v);
    out += ',';
}

void json_optional(std::string& out, const std::optional<std::string>& v) {
    if (v) {
        json_string(out, *v);
    } else {
        out += "null";
    }
}

void json_optional(std::string& out, const std::optional<double>& v) {
    if (v) {
        json_number(out, *v);
    } else {
        out += "null";
    }
}

void json_optional(std::string& out, const std::optional<int>& v) {
    out += v ? std::to_string(*v) : "null";
}

void json_optional(std::string& out, const std::optional<bool>& v) {
    if (!v) {
        out += "null";
    } else {
        out += *v ? "true" : "false";
    }
}

template <typename T, typename Write>
void json_array(std::string& out, const std::vector<T>& items, Write write) {
    out += '[';
    for (std::size_t i = 0; i < items.size(); ++i) {
        if (i != 0) {
            out += ',';
        }
        write(out, items[i]);
    }
    out += ']';
}

void vin_info_json(std::string& out, const std::optional<vehicle::VinInfo>& v) {
    if (!v) {
        out += "null";
        return;
    }
    out += '{';
    string_field(out, "wmi", v->wmi);
    string_field(out, "manufacturer", v->manufacturer);
    string_field(out, "country", v->country);
    key(out, "model_year");
    json_optional(out, v->model_year);
    out += ',';
    key(out, "model_year_alternative");
    json_optional(out, v->model_year_alternative);
    out += '}';
}

void dtc_json(std::string& out, const DtcEntry& d) {
    out += '{';
    string_field(out, "ecu", d.ecu);
    string_field(out, "code", d.code);
    string_field(out, "kind", kind_key(d.kind));
    string_field(out, "origin", d.origin == dtc::CodeOrigin::Generic ? "generic" : "manufacturer");
    key(out, "description");
    json_optional(out, d.description);
    out += '}';
}

void ecu_info_json(std::string& out, const EcuInfoItem& e) {
    out += '{';
    string_field(out, "ecu", e.ecu);
    string_field(out, "key", e.key);
    string_field(out, "value", e.value);
    key(out, "raw_hex");
    json_string(out, e.raw_hex);
    out += '}';
}

}  // namespace

std::string to_json(const ScanReport& r) {
    std::string out = "{";
    string_field(out, "started_at", r.started_at);
    string_field(out, "finished_at", r.finished_at);
    string_field(out, "transport", r.transport);
    string_field(out, "adapter_identity", r.adapter_identity);
    string_field(out, "adapter_description", r.adapter_description);
    key(out, "battery_voltage");
    json_optional(out, r.battery_voltage);
    out += ',';
    string_field(out, "protocol", r.protocol);
    key(out, "vin");
    json_optional(out, r.vin);
    out += ',';
    key(out, "vin_info");
    vin_info_json(out, r.vin_info);
    out += ',';
    key(out, "mil_on");
    json_optional(out, r.mil_on);
    out += ',';
    key(out, "dtc_count_reported");
    out += std::to_string(r.dtc_count_reported);
    out += ',';
    key(out, "dtcs");
    json_array(out, r.dtcs, dtc_json);
    out += ',';
    key(out, "readings");
    out += to_json(r.readings);
    out += ',';
    key(out, "ecu_info");
    json_array(out, r.ecu_info, ecu_info_json);
    out += ',';
    key(out, "warnings");
    json_array(out, r.warnings, [](std::string& o, const std::string& w) { json_string(o, w); });
    out += '}';
    return out;
}

}  // namespace capo::diag
