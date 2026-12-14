#pragma once

#include "capo/result.hpp"

#include <chrono>
#include <cstddef>
#include <cstdint>
#include <memory>
#include <span>
#include <string>
#include <string_view>
#include <vector>

namespace capo::transport {

/// Byte stream to a diagnostic adapter (serial port, Bluetooth SPP or TCP).
///
/// Not thread-safe: one thread owns a transport. Every call is bounded by a
/// timeout, so an unplugged adapter never blocks the caller forever.
class Transport {
public:
    Transport() = default;
    Transport(const Transport&) = delete;
    Transport& operator=(const Transport&) = delete;
    Transport(Transport&&) = delete;
    Transport& operator=(Transport&&) = delete;
    virtual ~Transport() = default;

    /// Writes all of `data` or fails.
    virtual Status write(std::string_view data, std::chrono::milliseconds timeout) = 0;

    /// Waits up to `timeout` for data and reads what is available (at least one
    /// byte on success). Returns ErrorCode::Timeout if nothing arrived.
    virtual Result<std::size_t> read_some(std::span<char> buffer,
                                          std::chrono::milliseconds timeout) = 0;

    /// Drops any bytes already received but not read.
    virtual void discard_input() noexcept = 0;

    virtual void close() noexcept = 0;
    [[nodiscard]] virtual bool is_open() const noexcept = 0;

    /// Human readable description, e.g. "/dev/ttyUSB0 @ 38400" or "192.168.0.10:35000".
    [[nodiscard]] virtual std::string description() const = 0;
};

struct SerialPortInfo {
    std::string path;         ///< "/dev/ttyUSB0", "COM3"...
    std::string description;  ///< Extra information when the OS provides it.
};

/// Serial ports present on this computer (USB-serial adapters, Bluetooth SPP
/// ports and built-in ports). The list may include ports that are not ELM327.
[[nodiscard]] std::vector<SerialPortInfo> list_serial_ports();

/// Opens a serial port in raw 8N1 mode without flow control.
[[nodiscard]] Result<std::unique_ptr<Transport>> open_serial(const std::string& path,
                                                             std::uint32_t baud_rate);

/// Connects to a TCP endpoint (Wi-Fi ELM327 adapters, usually 192.168.0.10:35000).
[[nodiscard]] Result<std::unique_ptr<Transport>> open_tcp(const std::string& host,
                                                          std::uint16_t port,
                                                          std::chrono::milliseconds timeout);

/// Parses "host:port". Returns InvalidArgument when malformed.
[[nodiscard]] Result<std::pair<std::string, std::uint16_t>> parse_endpoint(std::string_view text);

}  // namespace capo::transport
