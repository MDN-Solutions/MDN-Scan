#include "scan_job.hpp"

#include "capo/diag/messages.hpp"
#include "capo/transport/transport.hpp"

#include <exception>
#include <string_view>

namespace mdn_diag {
namespace {

/// Leaves run_scan between two steps; never escapes this file.
class Cancelled final : public std::exception {};

Outcome cancelled() { return {.json = {}, .error = "cancelled", .message = "Leitura cancelada."}; }

}  // namespace

Outcome failure(const capo::Error& e) {
    return {.json = {}, .error = capo::to_string(e.code), .message = capo::diag::explain_pt(e)};
}

capo::Status validate(const Connection& connection) {
    if (connection.port.empty() == connection.tcp.empty()) {
        return capo::make_error(capo::ErrorCode::InvalidArgument,
                                "informe a porta serial ou o endereço TCP");
    }
    if (connection.tcp.empty()) {
        return capo::Ok{};
    }
    if (connection.baud_rate) {
        return capo::make_error(capo::ErrorCode::InvalidArgument,
                                "a taxa só vale para porta serial");
    }
    if (const auto endpoint = capo::transport::parse_endpoint(connection.tcp); !endpoint) {
        return endpoint.error();
    }
    return capo::Ok{};
}

Outcome run(capo::elm327::Elm327& elm, const capo::elm327::AdapterInfo& info,
            const std::atomic<bool>& cancel, const capo::diag::Progress& progress) {
    const auto step = [&](std::string_view text) {
        if (cancel.load()) {
            throw Cancelled{};
        }
        if (progress) {
            progress(text);
        }
    };
    try {
        const auto report = capo::diag::run_scan(elm, info, step);
        if (!report) {
            return failure(report.error());
        }
        return {.json = capo::diag::to_json(report.value()), .error = {}, .message = {}};
    } catch (const Cancelled&) {
        return cancelled();
    }
}

Outcome run(const Connection& connection, const std::atomic<bool>& cancel,
            const capo::diag::Progress& progress) {
    if (const auto valid = validate(connection); !valid) {
        return failure(valid.error());
    }
    if (cancel.load()) {
        return cancelled();
    }
    if (progress) {
        progress("Conectando ao adaptador");
    }
    auto adapter = connection.tcp.empty()
                       ? capo::elm327::open_serial_adapter(connection.port, connection.baud_rate)
                       : capo::elm327::open_tcp_adapter(connection.tcp);
    if (!adapter) {
        return failure(adapter.error());
    }
    return run(*adapter.value().elm, adapter.value().info, cancel, progress);
}

}  // namespace mdn_diag
