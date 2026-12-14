#pragma once

#include <cstdint>
#include <string>
#include <utility>
#include <variant>

namespace capo {

/// Error categories reported by the diagnostic core. The UI maps each one to a
/// message for the mechanic; `Error::detail` carries the technical detail.
enum class ErrorCode : std::uint8_t {
    InvalidArgument,     ///< Bad parameter (port name, request bytes...).
    NotOpen,             ///< Transport closed or never opened.
    PermissionDenied,    ///< The OS refused access to the port (Linux: dialout group).
    NotFound,            ///< Port or host does not exist.
    IoError,             ///< Other operating system error.
    Timeout,             ///< No complete answer within the time limit.
    Disconnected,        ///< Adapter unplugged / connection closed.
    NotAnElm327,         ///< Something answered, but not an ELM327-compatible adapter.
    AdapterError,        ///< The adapter reported an error ("?", "BUFFER FULL"...).
    UnableToConnect,     ///< The adapter could not talk to the vehicle (ignition off?).
    BusError,            ///< CAN/bus error reported by the adapter.
    NoData,              ///< The vehicle did not answer this request.
    UnexpectedResponse,  ///< Malformed answer or answer to another request.
    NegativeResponse,    ///< The ECU answered with a negative response (7F).
    Rejected,            ///< Request refused by the safety policy (write operations).
};

[[nodiscard]] const char* to_string(ErrorCode code) noexcept;

struct Error {
    ErrorCode code;
    std::string detail;
};

/// Minimal C++20 stand-in for std::expected: either a value or an Error.
template <typename T>
class [[nodiscard]] Result {
public:
    // NOLINTNEXTLINE(google-explicit-constructor,hicpp-explicit-conversions)
    Result(T value) : data_(std::in_place_index<0>, std::move(value)) {}
    // NOLINTNEXTLINE(google-explicit-constructor,hicpp-explicit-conversions)
    Result(Error error) : data_(std::in_place_index<1>, std::move(error)) {}

    [[nodiscard]] bool ok() const noexcept { return data_.index() == 0; }
    explicit operator bool() const noexcept { return ok(); }

    [[nodiscard]] T& value() & { return std::get<0>(data_); }
    [[nodiscard]] const T& value() const& { return std::get<0>(data_); }
    [[nodiscard]] T&& value() && { return std::get<0>(std::move(data_)); }
    [[nodiscard]] const Error& error() const& { return std::get<1>(data_); }
    [[nodiscard]] Error&& error() && { return std::get<1>(std::move(data_)); }

    T* operator->() { return &value(); }
    const T* operator->() const { return &value(); }

private:
    std::variant<T, Error> data_;
};

struct Ok {};
using Status = Result<Ok>;

[[nodiscard]] inline Error make_error(ErrorCode code, std::string detail = {}) {
    return Error{.code = code, .detail = std::move(detail)};
}

}  // namespace capo
