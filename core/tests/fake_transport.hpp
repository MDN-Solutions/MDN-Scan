#pragma once
// Test double for capo::transport::Transport: answers each command from a
// script, like an ELM327 would. Test code only.

#include "capo/transport/transport.hpp"

#include <deque>
#include <map>
#include <memory>
#include <string>
#include <vector>

namespace capo::test {

struct FakeState {
    std::map<std::string, std::string> script;  // command (without CR) -> answer (without '>')
    std::vector<std::string> sent;
    std::string pending;
    bool echo = false;
    bool disconnect_on_next_read = false;
    bool open = true;
};

class FakeTransport final : public transport::Transport {
public:
    explicit FakeTransport(std::shared_ptr<FakeState> state) : s_(std::move(state)) {}

    Status write(std::string_view data, std::chrono::milliseconds /*timeout*/) override {
        if (!s_->open) {
            return make_error(ErrorCode::NotOpen);
        }
        std::string cmd(data);
        while (!cmd.empty() && cmd.back() == '\r') {
            cmd.pop_back();
        }
        s_->sent.push_back(cmd);
        if (cmd.empty()) {
            s_->pending += "STOPPED\r\r>";  // interrupt / resync
            return Ok{};
        }
        const auto it = s_->script.find(cmd);
        if (it == s_->script.end()) {
            return Ok{};  // adapter never answers: read will time out
        }
        if (s_->echo) {
            s_->pending += cmd + "\r";
        }
        s_->pending += it->second + "\r\r>";
        return Ok{};
    }

    Result<std::size_t> read_some(std::span<char> buffer,
                                  std::chrono::milliseconds /*timeout*/) override {
        if (s_->disconnect_on_next_read) {
            return make_error(ErrorCode::Disconnected, "unplugged");
        }
        if (s_->pending.empty()) {
            return make_error(ErrorCode::Timeout, "read");
        }
        // Deliver in small pieces, like a real serial port.
        const std::size_t n = std::min<std::size_t>({buffer.size(), s_->pending.size(), 7});
        s_->pending.copy(buffer.data(), n);
        s_->pending.erase(0, n);
        return n;
    }

    void discard_input() noexcept override {}
    void close() noexcept override { s_->open = false; }
    [[nodiscard]] bool is_open() const noexcept override { return s_->open; }
    [[nodiscard]] std::string description() const override { return "fake"; }

private:
    std::shared_ptr<FakeState> s_;
};

}  // namespace capo::test
