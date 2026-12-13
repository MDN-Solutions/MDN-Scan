// Serial ports on Windows (Win32 API). POSIX: serial_posix.cpp.

#include "capo/transport/transport.hpp"

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

#include <algorithm>
#include <array>
#include <string>
#include <utility>

namespace capo::transport {
namespace {

using std::chrono::milliseconds;

Error win_error(DWORD err, const std::string& what) {
    ErrorCode code = ErrorCode::IoError;
    switch (err) {
        case ERROR_ACCESS_DENIED:
        case ERROR_SHARING_VIOLATION:
            code = ErrorCode::PermissionDenied;  // usually: port already open elsewhere
            break;
        case ERROR_FILE_NOT_FOUND:
        case ERROR_PATH_NOT_FOUND:
            code = ErrorCode::NotFound;
            break;
        case ERROR_DEVICE_REMOVED:
        case ERROR_BAD_COMMAND:
        case ERROR_GEN_FAILURE:
        case ERROR_OPERATION_ABORTED:
        case ERROR_INVALID_HANDLE:
            code = ErrorCode::Disconnected;
            break;
        default:
            break;
    }
    return make_error(code, what + ": Windows error " + std::to_string(err));
}

DWORD to_dword_ms(milliseconds timeout) {
    return static_cast<DWORD>(std::clamp<milliseconds::rep>(timeout.count(), 1, 600'000));
}

class WinSerial final : public Transport {
public:
    WinSerial(HANDLE handle, std::string name, std::uint32_t baud)
        : handle_(handle), name_(std::move(name)), baud_(baud) {}
    WinSerial(const WinSerial&) = delete;
    WinSerial& operator=(const WinSerial&) = delete;
    WinSerial(WinSerial&&) = delete;
    WinSerial& operator=(WinSerial&&) = delete;
    ~WinSerial() override { WinSerial::close(); }

    Status write(std::string_view data, milliseconds timeout) override {
        if (handle_ == INVALID_HANDLE_VALUE) {
            return make_error(ErrorCode::NotOpen);
        }
        COMMTIMEOUTS t{};
        t.ReadIntervalTimeout = MAXDWORD;
        t.ReadTotalTimeoutMultiplier = MAXDWORD;
        t.ReadTotalTimeoutConstant = 1;
        t.WriteTotalTimeoutConstant = to_dword_ms(timeout);
        if (SetCommTimeouts(handle_, &t) == 0) {
            return win_error(GetLastError(), name_);
        }
        while (!data.empty()) {
            DWORD written = 0;
            const auto chunk = static_cast<DWORD>(std::min<std::size_t>(data.size(), 4096));
            if (WriteFile(handle_, data.data(), chunk, &written, nullptr) == 0) {
                return win_error(GetLastError(), name_);
            }
            if (written == 0) {
                return make_error(ErrorCode::Timeout, "write");
            }
            data.remove_prefix(written);
        }
        return Ok{};
    }

    Result<std::size_t> read_some(std::span<char> buffer, milliseconds timeout) override {
        if (handle_ == INVALID_HANDLE_VALUE) {
            return make_error(ErrorCode::NotOpen);
        }
        if (buffer.empty()) {
            return make_error(ErrorCode::InvalidArgument, "empty buffer");
        }
        // MAXDWORD/MAXDWORD/constant: return as soon as any byte arrives, or
        // after `timeout` with zero bytes.
        COMMTIMEOUTS t{};
        t.ReadIntervalTimeout = MAXDWORD;
        t.ReadTotalTimeoutMultiplier = MAXDWORD;
        t.ReadTotalTimeoutConstant = to_dword_ms(timeout);
        t.WriteTotalTimeoutConstant = 1000;
        if (SetCommTimeouts(handle_, &t) == 0) {
            return win_error(GetLastError(), name_);
        }
        DWORD got = 0;
        const auto size = static_cast<DWORD>(std::min<std::size_t>(buffer.size(), 65536));
        if (ReadFile(handle_, buffer.data(), size, &got, nullptr) == 0) {
            return win_error(GetLastError(), name_);
        }
        if (got == 0) {
            // A removed USB adapter often keeps "succeeding" with zero bytes:
            // check that the device is still there.
            DWORD errors = 0;
            COMSTAT stat{};
            if (ClearCommError(handle_, &errors, &stat) == 0) {
                return win_error(GetLastError(), name_);
            }
            return make_error(ErrorCode::Timeout, "read");
        }
        return static_cast<std::size_t>(got);
    }

    void discard_input() noexcept override {
        if (handle_ != INVALID_HANDLE_VALUE) {
            PurgeComm(handle_, PURGE_RXCLEAR);
        }
    }

    void close() noexcept override {
        if (handle_ != INVALID_HANDLE_VALUE) {
            CloseHandle(handle_);
            handle_ = INVALID_HANDLE_VALUE;
        }
    }

    [[nodiscard]] bool is_open() const noexcept override {
        return handle_ != INVALID_HANDLE_VALUE;
    }

    [[nodiscard]] std::string description() const override {
        return name_ + " @ " + std::to_string(baud_);
    }

private:
    HANDLE handle_;
    std::string name_;
    std::uint32_t baud_;
};

}  // namespace

std::vector<SerialPortInfo> list_serial_ports() {
    std::vector<SerialPortInfo> ports;
    HKEY key = nullptr;
    if (RegOpenKeyExA(HKEY_LOCAL_MACHINE, "HARDWARE\\DEVICEMAP\\SERIALCOMM", 0, KEY_READ, &key) !=
        ERROR_SUCCESS) {
        return ports;
    }
    for (DWORD index = 0;; ++index) {
        std::array<char, 256> value_name{};
        std::array<char, 256> data{};
        auto name_size = static_cast<DWORD>(value_name.size());
        auto data_size = static_cast<DWORD>(data.size() - 1);
        DWORD type = 0;
        const LONG rc = RegEnumValueA(key, index, value_name.data(), &name_size, nullptr, &type,
                                      reinterpret_cast<LPBYTE>(data.data()), &data_size);
        if (rc == ERROR_NO_MORE_ITEMS) {
            break;
        }
        if (rc != ERROR_SUCCESS || type != REG_SZ) {
            continue;
        }
        const std::string device(value_name.data(), name_size);
        std::string description;
        if (device.find("BthModem") != std::string::npos) {
            description = "Bluetooth (SPP)";
        } else if (device.find("VCP") != std::string::npos ||
                   device.find("Silabser") != std::string::npos ||
                   device.find("USBSER") != std::string::npos ||
                   device.find("CH34") != std::string::npos ||
                   device.find("Prolific") != std::string::npos) {
            description = "USB serial";
        }
        ports.push_back({.path = std::string(data.data()), .description = description});
    }
    RegCloseKey(key);
    std::ranges::sort(ports, [](const SerialPortInfo& a, const SerialPortInfo& b) {
        // COM2 before COM10.
        if (a.path.size() != b.path.size()) {
            return a.path.size() < b.path.size();
        }
        return a.path < b.path;
    });
    return ports;
}

Result<std::unique_ptr<Transport>> open_serial(const std::string& path, std::uint32_t baud_rate) {
    if (path.empty() || path.find('\0') != std::string::npos) {
        return make_error(ErrorCode::InvalidArgument, "empty port name");
    }
    // "\\.\COM10" is required for ports above COM9 and works for all of them.
    const std::string device = path.starts_with("\\\\.\\") ? path : "\\\\.\\" + path;
    HANDLE handle = CreateFileA(device.c_str(), GENERIC_READ | GENERIC_WRITE, 0, nullptr,
                                OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (handle == INVALID_HANDLE_VALUE) {
        return win_error(GetLastError(), path);
    }
    DCB dcb{};
    dcb.DCBlength = sizeof(dcb);
    if (GetCommState(handle, &dcb) == 0) {
        const DWORD err = GetLastError();
        CloseHandle(handle);
        return win_error(err, path);
    }
    dcb.BaudRate = baud_rate;
    dcb.ByteSize = 8;
    dcb.Parity = NOPARITY;
    dcb.StopBits = ONESTOPBIT;
    dcb.fBinary = TRUE;
    dcb.fParity = FALSE;
    dcb.fOutxCtsFlow = FALSE;
    dcb.fOutxDsrFlow = FALSE;
    dcb.fDtrControl = DTR_CONTROL_ENABLE;
    dcb.fRtsControl = RTS_CONTROL_ENABLE;
    dcb.fOutX = FALSE;
    dcb.fInX = FALSE;
    dcb.fNull = FALSE;
    dcb.fAbortOnError = FALSE;
    if (SetCommState(handle, &dcb) == 0) {
        const DWORD err = GetLastError();
        CloseHandle(handle);
        return win_error(err, path);
    }
    PurgeComm(handle, PURGE_RXCLEAR | PURGE_TXCLEAR);
    return std::unique_ptr<Transport>(std::make_unique<WinSerial>(handle, path, baud_rate));
}

}  // namespace capo::transport
