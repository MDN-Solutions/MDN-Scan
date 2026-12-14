#include "capo/elm327/response.hpp"

#include <algorithm>
#include <array>
#include <charconv>
#include <map>
#include <string>
#include <system_error>

namespace capo::elm327 {
namespace {

constexpr std::size_t kMaxIsoTpLength = 4095;  // 12-bit ISO-TP length field

std::string_view trim(std::string_view s) {
    const auto first = s.find_first_not_of(" \t");
    if (first == std::string_view::npos) {
        return {};
    }
    const auto last = s.find_last_not_of(" \t");
    return s.substr(first, last - first + 1);
}

std::vector<std::string_view> split(std::string_view s, std::string_view separators) {
    std::vector<std::string_view> parts;
    std::size_t start = 0;
    while (start <= s.size()) {
        const auto end = s.find_first_of(separators, start);
        const auto piece =
            s.substr(start, end == std::string_view::npos ? s.size() - start : end - start);
        if (!piece.empty()) {
            parts.push_back(piece);
        }
        if (end == std::string_view::npos) {
            break;
        }
        start = end + 1;
    }
    return parts;
}

std::optional<std::uint32_t> parse_hex(std::string_view token) {
    if (token.empty() || token.size() > 8) {
        return std::nullopt;
    }
    std::uint32_t value = 0;
    const auto [end, ec] = std::from_chars(token.data(), token.data() + token.size(), value, 16);
    if (ec != std::errc{} || end != token.data() + token.size()) {
        return std::nullopt;
    }
    return value;
}

std::optional<std::vector<std::uint8_t>> parse_bytes(const std::vector<std::string_view>& tokens,
                                                     std::size_t from) {
    std::vector<std::uint8_t> bytes;
    bytes.reserve(tokens.size() - std::min(from, tokens.size()));
    for (std::size_t i = from; i < tokens.size(); ++i) {
        if (tokens[i].size() != 2) {
            return std::nullopt;
        }
        const auto v = parse_hex(tokens[i]);
        if (!v) {
            return std::nullopt;
        }
        bytes.push_back(static_cast<std::uint8_t>(*v));
    }
    return bytes;
}

bool is_29bit(Protocol p) { return p == Protocol::Can29Bit500k || p == Protocol::Can29Bit250k; }

// --- CAN (ISO 15765-4) -------------------------------------------------------

struct Reassembly {
    std::size_t expected = 0;
    std::uint8_t next_sequence = 1;
    std::vector<std::uint8_t> data;
};

class CanParser {
public:
    explicit CanParser(Protocol protocol) : protocol_(protocol) {}

    // Returns false if the line is not a valid CAN frame.
    bool add_line(const std::vector<std::string_view>& tokens) {
        std::uint32_t id = 0;
        std::size_t first_data = 0;
        if (is_29bit(protocol_)) {
            // "18 DA F1 10 06 41 00 ..."
            if (tokens.size() < 5) {
                return false;
            }
            for (std::size_t i = 0; i < 4; ++i) {
                const auto b = tokens[i].size() == 2 ? parse_hex(tokens[i]) : std::nullopt;
                if (!b) {
                    return false;
                }
                id = (id << 8U) | *b;
            }
            first_data = 4;
        } else {
            // "7E8 06 41 00 ..."
            if (tokens.size() < 2 || tokens[0].size() != 3) {
                return false;
            }
            const auto h = parse_hex(tokens[0]);
            if (!h) {
                return false;
            }
            id = *h;
            first_data = 1;
        }
        const auto frame = parse_bytes(tokens, first_data);
        if (!frame || frame->empty()) {
            return false;
        }
        return add_frame(id, *frame);
    }

    Result<std::vector<EcuMessage>> finish() {
        for (const auto& [ecu, r] : pending_) {
            if (r.expected != 0) {
                return make_error(
                    ErrorCode::UnexpectedResponse,
                    "incomplete multi-frame answer from " + format_ecu(ecu, protocol_));
            }
        }
        return std::move(messages_);
    }

private:
    bool add_frame(std::uint32_t id, const std::vector<std::uint8_t>& f) {
        const auto type = static_cast<std::uint8_t>(f[0] >> 4U);
        switch (type) {
            case 0x0: {  // single frame
                const std::size_t len = f[0] & 0x0FU;
                if (len == 0 || len + 1 > f.size()) {
                    return false;
                }
                messages_.push_back(
                    {.ecu = id,
                     .data = std::vector<std::uint8_t>(
                         f.begin() + 1, f.begin() + static_cast<std::ptrdiff_t>(len + 1))});
                return true;
            }
            case 0x1: {  // first frame
                if (f.size() < 3) {
                    return false;
                }
                const std::size_t len = ((f[0] & 0x0FU) << 8U) | f[1];
                if (len < 7 || len > kMaxIsoTpLength) {
                    return false;
                }
                auto& r = pending_[id];
                r.expected = len;
                r.next_sequence = 1;
                r.data.assign(f.begin() + 2, f.end());
                return true;
            }
            case 0x2: {  // consecutive frame
                auto it = pending_.find(id);
                if (it == pending_.end() || it->second.expected == 0) {
                    return false;
                }
                auto& r = it->second;
                if ((f[0] & 0x0FU) != r.next_sequence) {
                    r.expected = 0;  // lost a frame: the whole message is unusable
                    r.data.clear();
                    broken_ = true;
                    return false;
                }
                r.next_sequence = static_cast<std::uint8_t>((r.next_sequence + 1U) & 0x0FU);
                r.data.insert(r.data.end(), f.begin() + 1, f.end());
                if (r.data.size() >= r.expected) {
                    r.data.resize(r.expected);
                    messages_.push_back({.ecu = id, .data = std::move(r.data)});
                    r = Reassembly{};
                }
                return true;
            }
            case 0x3:  // flow control (normally not shown): ignore
                return true;
            default:
                return false;
        }
    }

public:
    [[nodiscard]] bool broken() const { return broken_; }

private:
    Protocol protocol_;
    std::map<std::uint32_t, Reassembly> pending_;
    std::vector<EcuMessage> messages_;
    bool broken_ = false;
};

// --- J1850 / ISO 9141-2 / ISO 14230-4 (KWP2000) ------------------------------

std::optional<EcuMessage> parse_legacy_line(const std::vector<std::string_view>& tokens,
                                            Protocol protocol) {
    const auto bytes = parse_bytes(tokens, 0);
    // 3 header bytes + at least 1 data byte + checksum.
    if (!bytes || bytes->size() < 5) {
        return std::nullopt;
    }
    const auto& b = *bytes;
    std::size_t header = 3;
    std::size_t data_len = b.size() - header - 1;  // drop the checksum byte
    const bool kwp = protocol == Protocol::Kwp5Baud || protocol == Protocol::KwpFast;
    if (kwp && (b[0] & 0x80U) != 0) {
        // ISO 14230 format byte: length in the low 6 bits, or an extra length byte.
        std::size_t len = b[0] & 0x3FU;
        if (len == 0) {
            header = 4;
            len = b[3];
        }
        if (len == 0 || header + len + 1 > b.size()) {
            return std::nullopt;
        }
        data_len = len;
    }
    if (data_len == 0) {
        return std::nullopt;
    }
    return EcuMessage{.ecu = b[2],
                      .data = std::vector<std::uint8_t>(
                          b.begin() + static_cast<std::ptrdiff_t>(header),
                          b.begin() + static_cast<std::ptrdiff_t>(header + data_len))};
}

}  // namespace

const char* protocol_name(Protocol protocol) noexcept {
    switch (protocol) {
        case Protocol::Unknown:
            return "desconhecido";
        case Protocol::J1850Pwm:
            return "SAE J1850 PWM (41,6 kbaud)";
        case Protocol::J1850Vpw:
            return "SAE J1850 VPW (10,4 kbaud)";
        case Protocol::Iso9141:
            return "ISO 9141-2 (K-line)";
        case Protocol::Kwp5Baud:
            return "ISO 14230-4 KWP2000 (init 5 baud)";
        case Protocol::KwpFast:
            return "ISO 14230-4 KWP2000 (init rápido)";
        case Protocol::Can11Bit500k:
            return "ISO 15765-4 CAN (11 bits, 500 kbaud)";
        case Protocol::Can29Bit500k:
            return "ISO 15765-4 CAN (29 bits, 500 kbaud)";
        case Protocol::Can11Bit250k:
            return "ISO 15765-4 CAN (11 bits, 250 kbaud)";
        case Protocol::Can29Bit250k:
            return "ISO 15765-4 CAN (29 bits, 250 kbaud)";
        case Protocol::J1939:
            return "SAE J1939 CAN";
        case Protocol::UserCan1:
            return "CAN definido pelo usuário 1";
        case Protocol::UserCan2:
            return "CAN definido pelo usuário 2";
    }
    return "desconhecido";
}

bool is_can(Protocol protocol) noexcept {
    switch (protocol) {
        case Protocol::Can11Bit500k:
        case Protocol::Can29Bit500k:
        case Protocol::Can11Bit250k:
        case Protocol::Can29Bit250k:
            return true;
        default:
            return false;
    }
}

std::optional<Protocol> parse_protocol_number(std::string_view text) noexcept {
    text = trim(text);
    if (!text.empty() && (text[0] == 'A' || text[0] == 'a') && text.size() == 2) {
        text.remove_prefix(1);
    }
    if (text.size() != 1) {
        return std::nullopt;
    }
    const char c = text[0];
    int value = -1;
    if (c >= '0' && c <= '9') {
        value = c - '0';
    } else if (c >= 'A' && c <= 'C') {
        value = c - 'A' + 10;
    }
    if (value < 0) {
        return std::nullopt;
    }
    return static_cast<Protocol>(value);
}

std::string format_ecu(std::uint32_t ecu, Protocol protocol) {
    constexpr std::string_view kDigits = "0123456789ABCDEF";
    std::size_t width = 2;
    if (is_can(protocol)) {
        width = is_29bit(protocol) ? 8 : 3;
    }
    std::string out(width, '0');
    for (std::size_t i = 0; i < width; ++i) {
        out[width - 1 - i] = kDigits[(ecu >> (4U * i)) & 0x0FU];
    }
    return out;
}

std::optional<Error> classify_status_line(std::string_view line) {
    struct Rule {
        std::string_view text;
        ErrorCode code;
    };
    static constexpr std::array<Rule, 15> kRules{{
        {.text = "NO DATA", .code = ErrorCode::NoData},
        {.text = "UNABLE TO CONNECT", .code = ErrorCode::UnableToConnect},
        {.text = "BUS INIT", .code = ErrorCode::UnableToConnect},  // only when not "...OK"
        {.text = "CAN ERROR", .code = ErrorCode::BusError},
        {.text = "BUS ERROR", .code = ErrorCode::BusError},
        {.text = "BUS BUSY", .code = ErrorCode::BusError},
        {.text = "FB ERROR", .code = ErrorCode::BusError},
        {.text = "DATA ERROR", .code = ErrorCode::BusError},
        {.text = "RX ERROR", .code = ErrorCode::BusError},
        {.text = "ERR", .code = ErrorCode::BusError},  // ERR94 etc.
        {.text = "BUFFER FULL", .code = ErrorCode::AdapterError},
        {.text = "STOPPED", .code = ErrorCode::AdapterError},
        {.text = "LV RESET", .code = ErrorCode::AdapterError},
        {.text = "ACT ALERT", .code = ErrorCode::AdapterError},
        {.text = "LP ALERT", .code = ErrorCode::AdapterError},
    }};
    line = trim(line);
    if (line == "?") {
        return make_error(ErrorCode::AdapterError, "command not understood (?)");
    }
    if (line.starts_with("BUS INIT") && line.ends_with("OK")) {
        return std::nullopt;
    }
    for (const auto& rule : kRules) {
        if (line.find(rule.text) != std::string_view::npos) {
            return make_error(rule.code, std::string(line));
        }
    }
    return std::nullopt;
}

namespace {

bool is_supported(Protocol protocol) {
    return is_can(protocol) || protocol == Protocol::J1850Pwm || protocol == Protocol::J1850Vpw ||
           protocol == Protocol::Iso9141 || protocol == Protocol::Kwp5Baud ||
           protocol == Protocol::KwpFast;
}

// What parse_response() learnt from the lines read so far.
struct ParseState {
    explicit ParseState(Protocol p) : protocol(p), can_parser(p) {}

    Protocol protocol;
    CanParser can_parser;
    std::vector<EcuMessage> legacy;
    std::optional<Error> status;
    bool any_valid = false;
    bool any_corrupt = false;
};

void parse_line(std::string_view line, ParseState& st) {
    line = trim(line);
    if (line.empty() || line == "SEARCHING..." || line == ">") {
        return;
    }
    if (line.find('<') != std::string_view::npos) {
        st.any_corrupt = true;  // "41 0C 1A <DATA ERROR": drop the whole line
        return;
    }
    if (auto err = classify_status_line(line)) {
        if (!st.status) {
            st.status = std::move(err);
        }
        return;
    }
    if (line.starts_with("BUS INIT")) {
        return;
    }
    const auto tokens = split(line, " ");
    bool ok = false;
    if (is_can(st.protocol)) {
        ok = st.can_parser.add_line(tokens);
    } else if (auto msg = parse_legacy_line(tokens, st.protocol)) {
        st.legacy.push_back(std::move(*msg));
        ok = true;
    }
    if (ok) {
        st.any_valid = true;
    } else {
        st.any_corrupt = true;
    }
}

}  // namespace

Result<std::vector<EcuMessage>> parse_response(std::string_view text, Protocol protocol) {
    if (!is_supported(protocol)) {
        return make_error(ErrorCode::InvalidArgument, "unsupported protocol");
    }
    ParseState st(protocol);
    for (const auto line : split(text, "\r\n")) {
        parse_line(line, st);
    }

    if (st.status && (st.status->code == ErrorCode::AdapterError || !st.any_valid)) {
        return std::move(*st.status);  // e.g. BUFFER FULL: the answer was truncated
    }
    if (!st.any_valid) {
        return make_error(ErrorCode::UnexpectedResponse,
                          st.any_corrupt ? "corrupted answer" : "empty answer");
    }
    if (!is_can(protocol)) {
        return std::move(st.legacy);
    }
    if (st.can_parser.broken()) {
        return make_error(ErrorCode::UnexpectedResponse, "lost CAN frame (sequence error)");
    }
    return st.can_parser.finish();
}

}  // namespace capo::elm327
