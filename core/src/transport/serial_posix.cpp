// Serial ports on Linux and macOS (termios). Windows: serial_win32.cpp.

#include "capo/transport/transport.hpp"

#include <dirent.h>
#include <fcntl.h>
#include <poll.h>
#include <sys/ioctl.h>
#include <termios.h>
#include <unistd.h>

#include <algorithm>
#include <array>
#include <cerrno>
#include <cstring>
#include <string>
#include <system_error>
#include <utility>

namespace capo::transport {
namespace {

using std::chrono::milliseconds;

std::string errno_text(int err) { return std::generic_category().message(err); }

Error errno_error(int err, std::string_view what) {
    ErrorCode code = ErrorCode::IoError;
    switch (err) {
        case EACCES:
        case EPERM:
            code = ErrorCode::PermissionDenied;
            break;
        case ENOENT:
        case ENODEV:
        case ENXIO:
            code = ErrorCode::NotFound;
            break;
        case EIO:
        case EPIPE:
        case EBADF:
            code = ErrorCode::Disconnected;
            break;
        default:
            break;
    }
    return make_error(code, std::string(what) + ": " + errno_text(err));
}

bool baud_constant(std::uint32_t baud, speed_t& out) {
    struct Entry {
        std::uint32_t rate;
        speed_t constant;
    };
    static constexpr auto kRates = std::to_array<Entry>({
        {.rate = 9600, .constant = B9600},
        {.rate = 19200, .constant = B19200},
        {.rate = 38400, .constant = B38400},
        {.rate = 57600, .constant = B57600},
        {.rate = 115200, .constant = B115200},
        {.rate = 230400, .constant = B230400},
#ifdef B500000
        {.rate = 500000, .constant = B500000},
#endif
#ifdef B1000000
        {.rate = 1000000, .constant = B1000000},
#endif
#ifdef B2000000
        {.rate = 2000000, .constant = B2000000},
#endif
    });
    for (const auto& e : kRates) {
        if (e.rate == baud) {
            out = e.constant;
            return true;
        }
    }
    return false;
}

int poll_timeout(milliseconds timeout) {
    return static_cast<int>(std::clamp<milliseconds::rep>(timeout.count(), 0, 600'000));
}

class PosixSerial final : public Transport {
public:
    PosixSerial(int fd, std::string path, std::uint32_t baud)
        : fd_(fd), path_(std::move(path)), baud_(baud) {}
    PosixSerial(const PosixSerial&) = delete;
    PosixSerial& operator=(const PosixSerial&) = delete;
    PosixSerial(PosixSerial&&) = delete;
    PosixSerial& operator=(PosixSerial&&) = delete;
    ~PosixSerial() override { PosixSerial::close(); }

    Status write(std::string_view data, milliseconds timeout) override {
        if (fd_ < 0) {
            return make_error(ErrorCode::NotOpen);
        }
        while (!data.empty()) {
            pollfd pfd{.fd = fd_, .events = POLLOUT, .revents = 0};
            const int ready = ::poll(&pfd, 1, poll_timeout(timeout));
            if (ready == 0) {
                return make_error(ErrorCode::Timeout, "write");
            }
            if (ready < 0) {
                if (errno == EINTR) {
                    continue;
                }
                return errno_error(errno, "poll");
            }
            if ((pfd.revents & (POLLERR | POLLHUP | POLLNVAL)) != 0) {
                return make_error(ErrorCode::Disconnected, path_);
            }
            const ssize_t n = ::write(fd_, data.data(), data.size());
            if (n < 0) {
                if (errno == EINTR || errno == EAGAIN) {
                    continue;
                }
                return errno_error(errno, "write");
            }
            data.remove_prefix(static_cast<std::size_t>(n));
        }
        return Ok{};
    }

    Result<std::size_t> read_some(std::span<char> buffer, milliseconds timeout) override {
        if (fd_ < 0) {
            return make_error(ErrorCode::NotOpen);
        }
        if (buffer.empty()) {
            return make_error(ErrorCode::InvalidArgument, "empty buffer");
        }
        for (;;) {
            pollfd pfd{.fd = fd_, .events = POLLIN, .revents = 0};
            const int ready = ::poll(&pfd, 1, poll_timeout(timeout));
            if (ready == 0) {
                return make_error(ErrorCode::Timeout, "read");
            }
            if (ready < 0) {
                if (errno == EINTR) {
                    continue;
                }
                return errno_error(errno, "poll");
            }
            if ((pfd.revents & POLLIN) == 0 &&
                (pfd.revents & (POLLERR | POLLHUP | POLLNVAL)) != 0) {
                return make_error(ErrorCode::Disconnected, path_);
            }
            const ssize_t n = ::read(fd_, buffer.data(), buffer.size());
            if (n > 0) {
                return static_cast<std::size_t>(n);
            }
            if (n == 0) {
                // poll() said readable but nothing came: the device went away.
                return make_error(ErrorCode::Disconnected, path_);
            }
            if (errno == EINTR || errno == EAGAIN) {
                continue;
            }
            return errno_error(errno, "read");
        }
    }

    void discard_input() noexcept override {
        if (fd_ >= 0) {
            ::tcflush(fd_, TCIFLUSH);
        }
    }

    void close() noexcept override {
        if (fd_ >= 0) {
            ::close(fd_);
            fd_ = -1;
        }
    }

    [[nodiscard]] bool is_open() const noexcept override { return fd_ >= 0; }

    [[nodiscard]] std::string description() const override {
        return path_ + " @ " + std::to_string(baud_);
    }

private:
    int fd_;
    std::string path_;
    std::uint32_t baud_;
};

}  // namespace

std::vector<SerialPortInfo> list_serial_ports() {
    std::vector<SerialPortInfo> ports;
#ifdef __APPLE__
    constexpr auto kPrefixes = std::to_array<std::string_view>(
        {"cu.usbserial", "cu.usbmodem", "cu.SLAB", "cu.wch", "cu.OBD", "cu.Bluetooth"});
#else
    // Built-in ttyS UARTs are left out: Linux creates dozens of them whether or not
    // the hardware exists, and OBD adapters are USB or Bluetooth. They can still
    // be opened by name.
    constexpr auto kPrefixes = std::to_array<std::string_view>({"ttyUSB", "ttyACM", "rfcomm"});
#endif
    DIR* dir = ::opendir("/dev");
    if (dir == nullptr) {
        return ports;
    }
    // readdir() is only unsafe when threads share one DIR stream; this one is
    // local. readdir_r() is deprecated (POSIX.1-2024).
    // NOLINTNEXTLINE(concurrency-mt-unsafe)
    while (const dirent* entry = ::readdir(dir)) {
        // NOLINTNEXTLINE(cppcoreguidelines-pro-bounds-array-to-pointer-decay): C API field
        const std::string_view name = entry->d_name;
        for (const auto prefix : kPrefixes) {
            if (name.starts_with(prefix)) {
                SerialPortInfo info{.path = "/dev/" + std::string(name), .description = {}};
#ifndef __APPLE__
                if (prefix == "rfcomm") {
                    info.description = "Bluetooth (SPP)";
                } else {
                    info.description = "USB serial";
                }
#endif
                ports.push_back(std::move(info));
                break;
            }
        }
    }
    ::closedir(dir);
    std::ranges::sort(ports, {}, &SerialPortInfo::path);
    return ports;
}

Result<std::unique_ptr<Transport>> open_serial(const std::string& path, std::uint32_t baud_rate) {
    if (path.empty() || path.find('\0') != std::string::npos) {
        return make_error(ErrorCode::InvalidArgument, "empty port name");
    }
    speed_t speed{};
    if (!baud_constant(baud_rate, speed)) {
        return make_error(ErrorCode::InvalidArgument,
                          "unsupported baud rate " + std::to_string(baud_rate));
    }
    // NOLINTNEXTLINE(cppcoreguidelines-pro-type-vararg,hicpp-vararg)
    const int fd = ::open(path.c_str(), O_RDWR | O_NOCTTY | O_NONBLOCK | O_CLOEXEC);
    if (fd < 0) {
        return errno_error(errno, path);
    }
    auto fail = [fd, &path](int err) -> Error {
        ::close(fd);
        return errno_error(err, path);
    };
    if (::isatty(fd) == 0) {
        return fail(ENOTTY);
    }
    // Exclusive access: another program must not interleave commands with ours.
    // NOLINTNEXTLINE(cppcoreguidelines-pro-type-vararg,hicpp-vararg)
    ::ioctl(fd, TIOCEXCL);

    termios tio{};
    if (::tcgetattr(fd, &tio) != 0) {
        return fail(errno);
    }
    ::cfmakeraw(&tio);
    tio.c_cflag |= (CLOCAL | CREAD);
    tio.c_cflag &= ~static_cast<tcflag_t>(CSTOPB | PARENB | CSIZE);
    tio.c_cflag |= CS8;
#ifdef CRTSCTS
    tio.c_cflag &= ~static_cast<tcflag_t>(CRTSCTS);
#endif
    tio.c_iflag &= ~static_cast<tcflag_t>(IXON | IXOFF | IXANY);
    tio.c_cc[VMIN] = 0;
    tio.c_cc[VTIME] = 0;
    if (::cfsetispeed(&tio, speed) != 0 || ::cfsetospeed(&tio, speed) != 0 ||
        ::tcsetattr(fd, TCSANOW, &tio) != 0) {
        return fail(errno);
    }
    ::tcflush(fd, TCIOFLUSH);
    return std::unique_ptr<Transport>(std::make_unique<PosixSerial>(fd, path, baud_rate));
}

}  // namespace capo::transport
