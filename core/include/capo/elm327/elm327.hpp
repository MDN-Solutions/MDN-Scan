#pragma once

#include "capo/elm327/response.hpp"
#include "capo/result.hpp"
#include "capo/transport/transport.hpp"

#include <chrono>
#include <cstdint>
#include <memory>
#include <optional>
#include <span>
#include <string>
#include <vector>

namespace capo::elm327 {

struct AdapterInfo {
    std::string identity;     ///< Answer to AT I, e.g. "ELM327 v1.5" (clones often lie here).
    std::string description;  ///< Answer to AT @1 when supported.
    std::optional<double> battery_voltage;  ///< AT RV, volts at the OBD connector (pin 16).
};

struct Options {
    std::chrono::milliseconds command_timeout{2000};  ///< AT commands.
    std::chrono::milliseconds reset_timeout{4000};    ///< AT Z (some clones take ~2 s).
    std::chrono::milliseconds request_timeout{6000};  ///< OBD requests.
    std::chrono::milliseconds search_timeout{25000};  ///< First request: protocol search.
    std::size_t max_response_bytes = 32 * 1024;       ///< Guards against runaway output.
};

/// Services this build is allowed to send: read-only OBD-II services.
/// 0x04 (clear DTCs), 0x08 (on-board test control) and every UDS/KWP write,
/// routine or programming service are refused with ErrorCode::Rejected.
[[nodiscard]] bool is_allowed_service(std::uint8_t service) noexcept;

/// Driver for ELM327-compatible adapters (ELM327 and its clones, STN11xx/STN21xx).
///
/// Not thread-safe: use it from one worker thread. Every operation is bounded
/// by a timeout; after a timeout the adapter is interrupted and resynchronised
/// so the next command starts clean.
class Elm327 {
public:
    explicit Elm327(std::unique_ptr<transport::Transport> transport, Options options = {});

    /// Resets and configures the adapter (echo off, headers on, automatic protocol).
    Result<AdapterInfo> initialize();

    /// Wakes the vehicle bus (protocol search) and records the protocol in use.
    /// Fails with UnableToConnect/NoData when the ignition is off or the vehicle
    /// does not answer.
    Result<Protocol> connect_vehicle();

    /// Sends one OBD-II request (e.g. {0x01, 0x0C}) and returns every ECU answer.
    /// Requests are checked against is_allowed_service() first.
    Result<std::vector<EcuMessage>> request(std::span<const std::uint8_t> bytes);

    /// AT RV: voltage at the diagnostic connector.
    Result<double> read_battery_voltage();

    [[nodiscard]] Protocol protocol() const noexcept { return protocol_; }
    [[nodiscard]] bool vehicle_connected() const noexcept { return protocol_ != Protocol::Unknown; }
    [[nodiscard]] bool is_open() const noexcept;
    [[nodiscard]] std::string transport_description() const;
    void close() noexcept;

    /// Sends a command and returns the raw text before the '>' prompt, with
    /// the echo removed. Exposed for tests; AT commands only come from this class.
    Result<std::string> exchange(std::string_view command, std::chrono::milliseconds timeout);

private:
    Result<std::string> expect_ok(std::string_view command);
    void resynchronise() noexcept;

    std::unique_ptr<transport::Transport> transport_;
    Options options_;
    Protocol protocol_ = Protocol::Unknown;
    bool needs_resync_ = false;
};

/// Baud rates tried when detecting a serial adapter, most common first.
[[nodiscard]] std::span<const std::uint32_t> candidate_baud_rates() noexcept;

struct SerialAdapter {
    std::unique_ptr<Elm327> elm;
    AdapterInfo info;
    std::uint32_t baud_rate = 0;
};

/// Opens a serial port and finds the baud rate the adapter answers on (or uses
/// `baud_rate` if given). Fails with NotAnElm327 if nothing ELM-like answers.
[[nodiscard]] Result<SerialAdapter> open_serial_adapter(const std::string& port,
                                                        std::optional<std::uint32_t> baud_rate,
                                                        Options options = {});

/// Connects to a Wi-Fi/TCP adapter and initializes it.
[[nodiscard]] Result<SerialAdapter> open_tcp_adapter(const std::string& endpoint,
                                                     Options options = {});

}  // namespace capo::elm327
