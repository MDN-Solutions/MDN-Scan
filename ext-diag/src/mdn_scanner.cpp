#include "mdn_scanner.hpp"

#include "capo/transport/transport.hpp"

#include <godot_cpp/core/class_db.hpp>

#include <cstdint>
#include <exception>
#include <limits>
#include <string>
#include <string_view>
#include <system_error>
#include <utility>

namespace mdn_diag {
namespace {

godot::String to_godot(std::string_view text) {
    return godot::String::utf8(text.data(), static_cast<std::int64_t>(text.size()));
}

std::string to_std(const godot::String& text) {
    const auto utf8 = text.utf8();
    return {utf8.get_data(), static_cast<std::size_t>(utf8.length())};
}

godot::Dictionary to_result(const Outcome& outcome) {
    godot::Dictionary d;
    d["ok"] = outcome.ok();
    if (outcome.ok()) {
        d["value"] = to_godot(outcome.json);
    } else {
        d["error"] = to_godot(outcome.error);
        d["message"] = to_godot(outcome.message);
    }
    return d;
}

godot::Dictionary invalid_argument(std::string_view message) {
    return to_result({.json = {}, .error = "invalid_argument", .message = std::string(message)});
}

/// Text field; false when it has another type.
bool read_text(const godot::Dictionary& from, const char* key, std::string& out) {
    if (!from.has(key)) {
        return true;
    }
    const godot::Variant value = from[key];
    if (value.get_type() != godot::Variant::STRING) {
        return false;
    }
    out = to_std(value);
    return true;
}

}  // namespace

MdnScanner::~MdnScanner() {
    cancel_.store(true);
    if (worker_.joinable()) {
        worker_.join();
    }
}

// A method of the node for GDScript, like the others.
// NOLINTNEXTLINE(readability-convert-member-functions-to-static)
godot::Array MdnScanner::list_ports() const {
    godot::Array ports;
    for (const auto& port : capo::transport::list_serial_ports()) {
        godot::Dictionary d;
        d["path"] = to_godot(port.path);
        d["description"] = to_godot(port.description);
        ports.push_back(d);
    }
    return ports;
}

godot::Dictionary MdnScanner::start_scan(const godot::Dictionary& connection) {
    if (is_scanning()) {
        return to_result(
            {.json = {}, .error = "busy", .message = "Já há uma leitura em andamento."});
    }
    Connection target;
    if (!read_text(connection, "port", target.port) || !read_text(connection, "tcp", target.tcp)) {
        return invalid_argument(R"("port" e "tcp" devem ser texto.)");
    }
    if (connection.has("baud")) {
        const godot::Variant baud = connection["baud"];
        const std::int64_t value =
            baud.get_type() == godot::Variant::INT ? static_cast<std::int64_t>(baud) : 0;
        if (value <= 0 || std::cmp_greater(value, std::numeric_limits<std::uint32_t>::max())) {
            return invalid_argument(R"("baud" deve ser um número inteiro positivo.)");
        }
        target.baud_rate = static_cast<std::uint32_t>(value);
    }
    if (const auto valid = validate(target); !valid) {
        return to_result(failure(valid.error()));
    }

    cancel_.store(false);
    // The destructor joins the thread, so `this` outlives it. Only
    // call_deferred, which Godot allows from any thread, is used there.
    const auto work = [this, target = std::move(target)] {
        Outcome outcome;
        try {
            outcome = run(target, cancel_, [this](std::string_view step) {
                call_deferred("_emit_progress", to_godot(step));
            });
        } catch (const std::exception& e) {
            outcome = {.json = {},
                       .error = "internal",
                       .message = std::string("Erro interno: ") + e.what()};
        }
        call_deferred("_finish", to_result(outcome));
    };
    try {
        worker_ = std::thread(work);
    } catch (const std::system_error&) {
        return to_result(
            {.json = {}, .error = "internal", .message = "Não foi possível iniciar a leitura."});
    }
    godot::Dictionary started;
    started["ok"] = true;
    started["value"] = godot::Variant();
    return started;
}

void MdnScanner::cancel_scan() { cancel_.store(true); }

bool MdnScanner::is_scanning() const { return worker_.joinable(); }

void MdnScanner::emit_progress(const godot::String& step) { emit_signal("scan_progress", step); }

void MdnScanner::finish(const godot::Dictionary& result) {
    // Joined first, so a handler of the signal can start another scan.
    if (worker_.joinable()) {
        worker_.join();
    }
    emit_signal("scan_finished", result);
}

void MdnScanner::_bind_methods() {
    using godot::ClassDB;
    using godot::D_METHOD;
    using godot::MethodInfo;
    using godot::PropertyInfo;
    ClassDB::bind_method(D_METHOD("list_ports"), &MdnScanner::list_ports);
    ClassDB::bind_method(D_METHOD("start_scan", "connection"), &MdnScanner::start_scan);
    ClassDB::bind_method(D_METHOD("cancel_scan"), &MdnScanner::cancel_scan);
    ClassDB::bind_method(D_METHOD("is_scanning"), &MdnScanner::is_scanning);
    ClassDB::bind_method(D_METHOD("_emit_progress", "step"), &MdnScanner::emit_progress);
    ClassDB::bind_method(D_METHOD("_finish", "result"), &MdnScanner::finish);
    ADD_SIGNAL(MethodInfo("scan_progress", PropertyInfo(godot::Variant::STRING, "step")));
    ADD_SIGNAL(MethodInfo("scan_finished", PropertyInfo(godot::Variant::DICTIONARY, "result")));
}

}  // namespace mdn_diag
