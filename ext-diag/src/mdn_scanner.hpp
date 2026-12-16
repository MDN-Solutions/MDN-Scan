#pragma once

#include "scan_job.hpp"

#include <godot_cpp/classes/node.hpp>
#include <godot_cpp/variant/array.hpp>
#include <godot_cpp/variant/dictionary.hpp>
#include <godot_cpp/variant/string.hpp>

#include <atomic>
#include <thread>

namespace mdn_diag {

/// Read-only vehicle scan for GDScript.
///
/// `start_scan` returns at once and the scan runs on a worker thread; both
/// signals are emitted on the main thread:
///   scan_progress(step: String)
///   scan_finished(result: Dictionary)
/// Results follow MdnDatabase: {"ok": true, "value": ...} or
/// {"ok": false, "error": "<code>", "message": "<pt-BR>"}. The value of a scan
/// is the JSON text that MdnDatabase.import_scan_json receives.
///
/// One scan at a time. Freeing the node cancels the scan and waits for the
/// step in progress, which the core bounds with timeouts.
class MdnScanner : public godot::Node {
    // NOLINTNEXTLINE: macro of godot-cpp.
    GDCLASS(MdnScanner, godot::Node)

public:
    MdnScanner() = default;
    ~MdnScanner() override;

    /// Serial ports of this computer: [{"path": String, "description": String}].
    [[nodiscard]] godot::Array list_ports() const;

    /// `connection`: {"port": String, "baud": int (optional)} or {"tcp": "host:port"}.
    godot::Dictionary start_scan(const godot::Dictionary& connection);

    /// The scan ends with the error "cancelled" before its next step.
    void cancel_scan();

    [[nodiscard]] bool is_scanning() const;

protected:
    static void _bind_methods();

private:
    void emit_progress(const godot::String& step);
    void finish(const godot::Dictionary& result);

    std::atomic<bool> cancel_{false};
    std::thread worker_;
};

}  // namespace mdn_diag
