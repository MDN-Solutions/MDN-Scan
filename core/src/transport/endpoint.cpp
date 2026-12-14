#include "capo/transport/transport.hpp"

#include <charconv>
#include <string>
#include <system_error>

namespace capo::transport {

Result<std::pair<std::string, std::uint16_t>> parse_endpoint(std::string_view text) {
    const auto colon = text.rfind(':');
    if (colon == std::string_view::npos || colon == 0 || colon + 1 >= text.size()) {
        return make_error(ErrorCode::InvalidArgument, "expected host:port");
    }
    const std::string_view host = text.substr(0, colon);
    const std::string_view port_text = text.substr(colon + 1);
    unsigned port = 0;
    const auto [end, ec] =
        std::from_chars(port_text.data(), port_text.data() + port_text.size(), port);
    if (ec != std::errc{} || end != port_text.data() + port_text.size() || port == 0 ||
        port > 65535U) {
        return make_error(ErrorCode::InvalidArgument, "invalid TCP port");
    }
    return std::pair<std::string, std::uint16_t>{std::string(host),
                                                 static_cast<std::uint16_t>(port)};
}

}  // namespace capo::transport
