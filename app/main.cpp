// mdn-scan: command-line diagnostic tool. Used for bench and vehicle tests
// before the Godot interface is packaged, and by the integration tests.
// Read-only: this build never clears codes or writes to the vehicle.

#include "capo/diag/messages.hpp"
#include "capo/diag/mileage.hpp"
#include "capo/diag/scan.hpp"
#include "capo/elm327/elm327.hpp"
#include "capo/obd/obd.hpp"
#include "capo/transport/transport.hpp"
#include "capo/version.hpp"
#include "km_forward.hpp"

#include <algorithm>
#include <array>
#include <atomic>
#include <charconv>
#include <chrono>
#include <csignal>
#include <cstddef>
#include <cstdlib>
#include <exception>
#include <fstream>
#include <iomanip>
#include <iostream>
#include <optional>
#include <span>
#include <sstream>
#include <string>
#include <string_view>
#include <thread>
#include <utility>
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
    "  km read  <conexão>    Lê a quilometragem (PIDs 0xA6, 0x31, 0x21) e o VIN\n"
    "  km <comando>          Histórico e análise de quilometragem no banco local\n"
    "                        (init, vehicle, history, analyze, add, import, report,\n"
    "                        backup; veja: mdn-scan km --help)\n"
    "  remap <comando>       Arquivos de calibração de ECU (BIN, HEX, S-record):\n"
    "                        leitura, comparação ORI x MOD, projetos e relatório PDF;\n"
    "                        nada é gravado na ECU (veja: mdn-scan remap --help)\n"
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

// Set by the SIGINT handler: a signal handler can only reach global state.
// NOLINTNEXTLINE(cppcoreguidelines-avoid-non-const-global-variables)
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

// Like printf("%<width>.<decimals>f"), without C varargs.
std::string fixed(double value, int decimals, int width = 0) {
    std::ostringstream s;
    s << std::fixed << std::setprecision(decimals) << std::setw(width) << value;
    return s.str();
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

bool parse_pid_list(std::string_view list, std::vector<std::uint8_t>& pids, std::string& error) {
    while (!list.empty()) {
        const auto comma = list.find(',');
        const auto item = list.substr(0, comma);
        unsigned pid = 0;
        if (!parse_number(item, pid, 16) || pid > 0xFF) {
            error = "PID inválido: " + std::string(item);
            return false;
        }
        pids.push_back(static_cast<std::uint8_t>(pid));
        list = comma == std::string_view::npos ? std::string_view{} : list.substr(comma + 1);
    }
    return true;
}

constexpr std::array<std::string_view, 7> kValueOptions{
    "--port", "--baud", "--tcp", "--output", "--pids", "--interval", "--count"};

// Applies an option that takes a value (one of kValueOptions).
bool apply_option(std::string_view name, std::string_view v, Args& a, std::string& error) {
    if (name == "--port") {
        a.port = std::string(v);
    } else if (name == "--tcp") {
        a.tcp = std::string(v);
    } else if (name == "--output") {
        a.output = std::string(v);
    } else if (name == "--pids") {
        return parse_pid_list(v, a.pids, error);
    } else if (name == "--baud") {
        std::uint32_t b = 0;
        if (!parse_number(v, b)) {
            error = "taxa inválida";
            return false;
        }
        a.baud = b;
    } else if (name == "--interval") {
        if (!parse_number(v, a.interval_ms) || a.interval_ms < 0 || a.interval_ms > 60000) {
            error = "intervalo inválido";
            return false;
        }
    } else if (name == "--count") {
        long n = 0;
        if (!parse_number(v, n) || n <= 0) {
            error = "contagem inválida";
            return false;
        }
        a.count = n;
    }
    return true;
}

// Takes the first argument off `rest`. `rest` must not be empty.
std::string_view take(std::span<char*>& rest) {
    const std::string_view arg = rest.front();
    rest = rest.subspan(1);
    return arg;
}

std::optional<Args> parse_args(std::span<char*> argv, std::string& error) {
    Args a;
    // argv[0] is the program name (absent when argc is 0).
    auto rest = argv.empty() ? argv : argv.subspan(1);
    while (!rest.empty()) {
        const std::string_view arg = take(rest);
        if (arg == "--json") {
            a.json = true;
        } else if (std::ranges::find(kValueOptions, arg) != kValueOptions.end()) {
            if (rest.empty()) {
                error = std::string(arg) + " precisa de um valor";
                return std::nullopt;
            }
            if (!apply_option(arg, take(rest), a, error)) {
                return std::nullopt;
            }
        } else if (!arg.starts_with('-') && a.command.empty()) {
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
        std::cout << "Bateria:     " << fixed(*adapter.info.battery_voltage, 1) << " V\n";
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

void print_vehicle(const capo::diag::ScanReport& r) {
    std::cout << "Protocolo:   " << r.protocol << '\n';
    if (!r.vin) {
        std::cout << "VIN (chassi): não informado pelo veículo\n";
        return;
    }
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
}

void print_dtcs(const capo::diag::ScanReport& r) {
    if (r.mil_on) {
        std::cout << "Luz de injeção (MIL): " << (*r.mil_on ? "ACESA" : "apagada")
                  << "  - códigos confirmados informados: " << r.dtc_count_reported << '\n';
    }
    std::cout << "\nCódigos de falha:\n";
    if (r.dtcs.empty()) {
        std::cout << "  Nenhum código encontrado.\n";
    }
    for (const auto& d : r.dtcs) {
        std::cout << "  " << d.code << "  [" << capo::obd::kind_name_pt(d.kind) << ", ECU " << d.ecu
                  << "]  ";
        if (d.description) {
            std::cout << *d.description;
        } else if (d.origin == capo::dtc::CodeOrigin::ManufacturerSpecific) {
            std::cout << "Código específico do fabricante - consulte a documentação do fabricante";
        } else {
            std::cout << "Descrição não disponível na base offline";
        }
        std::cout << '\n';
    }
}

// "  <name padded> <value> <unit>" or "  <name padded> (bruto: <hex>)".
void print_reading(const capo::diag::Reading& rd, std::string_view name) {
    std::cout << "  " << pad(name, 48);
    if (rd.value) {
        std::cout << ' ' << fixed(*rd.value, 2, 10) << ' ' << rd.unit;
    } else {
        std::cout << " (bruto: " << rd.raw_hex << ')';
    }
}

void print_report(const capo::diag::ScanReport& r) {
    print_vehicle(r);
    for (const auto& e : r.ecu_info) {
        if (e.key == "calibration_id") {
            std::cout << "Calibração:  " << e.value << " (ECU " << e.ecu << ")\n";
        } else if (e.key == "ecu_name") {
            std::cout << "Módulo:      " << e.value << " (ECU " << e.ecu << ")\n";
        }
    }
    print_dtcs(r);
    std::cout << "\nDados dos sensores:\n";
    for (const auto& rd : r.readings) {
        print_reading(rd, rd.name);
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

void print_mileage(const capo::diag::MileageRead& m) {
    std::cout << "Protocolo:   " << m.protocol << '\n'
              << "VIN:         " << m.vin.value_or("não informado") << "\n\n";
    if (m.readings.empty()) {
        std::cout << "Nenhum valor de quilometragem informado pelo veículo.\n";
    }
    for (const auto& r : m.readings) {
        std::cout << pad(r.name.empty() ? "PID" : r.name, 46) << " ECU " << pad(r.ecu, 4) << "  ";
        if (r.value) {
            std::cout << fixed(*r.value, 1) << ' ' << r.unit;
        } else {
            std::cout << "inválido";
        }
        std::cout << "  [" << r.raw_hex << "]\n";
    }
    for (const auto pid : m.unsupported_pids) {
        std::cout << "PID " << capo::diag::to_hex(std::span(&pid, 1))
                  << ": nenhum módulo informou suporte\n";
    }
    for (const auto& w : m.warnings) {
        std::cout << "Aviso: " << w << '\n';
    }
    std::cout << "\nPara gravar no histórico: salve com --output e use\n"
                 "  mdn-scan km import --db <banco> --vehicle-id <n> --obd <arquivo>\n";
}

int cmd_km_read(const Args& a) {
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
    auto read = capo::diag::read_mileage(*adapter.value().elm, adapter.value().info, progress);
    if (!read) {
        return fail(read.error());
    }
    const std::string json = capo::diag::to_json(read.value());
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
        print_mileage(read.value());
    }
    return EXIT_SUCCESS;
}

// `km read` reads the vehicle here; every other `km` command works on the
// local database and is forwarded to mdn-scan-km.
int cmd_km(std::span<char*> args) {
    // args: program, "km", ...
    const auto rest = args.subspan(2);
    if (rest.empty() || std::string_view(rest.front()) != "read") {
        return mdn_scan::forward_to_km(rest);
    }
    // Parse "<program> read <options>" with the common parser.
    std::vector<char*> argv(args.begin(), args.end());
    argv.erase(argv.begin() + 1);  // drop "km"
    std::string error;
    const auto parsed = parse_args(argv, error);
    if (!parsed) {
        std::cerr << "Erro: " << error << "\n\n" << kUsage;
        return 2;
    }
    return cmd_km_read(*parsed);
}

// One reading of every PID. Only a lost adapter is an error; `failures` counts
// the PIDs that failed in a row so the caller can tell when the vehicle stops
// answering.
capo::Result<std::vector<capo::diag::Reading>> read_cycle(capo::elm327::Elm327& elm,
                                                          const std::vector<std::uint8_t>& pids,
                                                          int& failures) {
    std::vector<capo::diag::Reading> rows;
    for (const auto pid : pids) {
        auto r = capo::obd::read_pid(elm, pid);
        if (!r) {
            if (r.error().code == capo::ErrorCode::Disconnected ||
                r.error().code == capo::ErrorCode::NotOpen) {
                return std::move(r).error();
            }
            ++failures;
            continue;
        }
        failures = 0;
        auto converted = capo::diag::to_readings(r.value(), elm.protocol());
        rows.insert(rows.end(), converted.begin(), converted.end());
    }
    return rows;
}

void print_cycle(long cycle, const std::vector<capo::diag::Reading>& rows, bool json) {
    if (json) {
        std::cout << capo::diag::to_json(rows) << '\n';
    } else {
        std::cout << "--- leitura " << cycle << '\n';
        for (const auto& rd : rows) {
            print_reading(rd, rd.name.empty() ? "?" : rd.name);
            std::cout << '\n';
        }
    }
    std::cout << std::flush;
}

int cmd_live(const Args& a) {
    auto adapter = connect(a);
    if (!adapter) {
        return fail(adapter.error());
    }
    auto& elm = *adapter.value().elm;
    if (const auto p = elm.connect_vehicle(); !p) {
        return fail(p.error());
    }
    std::vector<std::uint8_t> pids = a.pids;
    if (pids.empty()) {
        pids = {0x0C, 0x0D, 0x05, 0x0B, 0x11, 0x42};
    }
    if (std::signal(SIGINT, on_signal) == SIG_ERR) {
        std::cerr << "Aviso: Ctrl+C não poderá encerrar a leitura de forma limpa\n";
    }
    long cycle = 0;
    int consecutive_failures = 0;
    while (!g_stop.load() && (!a.count || cycle < *a.count)) {
        ++cycle;
        const auto started = std::chrono::steady_clock::now();
        auto rows = read_cycle(elm, pids, consecutive_failures);
        if (!rows) {
            return fail(rows.error());
        }
        if (consecutive_failures > static_cast<int>(pids.size()) * 5) {
            std::cerr << "Erro: o veículo parou de responder\n";
            return EXIT_FAILURE;
        }
        print_cycle(cycle, rows.value(), a.json);
        const auto elapsed = std::chrono::steady_clock::now() - started;
        const auto wait = std::chrono::milliseconds(a.interval_ms) - elapsed;
        if (wait > std::chrono::milliseconds::zero()) {
            std::this_thread::sleep_for(wait);
        }
    }
    return EXIT_SUCCESS;
}

int run(std::span<char*> args) {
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

    if (args.size() >= 2 && std::string_view(args[1]) == "km") {
        return cmd_km(args);
    }
    // Calibration files (ECU remap): everything runs in mdn-scan-remap.
    if (args.size() >= 2 && std::string_view(args[1]) == "remap") {
        return mdn_scan::forward_to_remap(args.subspan(2));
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

}  // namespace

int main(int argc, char* argv[]) {
    try {
        return run(std::span<char*>(argv, static_cast<std::size_t>(argc)));
    } catch (const std::exception& e) {
        std::cerr << "Erro interno: " << e.what() << '\n';
    } catch (...) {
        std::cerr << "Erro interno\n";
    }
    return EXIT_FAILURE;
}
