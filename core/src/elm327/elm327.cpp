#include "capo/elm327/elm327.hpp"

#include <algorithm>
#include <array>
#include <cctype>
#include <charconv>
#include <string>
#include <system_error>
#include <utility>

namespace capo::elm327 {
namespace {

using Clock = std::chrono::steady_clock;
using std::chrono::milliseconds;

std::string normalise(std::string_view s) {
    std::string out;
    out.reserve(s.size());
    for (const char c : s) {
        if (c != ' ' && c != '\t') {
            out.push_back(static_cast<char>(std::toupper(static_cast<unsigned char>(c))));
        }
    }
    return out;
}

// Removes the echoed command and blank lines; keeps line breaks between the rest.
std::string strip_echo(std::string_view text, std::string_view command) {
    const std::string cmd = normalise(command);
    std::string out;
    std::size_t start = 0;
    while (start < text.size()) {
        auto end = text.find_first_of("\r\n", start);
        if (end == std::string_view::npos) {
            end = text.size();
        }
        const auto line = text.substr(start, end - start);
        const std::string norm = normalise(line);
        if (!norm.empty() && (cmd.empty() || norm != cmd)) {
            if (!out.empty()) {
                out.push_back('\r');
            }
            out.append(line);
        }
        start = end + 1;
    }
    return out;
}

bool looks_like_elm(std::string_view text) {
    const std::string t = normalise(text);
    return t.find("ELM") != std::string::npos || t.find("STN") != std::string::npos ||
           t.find("OBDLINK") != std::string::npos;
}

std::string first_line_containing_identity(std::string_view text) {
    std::size_t start = 0;
    while (start < text.size()) {
        auto end = text.find('\r', start);
        if (end == std::string_view::npos) {
            end = text.size();
        }
        const auto line = text.substr(start, end - start);
        if (looks_like_elm(line)) {
            return std::string(line);
        }
        start = end + 1;
    }
    return std::string(text);
}

// Reads until the '>' prompt and returns the text before it, without the NUL
// bytes some clones emit. Sets `resync` when the adapter may still be busy
// (timeout, runaway output) and must be interrupted before the next command.
Result<std::string> read_until_prompt(transport::Transport& transport, std::string_view command,
                                      milliseconds timeout, std::size_t max_bytes, bool& resync) {
    std::string buffer;
    std::array<char, 512> chunk{};
    const auto deadline = Clock::now() + timeout;
    for (;;) {
        const auto now = Clock::now();
        if (now >= deadline) {
            resync = true;
            return make_error(ErrorCode::Timeout, std::string(command));
        }
        const auto left = std::chrono::duration_cast<milliseconds>(deadline - now);
        auto r = transport.read_some(chunk, std::max(left, milliseconds{1}));
        if (!r) {
            if (r.error().code == ErrorCode::Timeout) {
                resync = true;
                return make_error(ErrorCode::Timeout, std::string(command));
            }
            return std::move(r).error();
        }
        for (std::size_t i = 0; i < r.value(); ++i) {
            const char c = chunk.at(i);
            if (c != '\0') {
                buffer.push_back(c);
            }
        }
        if (const auto prompt = buffer.find('>'); prompt != std::string::npos) {
            buffer.resize(prompt);
            return buffer;
        }
        if (buffer.size() > max_bytes) {
            resync = true;
            return make_error(ErrorCode::AdapterError, "answer too long");
        }
    }
}

}  // namespace

bool is_allowed_service(std::uint8_t service) noexcept {
    switch (service) {
        case 0x01:  // current data
        case 0x02:  // freeze frame
        case 0x03:  // stored DTCs
        case 0x06:  // on-board monitoring test results
        case 0x07:  // pending DTCs
        case 0x09:  // vehicle information (VIN, calibration IDs)
        case 0x0A:  // permanent DTCs
            return true;
        default:
            return false;
    }
}

std::span<const std::uint32_t> candidate_baud_rates() noexcept {
    static constexpr std::array<std::uint32_t, 6> kRates{38400, 115200, 9600,
                                                         57600, 230400, 500000};
    return kRates;
}

Elm327::Elm327(std::unique_ptr<transport::Transport> transport, Options options)
    : transport_(std::move(transport)), options_(options) {}

bool Elm327::is_open() const noexcept { return transport_ && transport_->is_open(); }

std::string Elm327::transport_description() const {
    return transport_ ? transport_->description() : std::string{};
}

void Elm327::close() noexcept {
    if (transport_) {
        transport_->close();
    }
    protocol_ = Protocol::Unknown;
}

void Elm327::resynchronise() noexcept {
    needs_resync_ = false;
    if (!is_open()) {
        return;
    }
    // Any character interrupts an ELM327 that is still working on a request;
    // it then prints "STOPPED" and a prompt. Drain everything up to the prompt.
    if (!transport_->write("\r", milliseconds{500})) {
        return;
    }
    std::array<char, 256> chunk{};
    const auto deadline = Clock::now() + milliseconds{1500};
    while (Clock::now() < deadline) {
        const auto left = std::chrono::duration_cast<milliseconds>(deadline - Clock::now());
        auto r = transport_->read_some(chunk, std::max(left, milliseconds{1}));
        if (!r) {
            break;
        }
        if (std::string_view(chunk.data(), r.value()).find('>') != std::string_view::npos) {
            break;
        }
    }
    transport_->discard_input();
}

Result<std::string> Elm327::exchange(std::string_view command, milliseconds timeout) {
    if (!is_open()) {
        return make_error(ErrorCode::NotOpen, "adapter not connected");
    }
    if (command.find_first_of("\r\n>") != std::string_view::npos) {
        return make_error(ErrorCode::InvalidArgument, "invalid characters in command");
    }
    if (needs_resync_) {
        resynchronise();
    }
    transport_->discard_input();

    std::string line(command);
    line.push_back('\r');
    if (auto w = transport_->write(line, options_.command_timeout); !w) {
        if (w.error().code == ErrorCode::Disconnected) {
            close();
        }
        return std::move(w).error();
    }

    bool resync = false;
    auto text =
        read_until_prompt(*transport_, command, timeout, options_.max_response_bytes, resync);
    if (!text) {
        needs_resync_ = resync;
        if (text.error().code == ErrorCode::Disconnected) {
            close();
        }
        return text;
    }
    return strip_echo(text.value(), command);
}

Result<std::string> Elm327::expect_ok(std::string_view command) {
    auto r = exchange(command, options_.command_timeout);
    if (!r) {
        return r;
    }
    if (normalise(r.value()).find("OK") == std::string::npos) {
        return make_error(ErrorCode::NotAnElm327,
                          std::string(command) + " answered '" + r.value() + "'");
    }
    return r;
}

Result<AdapterInfo> Elm327::initialize() {
    protocol_ = Protocol::Unknown;
    auto reset = exchange("ATZ", options_.reset_timeout);
    if (!reset) {
        return std::move(reset).error();
    }
    if (!looks_like_elm(reset.value())) {
        return make_error(ErrorCode::NotAnElm327, "ATZ answered '" + reset.value() + "'");
    }
    // Echo off, line feeds off, spaces on, headers on (needed to tell ECUs
    // apart), adaptive timing, automatic protocol search.
    for (const std::string_view cmd : {"ATE0", "ATL0", "ATS1", "ATH1", "ATAT1", "ATSP0"}) {
        if (auto r = expect_ok(cmd); !r) {
            return std::move(r).error();
        }
    }
    AdapterInfo info;
    if (auto id = exchange("ATI", options_.command_timeout); id) {
        info.identity = first_line_containing_identity(id.value());
    } else {
        info.identity = first_line_containing_identity(reset.value());
    }
    if (auto d = exchange("AT@1", options_.command_timeout); d && d.value() != "?") {
        info.description = d.value();
    }
    if (auto v = read_battery_voltage(); v) {
        info.battery_voltage = v.value();
    }
    return info;
}

Result<double> Elm327::read_battery_voltage() {
    auto r = exchange("ATRV", options_.command_timeout);
    if (!r) {
        return std::move(r).error();
    }
    std::string_view text = r.value();
    while (!text.empty() && (text.back() == 'V' || text.back() == 'v' || text.back() == ' ')) {
        text.remove_suffix(1);
    }
    double volts = 0;
    const auto [end, ec] = std::from_chars(text.data(), text.data() + text.size(), volts);
    if (ec != std::errc{} || end != text.data() + text.size() || volts < 0 || volts > 60) {
        return make_error(ErrorCode::UnexpectedResponse, "ATRV answered '" + r.value() + "'");
    }
    return volts;
}

Result<Protocol> Elm327::connect_vehicle() {
    protocol_ = Protocol::Unknown;
    auto first = exchange("0100", options_.search_timeout);
    if (!first) {
        return std::move(first).error();
    }
    // Errors such as "UNABLE TO CONNECT" or "NO DATA" (ignition off).
    std::string_view rest = first.value();
    while (!rest.empty()) {
        const auto end = rest.find('\r');
        if (auto err = classify_status_line(rest.substr(0, end))) {
            if (first.value().find("41") == std::string::npos) {
                return std::move(*err);
            }
        }
        if (end == std::string_view::npos) {
            break;
        }
        rest.remove_prefix(end + 1);
    }
    auto dpn = exchange("ATDPN", options_.command_timeout);
    if (!dpn) {
        return std::move(dpn).error();
    }
    const auto protocol = parse_protocol_number(dpn.value());
    if (!protocol || *protocol == Protocol::Unknown) {
        return make_error(ErrorCode::UnexpectedResponse, "ATDPN answered '" + dpn.value() + "'");
    }
    if (*protocol == Protocol::J1939 || *protocol == Protocol::UserCan1 ||
        *protocol == Protocol::UserCan2) {
        return make_error(ErrorCode::UnableToConnect,
                          std::string("protocol not supported: ") + protocol_name(*protocol));
    }
    auto messages = parse_response(first.value(), *protocol);
    if (!messages) {
        return std::move(messages).error();
    }
    const bool answered = std::ranges::any_of(messages.value(), [](const EcuMessage& m) {
        return m.data.size() >= 2 && m.data[0] == 0x41 && m.data[1] == 0x00;
    });
    if (!answered) {
        return make_error(ErrorCode::UnexpectedResponse, "no ECU answered 01 00");
    }
    protocol_ = *protocol;
    return *protocol;
}

Result<std::vector<EcuMessage>> Elm327::request(std::span<const std::uint8_t> bytes) {
    if (bytes.empty() || bytes.size() > 7) {
        return make_error(ErrorCode::InvalidArgument, "request must have 1 to 7 bytes");
    }
    if (!is_allowed_service(bytes[0])) {
        return make_error(ErrorCode::Rejected, "service not allowed in read-only mode");
    }
    if (protocol_ == Protocol::Unknown) {
        return make_error(ErrorCode::NotOpen, "vehicle not connected");
    }
    std::string hex;
    hex.reserve(bytes.size() * 2);
    constexpr std::string_view kDigits = "0123456789ABCDEF";
    for (const auto b : bytes) {
        hex.push_back(kDigits[b >> 4U]);
        hex.push_back(kDigits[b & 0x0FU]);
    }
    auto text = exchange(hex, options_.request_timeout);
    if (!text) {
        return std::move(text).error();
    }
    return parse_response(text.value(), protocol_);
}

Result<SerialAdapter> open_serial_adapter(const std::string& port,
                                          std::optional<std::uint32_t> baud_rate, Options options) {
    std::vector<std::uint32_t> rates;
    if (baud_rate) {
        rates.push_back(*baud_rate);
    } else {
        const auto candidates = candidate_baud_rates();
        rates.assign(candidates.begin(), candidates.end());
    }
    std::string tried;
    for (const auto rate : rates) {
        auto transport = transport::open_serial(port, rate);
        if (!transport) {
            return std::move(transport).error();  // missing port, no permission...
        }
        auto elm = std::make_unique<Elm327>(std::move(transport.value()), options);
        // A lone CR flushes whatever partial line the adapter has buffered.
        static_cast<void>(elm->exchange("", std::chrono::milliseconds{400}));
        auto id = elm->exchange("ATI", std::chrono::milliseconds{800});
        if (id && looks_like_elm(id.value())) {
            auto info = elm->initialize();
            if (!info) {
                return std::move(info).error();
            }
            return SerialAdapter{
                .elm = std::move(elm), .info = std::move(info.value()), .baud_rate = rate};
        }
        if (!id && id.error().code == ErrorCode::Disconnected) {
            return std::move(id).error();
        }
        tried += (tried.empty() ? "" : ", ") + std::to_string(rate);
    }
    return make_error(ErrorCode::NotAnElm327,
                      "no ELM327 answered on " + port + " (baud rates tried: " + tried + ")");
}

Result<SerialAdapter> open_tcp_adapter(const std::string& endpoint, Options options) {
    auto parsed = transport::parse_endpoint(endpoint);
    if (!parsed) {
        return std::move(parsed).error();
    }
    auto transport =
        transport::open_tcp(parsed.value().first, parsed.value().second, std::chrono::seconds{5});
    if (!transport) {
        return std::move(transport).error();
    }
    auto elm = std::make_unique<Elm327>(std::move(transport.value()), options);
    auto info = elm->initialize();
    if (!info) {
        return std::move(info).error();
    }
    return SerialAdapter{.elm = std::move(elm), .info = std::move(info.value()), .baud_rate = 0};
}

}  // namespace capo::elm327
