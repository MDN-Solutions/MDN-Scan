// libFuzzer target: everything the ELM327 prints comes from outside (adapter
// clones, the vehicle bus). The parser and the OBD decoders must never crash.

#include "capo/elm327/response.hpp"
#include "capo/obd/obd.hpp"

#include <cstddef>
#include <cstdint>
#include <string_view>

extern "C" int LLVMFuzzerTestOneInput(const std::uint8_t* data, std::size_t size) {
    if (size < 1) {
        return 0;
    }
    const auto protocol = static_cast<capo::elm327::Protocol>(data[0] % 13);
    // NOLINTNEXTLINE(cppcoreguidelines-pro-type-reinterpret-cast)
    const std::string_view text(reinterpret_cast<const char*>(data + 1), size - 1);
    auto r = capo::elm327::parse_response(text, protocol);
    if (r.ok()) {
        const bool can = capo::elm327::is_can(protocol);
        const auto& m = r.value();
        static_cast<void>(capo::obd::decode_dtcs(m, capo::obd::DtcKind::Stored, can));
        static_cast<void>(capo::obd::decode_monitor_status(m));
        static_cast<void>(capo::obd::decode_pid(m, 0x0C));
        static_cast<void>(capo::obd::decode_pid(m, 0xA6));
        static_cast<void>(capo::obd::decode_vin(m, can));
        static_cast<void>(capo::obd::decode_text_items(m, 0x04, 16, can));
        std::vector<capo::obd::SupportedPids> out;
        std::vector<std::uint32_t> cont;
        capo::obd::decode_supported_pids(m, 0x00, out, cont);
    }
    return 0;
}
