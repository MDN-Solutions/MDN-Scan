#include "capo/result.hpp"

namespace capo {

const char* to_string(ErrorCode code) noexcept {
    switch (code) {
        case ErrorCode::InvalidArgument:
            return "invalid_argument";
        case ErrorCode::NotOpen:
            return "not_open";
        case ErrorCode::PermissionDenied:
            return "permission_denied";
        case ErrorCode::NotFound:
            return "not_found";
        case ErrorCode::IoError:
            return "io_error";
        case ErrorCode::Timeout:
            return "timeout";
        case ErrorCode::Disconnected:
            return "disconnected";
        case ErrorCode::NotAnElm327:
            return "not_an_elm327";
        case ErrorCode::AdapterError:
            return "adapter_error";
        case ErrorCode::UnableToConnect:
            return "unable_to_connect";
        case ErrorCode::BusError:
            return "bus_error";
        case ErrorCode::NoData:
            return "no_data";
        case ErrorCode::UnexpectedResponse:
            return "unexpected_response";
        case ErrorCode::NegativeResponse:
            return "negative_response";
        case ErrorCode::Rejected:
            return "rejected";
    }
    return "unknown";
}

}  // namespace capo
