#include "capo/diag/mileage.hpp"

#include "capo/elm327/response.hpp"
#include "capo/obd/obd.hpp"

#include <algorithm>
#include <array>
#include <span>
#include <string>
#include <utility>

namespace capo::diag {
namespace {

void notify(const Progress& progress, std::string_view step) {
    if (progress) {
        progress(step);
    }
}

std::string pid_label(std::uint8_t pid) { return "PID " + to_hex(std::span(&pid, 1)); }

// VIN (09 02), best effort: a vehicle that does not answer is not an error.
Status read_vin(elm327::Elm327& elm, MileageRead& out) {
    constexpr std::array<std::uint8_t, 2> kRequest{0x09, 0x02};
    auto messages = elm.request(kRequest);
    if (!messages) {
        if (is_fatal(messages.error())) {
            return std::move(messages).error();
        }
        out.warnings.push_back(step_warning("VIN", messages.error()));
        return Ok{};
    }
    const auto vins = obd::decode_vin(messages.value(), elm327::is_can(elm.protocol()));
    if (!vins.empty()) {
        out.vin = vins.front().text;
    }
    return Ok{};
}

bool declared(const std::vector<obd::SupportedPids>& supported, std::uint8_t pid) {
    return std::ranges::any_of(supported, [pid](const obd::SupportedPids& s) {
        return std::ranges::find(s.pids, pid) != s.pids.end();
    });
}

// One mileage PID. Answers shorter than the PID's length keep their raw bytes
// (evidence) without a value and add a warning.
Status read_one(elm327::Elm327& elm, std::uint8_t pid, MileageRead& out) {
    auto r = obd::read_pid(elm, pid);
    if (!r) {
        if (is_fatal(r.error())) {
            return std::move(r).error();
        }
        out.warnings.push_back(step_warning(pid_label(pid), r.error()));
        return Ok{};
    }
    const auto* def = obd::find_pid(pid);
    for (const auto& row : to_readings(r.value(), elm.protocol())) {
        if (!row.value && def != nullptr) {
            out.warnings.push_back(pid_label(pid) + " ECU " + row.ecu + ": resposta \"" +
                                   row.raw_hex + "\" com menos de " + std::to_string(def->length) +
                                   " bytes");
        }
        out.readings.push_back(row);
    }
    return Ok{};
}

}  // namespace

Result<MileageRead> read_mileage(elm327::Elm327& elm, const elm327::AdapterInfo& adapter,
                                 const Progress& progress) {
    MileageRead out;
    out.started_at = utc_now_iso8601();
    out.transport = elm.transport_description();
    out.adapter_identity = adapter.identity;
    if (!elm.vehicle_connected()) {
        notify(progress, "Conectando ao veículo");
        auto p = elm.connect_vehicle();
        if (!p) {
            return std::move(p).error();
        }
    }
    out.protocol = elm327::protocol_name(elm.protocol());

    notify(progress, "Lendo VIN");
    if (auto s = read_vin(elm, out); !s) {
        return std::move(s).error();
    }

    notify(progress, "Lendo PIDs suportados");
    auto supported = obd::read_supported_pids(elm);
    if (!supported) {
        if (is_fatal(supported.error())) {
            return std::move(supported).error();
        }
        // Support unknown: nothing is requested, nothing is assumed.
        out.warnings.push_back(step_warning("PIDs suportados", supported.error()));
    }
    for (const auto pid : kMileagePids) {
        if (!supported || !declared(supported.value(), pid)) {
            out.unsupported_pids.push_back(pid);
            continue;
        }
        notify(progress, "Lendo " + pid_label(pid));
        if (auto s = read_one(elm, pid, out); !s) {
            return std::move(s).error();
        }
    }
    out.finished_at = utc_now_iso8601();
    return out;
}

std::string to_json(const MileageRead& r) {
    std::string out = R"({"format":"mdn-scan/mileage-read","version":1,"started_at":)";
    out += json_quote(r.started_at);
    out += R"(,"finished_at":)" + json_quote(r.finished_at);
    out += R"(,"transport":)" + json_quote(r.transport);
    out += R"(,"adapter_identity":)" + json_quote(r.adapter_identity);
    out += R"(,"protocol":)" + json_quote(r.protocol);
    out += R"(,"vin":)" + (r.vin ? json_quote(*r.vin) : std::string("null"));
    out += R"(,"readings":)" + to_json(r.readings);
    out += R"(,"unsupported_pids":[)";
    for (std::size_t i = 0; i < r.unsupported_pids.size(); ++i) {
        if (i != 0) {
            out += ',';
        }
        out += std::to_string(r.unsupported_pids[i]);
    }
    out += R"(],"warnings":[)";
    for (std::size_t i = 0; i < r.warnings.size(); ++i) {
        if (i != 0) {
            out += ',';
        }
        out += json_quote(r.warnings[i]);
    }
    out += "]}";
    return out;
}

}  // namespace capo::diag
