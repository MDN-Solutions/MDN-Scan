#include "capo/diag/messages.hpp"

#include <string>

namespace capo::diag {

std::string explain_pt(const Error& e) {
    std::string msg;
    switch (e.code) {
        case ErrorCode::PermissionDenied:
            msg =
                "sem permissão para abrir a porta. No Linux, adicione o usuário ao grupo "
                "'dialout' (sudo usermod -aG dialout $USER) e entre de novo; no Windows, feche "
                "outros programas que estejam usando a porta";
            break;
        case ErrorCode::NotFound:
            msg =
                "porta ou endereço não encontrado. Confira o cabo ou o pareamento Bluetooth e "
                "atualize a lista de portas";
            break;
        case ErrorCode::NotAnElm327:
            msg = "o dispositivo não respondeu como um adaptador ELM327";
            break;
        case ErrorCode::UnableToConnect:
            msg =
                "o adaptador não conseguiu se comunicar com o veículo. Ligue a ignição "
                "(posição de marcha) e confira se o adaptador está bem encaixado no conector OBD";
            break;
        case ErrorCode::NoData:
            msg = "o veículo não respondeu a esta solicitação";
            break;
        case ErrorCode::Timeout:
            msg = "tempo de resposta esgotado";
            break;
        case ErrorCode::Disconnected:
            msg = "adaptador desconectado";
            break;
        case ErrorCode::BusError:
            msg = "erro na rede de comunicação do veículo";
            break;
        case ErrorCode::Rejected:
            msg = "operação bloqueada: esta versão só faz leitura";
            break;
        default:
            msg = "falha de comunicação";
            break;
    }
    if (!e.detail.empty()) {
        msg += " [" + std::string(to_string(e.code)) + ": " + e.detail + "]";
    }
    return msg;
}

}  // namespace capo::diag
