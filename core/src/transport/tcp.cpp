// TCP transport: Wi-Fi ELM327 adapters and the ELM327 emulator used in tests.

#include "capo/transport/transport.hpp"

#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <winsock2.h>
#include <ws2tcpip.h>
#else
#include <fcntl.h>
#include <netdb.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <poll.h>
#include <sys/socket.h>
#include <unistd.h>

#include <cerrno>
#endif

#include <algorithm>
#include <array>
#include <mutex>
#include <string>
#include <system_error>
#include <utility>

namespace capo::transport {
namespace {

using std::chrono::milliseconds;

#ifdef _WIN32
using socket_t = SOCKET;
constexpr socket_t kInvalidSocket = INVALID_SOCKET;
int last_error() { return WSAGetLastError(); }
void close_socket(socket_t s) { closesocket(s); }
bool would_block(int err) { return err == WSAEWOULDBLOCK || err == WSAEINPROGRESS; }
bool interrupted(int err) { return err == WSAEINTR; }
int poll_sockets(WSAPOLLFD* fds, unsigned long n, int timeout) { return WSAPoll(fds, n, timeout); }
using pollfd_t = WSAPOLLFD;
bool set_nonblocking(socket_t s) {
    u_long mode = 1;
    return ioctlsocket(s, FIONBIO, &mode) == 0;
}
bool ensure_winsock() {
    static std::once_flag once;
    static bool ok = false;
    std::call_once(once, [] {
        WSADATA data{};
        ok = WSAStartup(MAKEWORD(2, 2), &data) == 0;
    });
    return ok;
}
std::string socket_error_text(int err) { return "socket error " + std::to_string(err); }
#else
using socket_t = int;
constexpr socket_t kInvalidSocket = -1;
int last_error() { return errno; }
void close_socket(socket_t s) { ::close(s); }
bool would_block(int err) {
#if EWOULDBLOCK != EAGAIN
    if (err == EWOULDBLOCK) {
        return true;
    }
#endif
    return err == EAGAIN || err == EINPROGRESS;
}
bool interrupted(int err) { return err == EINTR; }
int poll_sockets(pollfd* fds, nfds_t n, int timeout) { return ::poll(fds, n, timeout); }
using pollfd_t = pollfd;
bool set_nonblocking(socket_t s) {
    // NOLINTNEXTLINE(cppcoreguidelines-pro-type-vararg,hicpp-vararg)
    const int flags = ::fcntl(s, F_GETFL, 0);
    // NOLINTNEXTLINE(cppcoreguidelines-pro-type-vararg,hicpp-vararg)
    return flags >= 0 && ::fcntl(s, F_SETFL, flags | O_NONBLOCK) == 0;
}
bool ensure_winsock() { return true; }
std::string socket_error_text(int err) { return std::generic_category().message(err); }
#endif

int to_poll_ms(milliseconds timeout) {
    return static_cast<int>(std::clamp<milliseconds::rep>(timeout.count(), 0, 600'000));
}

Error socket_error(int err, std::string_view what) {
    ErrorCode code = ErrorCode::IoError;
#ifdef _WIN32
    if (err == WSAECONNRESET || err == WSAECONNABORTED || err == WSAENOTCONN ||
        err == WSAESHUTDOWN) {
        code = ErrorCode::Disconnected;
    } else if (err == WSAECONNREFUSED || err == WSAEHOSTUNREACH || err == WSAENETUNREACH) {
        code = ErrorCode::NotFound;
    }
#else
    if (err == ECONNRESET || err == EPIPE || err == ENOTCONN || err == ECONNABORTED) {
        code = ErrorCode::Disconnected;
    } else if (err == ECONNREFUSED || err == EHOSTUNREACH || err == ENETUNREACH) {
        code = ErrorCode::NotFound;
    }
#endif
    return make_error(code, std::string(what) + ": " + socket_error_text(err));
}

class TcpTransport final : public Transport {
public:
    TcpTransport(socket_t s, std::string endpoint) : socket_(s), endpoint_(std::move(endpoint)) {}
    TcpTransport(const TcpTransport&) = delete;
    TcpTransport& operator=(const TcpTransport&) = delete;
    TcpTransport(TcpTransport&&) = delete;
    TcpTransport& operator=(TcpTransport&&) = delete;
    ~TcpTransport() override { TcpTransport::close(); }

    Status write(std::string_view data, milliseconds timeout) override {
        if (socket_ == kInvalidSocket) {
            return make_error(ErrorCode::NotOpen);
        }
        while (!data.empty()) {
            pollfd_t pfd{};
            pfd.fd = socket_;
            pfd.events = POLLOUT;
            const int ready = poll_sockets(&pfd, 1, to_poll_ms(timeout));
            if (ready == 0) {
                return make_error(ErrorCode::Timeout, "write");
            }
            if (ready < 0) {
                if (interrupted(last_error())) {
                    continue;
                }
                return socket_error(last_error(), "poll");
            }
            if ((pfd.revents & (POLLERR | POLLHUP | POLLNVAL)) != 0) {
                return make_error(ErrorCode::Disconnected, endpoint_);
            }
#ifdef _WIN32
            const int n = ::send(socket_, data.data(),
                                 static_cast<int>(std::min<std::size_t>(data.size(), 65536)), 0);
#elif defined(MSG_NOSIGNAL)
            const auto n = ::send(socket_, data.data(), data.size(), MSG_NOSIGNAL);
#else
            const auto n = ::send(socket_, data.data(), data.size(), 0);
#endif
            if (n < 0) {
                const int err = last_error();
                if (interrupted(err) || would_block(err)) {
                    continue;
                }
                return socket_error(err, "send");
            }
            data.remove_prefix(static_cast<std::size_t>(n));
        }
        return Ok{};
    }

    Result<std::size_t> read_some(std::span<char> buffer, milliseconds timeout) override {
        if (socket_ == kInvalidSocket) {
            return make_error(ErrorCode::NotOpen);
        }
        if (buffer.empty()) {
            return make_error(ErrorCode::InvalidArgument, "empty buffer");
        }
        for (;;) {
            pollfd_t pfd{};
            pfd.fd = socket_;
            pfd.events = POLLIN;
            const int ready = poll_sockets(&pfd, 1, to_poll_ms(timeout));
            if (ready == 0) {
                return make_error(ErrorCode::Timeout, "read");
            }
            if (ready < 0) {
                if (interrupted(last_error())) {
                    continue;
                }
                return socket_error(last_error(), "poll");
            }
#ifdef _WIN32
            const int n = ::recv(socket_, buffer.data(),
                                 static_cast<int>(std::min<std::size_t>(buffer.size(), 65536)), 0);
#else
            const auto n = ::recv(socket_, buffer.data(), buffer.size(), 0);
#endif
            if (n > 0) {
                return static_cast<std::size_t>(n);
            }
            if (n == 0) {
                return make_error(ErrorCode::Disconnected, endpoint_);
            }
            const int err = last_error();
            if (interrupted(err) || would_block(err)) {
                continue;
            }
            return socket_error(err, "recv");
        }
    }

    void discard_input() noexcept override {
        if (socket_ == kInvalidSocket) {
            return;
        }
        std::array<char, 512> scratch{};
        for (int i = 0; i < 64; ++i) {
            pollfd_t pfd{};
            pfd.fd = socket_;
            pfd.events = POLLIN;
            if (poll_sockets(&pfd, 1, 0) <= 0) {
                return;
            }
#ifdef _WIN32
            const int n = ::recv(socket_, scratch.data(), static_cast<int>(scratch.size()), 0);
#else
            const auto n = ::recv(socket_, scratch.data(), scratch.size(), 0);
#endif
            if (n <= 0) {
                return;
            }
        }
    }

    void close() noexcept override {
        if (socket_ != kInvalidSocket) {
            close_socket(socket_);
            socket_ = kInvalidSocket;
        }
    }

    [[nodiscard]] bool is_open() const noexcept override { return socket_ != kInvalidSocket; }
    [[nodiscard]] std::string description() const override { return endpoint_; }

private:
    socket_t socket_;
    std::string endpoint_;
};

struct AddrInfoDeleter {
    void operator()(addrinfo* p) const noexcept { freeaddrinfo(p); }
};

Result<socket_t> connect_one(const addrinfo& ai, milliseconds timeout) {
    const socket_t s = ::socket(ai.ai_family, ai.ai_socktype, ai.ai_protocol);
    if (s == kInvalidSocket) {
        return socket_error(last_error(), "socket");
    }
    if (!set_nonblocking(s)) {
        const int err = last_error();
        close_socket(s);
        return socket_error(err, "nonblocking");
    }
    if (::connect(s, ai.ai_addr, static_cast<socklen_t>(ai.ai_addrlen)) != 0) {
        const int err = last_error();
        if (!would_block(err)) {
            close_socket(s);
            return socket_error(err, "connect");
        }
        pollfd_t pfd{};
        pfd.fd = s;
        pfd.events = POLLOUT;
        const int ready = poll_sockets(&pfd, 1, to_poll_ms(timeout));
        if (ready <= 0) {
            close_socket(s);
            return make_error(ErrorCode::Timeout, "connect");
        }
        int so_error = 0;
        socklen_t len = sizeof(so_error);
        // Winsock takes char*, POSIX void*: char* suits both.
        // NOLINTNEXTLINE(cppcoreguidelines-pro-type-reinterpret-cast)
        ::getsockopt(s, SOL_SOCKET, SO_ERROR, reinterpret_cast<char*>(&so_error), &len);
        if (so_error != 0) {
            close_socket(s);
            return socket_error(so_error, "connect");
        }
    }
    int one = 1;
    // NOLINTNEXTLINE(cppcoreguidelines-pro-type-reinterpret-cast): see getsockopt above
    ::setsockopt(s, IPPROTO_TCP, TCP_NODELAY, reinterpret_cast<const char*>(&one), sizeof(one));
    return s;
}

}  // namespace

Result<std::unique_ptr<Transport>> open_tcp(const std::string& host, std::uint16_t port,
                                            milliseconds timeout) {
    if (host.empty() || port == 0) {
        return make_error(ErrorCode::InvalidArgument, "invalid endpoint");
    }
    if (!ensure_winsock()) {
        return make_error(ErrorCode::IoError, "WSAStartup failed");
    }
    addrinfo hints{};
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    hints.ai_protocol = IPPROTO_TCP;
    addrinfo* raw = nullptr;
    const std::string service = std::to_string(port);
    if (getaddrinfo(host.c_str(), service.c_str(), &hints, &raw) != 0 || raw == nullptr) {
        return make_error(ErrorCode::NotFound, "cannot resolve " + host);
    }
    const std::unique_ptr<addrinfo, AddrInfoDeleter> list(raw);
    std::string endpoint = host;
    endpoint += ':';
    endpoint += service;
    Error last = make_error(ErrorCode::NotFound, host);
    for (const addrinfo* ai = list.get(); ai != nullptr; ai = ai->ai_next) {
        auto s = connect_one(*ai, timeout);
        if (s) {
            return std::unique_ptr<Transport>(std::make_unique<TcpTransport>(s.value(), endpoint));
        }
        last = std::move(s).error();
    }
    return last;
}

}  // namespace capo::transport
