// mdn-scan: command-line diagnostic tool. Used for bench and vehicle tests
// before the Godot interface is packaged, and by the integration tests.
// Read-only: this build never clears codes or writes to the vehicle.

#include "capo/diag/messages.hpp"
#include "capo/diag/scan.hpp"
#include "capo/elm327/elm327.hpp"
#include "capo/obd/obd.hpp"
#include "capo/transport/transport.hpp"
#include "capo/version.hpp"

#include <atomic>
#include <charconv>
#include <chrono>
#include <csignal>
#include <cstddef>
#include <cstdio>
#include <cstdlib>
#include <fstream>
#include <iostream>
#include <optional>
#include <span>
#include <string>
#include <string_view>
#include <thread>
#include <vector>

namespace {

constexpr std::string_view kUsage =
    "Uso: mdn-scan <comando> [opções]\n"
    "\n"
    "MDN Scan - diagnóstico automotivo offline (somente leitura).\n"
    "\n"
    "Comandos:\n"
    "  ports                 Lista as portas seriais (USB e Bluetooth)\n"
    "  detect   <conexão>    Detecta o adaptador ELM327 e mede a tensão da bateria\n"
    "  scan     <conexão>    Diagnóstico completo: VIN, luz de injeção, códigos de falha\n"
    "                        (armazenados, pendentes, permanentes) e dados dos sensores\n"
    "  live     <conexão>    Dados em tempo real\n"
    "\n"
    "Conexão:\n"
    "  --port <porta>        Porta serial: /dev/ttyUSB0, /dev/rfcomm0, COM3...\n"
    "  --baud <taxa>         Taxa fixa (padrão: detecção automática)\n"
    "  --tcp <host:porta>    Adaptador Wi-Fi (geralmente 192.168.0.10:35000)\n"
    "\n"
    "Opções:\n"
    "  --json                Saída em JSON\n"
    "  --output <arquivo>    Salva o resultado do scan em JSON (evidência técnica)\n"
    "  --pids <lista>        live: PIDs em hexadecimal, ex.: 0C,0D,05 (padrão: 0C,0D,05,0B,11,42)\n"
    "  --interval <ms>       live: intervalo entre leituras (padrão: 500)\n"
    "  --count <n>           live: número de ciclos (padrão: até Ctrl+C)\n"
    "  --version, --help\n";

std::atomic<bool> g_stop{false};

// Pads to `width` visible characters (UTF-8 aware: accented letters count once).
std::string pad(std::string_view text, std::size_t width) {
    std::size_t chars = 0;
    for (const char c : text) {
        if ((static_cast<unsigned char>(c) & 0xC0U) != 0x80U) {
            ++chars;
        }
    }
    std::string out(text);
    if (chars < width) {
        out.append(width - chars, ' ');
    }
    return out;
}

extern "C" void on_signal(int /*signal*/) { g_stop.store(true); }

struct Args {
    std::string command;
    std::optional<std::string> port;
    std::optional<std::uint32_t> baud;
    std::optional<std::string> tcp;
    std::optional<std::string> output;
    std::vector<std::uint8_t> pids;
    int interval_ms = 500;
    std::optional<long> count;
    bool json = false;
};

template <typename T>
bool parse_number(std::string_view text, T& out, int base = 10) {
    const auto [end, ec] = std::from_chars(text.data(), text.data() + text.size(), out, base);
    return ec == std::errc{} && end == text.data() + text.size();
}

std::optional<Args> parse_args(std::span<char*> argv, std::string& error) {
    Args a;
    for (std::size_t i = 1; i < argv.size(); ++i) {
        const std::string_view arg = argv[i];
        auto value = [&]() -> std::optional<std::string_view> {
            if (i + 1 >= argv.size()) {
                error = std::string(arg) + " precisa de um valor";
                return std::nullopt;
            }
            return std::string_view(argv[++i]);
        };
        if (arg == "--port") {
            auto v = value();
            if (!v) {
                return std::nullopt;
            }
            a.port = std::string(*v);
        } else if (arg == "--baud") {
            auto v = value();
            std::uint32_t b = 0;
            if (!v || !parse_number(*v, b)) {
                error = "taxa inválida";
                return std::nullopt;
            }
            a.baud = b;
        } else if (arg == "--tcp") {
            auto v = value();
            if (!v) {
                return std::nullopt;
            }
            a.tcp = std::string(*v);
        } else if (arg == "--output") {
            auto v = value();
            if (!v) {
                return std::nullopt;
            }
            a.output = std::string(*v);
        } else if (arg == "--pids") {
            auto v = value();
            if (!v) {
                return std::nullopt;
            }
            std::string_view list = *v;
            while (!list.empty()) {
                const auto comma = list.find(',');
                const auto item = list.substr(0, comma);
                unsigned pid = 0;
                if (!parse_number(item, pid, 16) || pid > 0xFF) {
                    error = "PID inválido: " + std::string(item);
                    return std::nullopt;
                }
                a.pids.push_back(static_cast<std::uint8_t>(pid));
                list = comma == std::string_view::npos ? std::string_view{}
                                                       : list.substr(comma + 1);
            }
        } else if (arg == "--interval") {
            auto v = value();
            if (!v || !parse_number(*v, a.interval_ms) || a.interval_ms < 0 ||
                a.interval_ms > 60000) {
                error = "intervalo inválido";
                return std::nullopt;
            }
        } else if (arg == "--count") {
            auto v = value();
            long n = 0;
            if (!v || !parse_number(*v, n) || n <= 0) {
                error = "contagem inválida";
                return std::nullopt;
            }
            a.count = n;
        } else if (arg == "--json") {
            a.json = true;
        } else if (!arg.starts_with("-") && a.command.empty()) {
            a.command = std::string(arg);
        } else {
            error = "opção desconhecida: " + std::string(arg);
            return std::nullopt;
        }
    }
    return a;
}

capo::Result<capo::elm327::SerialAdapter> connect(const Args& a) {
    if (a.tcp) {
        return capo::elm327::open_tcp_adapter(*a.tcp);
    }
    if (a.port) {
        return capo::elm327::open_serial_adapter(*a.port, a.baud);
    }
    return capo::make_error(capo::ErrorCode::InvalidArgument, "informe --port ou --tcp");
}

int fail(const capo::Error& e) {
    std::cerr << "Erro: " << capo::diag::explain_pt(e) << '\n';
    return EXIT_FAILURE;
}

int cmd_ports() {
    const auto ports = capo::transport::list_serial_ports();
    if (ports.empty()) {
        std::cout << "Nenhuma porta serial encontrada. Conecte o adaptador USB ou pareie o "
                     "Bluetooth.\n";
        return EXIT_SUCCESS;
    }
    for (const auto& p : ports) {
        std::cout << p.path;
        if (!p.description.empty()) {
            std::cout << "  (" << p.description << ')';
        }
        std::cout << '\n';
    }
    return EXIT_SUCCESS;
}

void print_adapter(const capo::elm327::SerialAdapter& adapter) {
    std::cout << "Adaptador:   " << adapter.info.identity;
    if (!adapter.info.description.empty()) {
        std::cout << " - " << adapter.info.description;
    }
    std::cout << "\nConexão:     " << adapter.elm->transport_description() << '\n';
    if (adapter.info.battery_voltage) {
        std::printf("Bateria:     %.1f V\n", *adapter.info.battery_voltage);
    }
}

int cmd_detect(const Args& a) {
    auto adapter = connect(a);
    if (!adapter) {
        return fail(adapter.error());
    }
    print_adapter(adapter.value());
    return EXIT_SUCCESS;
}

void print_report(const capo::diag::ScanReport& r) {
    std::cout << "Protocolo:   " << r.protocol << '\n';
    if (r.vin) {
        std::cout << "VIN (chassi): " << *r.vin;
        if (r.vin_info) {
            if (!r.vin_info->manufacturer.empty()) {
                std::cout << " - " << r.vin_info->manufacturer;
            }
            if (r.vin_info->model_year) {
                std::cout << " - ano-modelo pelo VIN: " << *r.vin_info->model_year;
                if (r.vin_info->model_year_alternative) {
                    std::cout << " ou " << *r.vin_info->model_year_alternative
                              << " (confira no documento)";
                }
            }
        }
        std::cout << '\n';
    } else {
        std::cout << "VIN (chassi): não informado pelo veículo\n";
    }
    for (const auto& e : r.ecu_info) {
        if (e.key == "calibration_id") {
            std::cout << "Calibração:  " << e.value << " (ECU " << e.ecu << ")\n";
        } else if (e.key == "ecu_name") {
            std::cout << "Módulo:      " << e.value << " (ECU " << e.ecu << ")\n";
        }
    }
    if (r.mil_on) {
        std::cout << "Luz de injeção (MIL): " << (*r.mil_on ? "ACESA" : "apagada")
                  << "  - códigos confirmados informados: " << r.dtc_count_reported << '\n';
    }
    std::cout << "\nCódigos de falha:\n";
    if (r.dtcs.empty()) {
        std::cout << "  Nenhum código encontrado.\n";
    }
    for (const auto& d : r.dtcs) {
        std::cout << "  " << d.code << "  [" << capo::obd::kind_name_pt(d.kind) << ", ECU "
                  << d.ecu << "]  ";
        if (d.description) {
            std::cout << *d.description;
        } else if (d.origin == capo::dtc::CodeOrigin::ManufacturerSpecific) {
            std::cout << "Código específico do fabricante - consulte a documentação do fabricante";
        } else {
            std::cout << "Descrição não disponível na base offline";
        }
        std::cout << '\n';
    }
    std::cout << "\nDados dos sensores:\n";
    for (const auto& rd : r.readings) {
        std::cout << "  " << pad(rd.name, 48) << std::flush;
        if (rd.value) {
            std::printf(" %10.2f %s", *rd.value, rd.unit.c_str());
        } else {
            std::printf(" (bruto: %s)", rd.raw_hex.c_str());
        }
        std::fflush(stdout);
        std::cout << "  [ECU " << rd.ecu << "]\n";
    }
    if (!r.warnings.empty()) {
        std::cout << "\nAvisos (etapas não concluídas):\n";
        for (const auto& w : r.warnings) {
            std::cout << "  - " << w << '\n';
        }
    }
}

int cmd_scan(const Args& a) {
    auto adapter = connect(a);
    if (!adapter) {
        return fail(adapter.error());
    }
    if (!a.json) {
        print_adapter(adapter.value());
    }
    auto progress = [&a](std::string_view step) {
        if (!a.json) {
            std::cerr << "... " << step << '\n';
        }
    };
    auto report = capo::diag::run_scan(*adapter.value().elm, adapter.value().info, progress);
    if (!report) {
        return fail(report.error());
    }
    const std::string json = capo::diag::to_json(report.value());
    if (a.output) {
        std::ofstream f(*a.output, std::ios::binary);
        f << json << '\n';
        if (!f) {
            std::cerr << "Erro: não foi possível gravar " << *a.output << '\n';
            return EXIT_FAILURE;
        }
    }
    if (a.json) {
        std::cout << json << '\n';
    } else {
        print_report(report.value());
    }
    return EXIT_SUCCESS;
}

int cmd_live(const Args& a) {
    auto adapter = connect(a);
    if (!adapter) {
        return fail(adapter.error());
    }
    auto& elm = *adapter.value().elm;
    if (auto p = elm.connect_vehicle(); !p) {
        return fail(p.error());
    }
    std::vector<std::uint8_t> pids = a.pids;
    if (pids.empty()) {
        pids = {0x0C, 0x0D, 0x05, 0x0B, 0x11, 0x42};
    }
    std::signal(SIGINT, on_signal);
    long cycle = 0;
    int consecutive_failures = 0;
    while (!g_stop.load() && (!a.count || cycle < *a.count)) {
        ++cycle;
        const auto started = std::chrono::steady_clock::now();
        std::vector<capo::diag::Reading> rows;
        for (const auto pid : pids) {
            auto r = capo::obd::read_pid(elm, pid);
            if (!r) {
                if (r.error().code == capo::ErrorCode::Disconnected ||
                    r.error().code == capo::ErrorCode::NotOpen) {
                    return fail(r.error());
                }
                ++consecutive_failures;
                continue;
            }
            consecutive_failures = 0;
            auto converted = capo::diag::to_readings(r.value(), elm.protocol());
            rows.insert(rows.end(), converted.begin(), converted.end());
        }
        if (consecutive_failures > static_cast<int>(pids.size()) * 5) {
            std::cerr << "Erro: o veículo parou de responder\n";
            return EXIT_FAILURE;
        }
        if (a.json) {
            std::cout << capo::diag::to_json(rows) << std::endl;
        } else {
            std::cout << "--- leitura " << cycle << '\n';
            for (const auto& rd : rows) {
                std::cout << "  " << pad(rd.name.empty() ? "?" : rd.name, 48) << std::flush;
                if (rd.value) {
                    std::printf(" %10.2f %s\n", *rd.value, rd.unit.c_str());
                } else {
                    std::printf(" (bruto: %s)\n", rd.raw_hex.c_str());
                }
            }
            std::cout << std::flush;
        }
        const auto elapsed = std::chrono::steady_clock::now() - started;
        const auto wait = std::chrono::milliseconds(a.interval_ms) - elapsed;
        if (wait > std::chrono::milliseconds::zero()) {
            std::this_thread::sleep_for(wait);
        }
    }
    return EXIT_SUCCESS;
}

}  // namespace

int main(int argc, char* argv[]) {
    const std::span<char*> args(argv, static_cast<std::size_t>(argc));

    if (args.size() == 2) {
        const std::string_view arg = args[1];
        if (arg == "--version" || arg == "-V") {
            std::cout << "mdn-scan " << capo::version_string() << '\n';
            return EXIT_SUCCESS;
        }
        if (arg == "--help" || arg == "-h") {
            std::cout << kUsage;
            return EXIT_SUCCESS;
        }
    }

    std::string error;
    const auto parsed = parse_args(args, error);
    if (!parsed || parsed->command.empty()) {
        if (!error.empty()) {
            std::cerr << "Erro: " << error << "\n\n";
        }
        std::cerr << kUsage;
        return 2;
    }
    const Args& a = *parsed;
    if (a.command == "ports") {
        return cmd_ports();
    }
    if (a.command == "detect") {
        return cmd_detect(a);
    }
    if (a.command == "scan") {
        return cmd_scan(a);
    }
    if (a.command == "live") {
        return cmd_live(a);
    }
    std::cerr << "Erro: comando desconhecido: " << a.command << "\n\n" << kUsage;
    return 2;
}
