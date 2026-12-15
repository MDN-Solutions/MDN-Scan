// Forwarding of `mdn-scan km <command>` and `mdn-scan remap <command>` to the
// mdn-scan-km and mdn-scan-remap programs (Rust).
// A separate process, not a library call: mdn-scan is built with Intel CET
// (IBT + shadow stack), which Rust code does not support yet, and loading a
// non-CET library would disable that protection for the whole process.

#include "km_forward.hpp"

#include <algorithm>
#include <filesystem>
#include <iostream>
#include <string>
#include <string_view>
#include <system_error>
#include <vector>

#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
// windows.h must come first.
#include <shellapi.h>
#else
#include <spawn.h>
#include <sys/wait.h>
#include <unistd.h>

#include <cerrno>
#endif

namespace mdn_scan {
namespace {

namespace fs = std::filesystem;

#ifdef _WIN32
constexpr const wchar_t* kExtension = L".exe";

fs::path self_directory() {
    std::wstring buffer(MAX_PATH, L'\0');
    for (;;) {
        const DWORD n =
            GetModuleFileNameW(nullptr, buffer.data(), static_cast<DWORD>(buffer.size()));
        if (n == 0) {
            return {};
        }
        if (n < buffer.size()) {
            buffer.resize(n);
            return fs::path(buffer).parent_path();
        }
        buffer.resize(buffer.size() * 2);
    }
}

// Quotes one argument so that the child's C runtime reads it back unchanged
// (rules of CommandLineToArgvW / the MSVC CRT: backslashes are literal except
// before a double quote).
std::wstring quote(const std::wstring& arg) {
    if (!arg.empty() && arg.find_first_of(L" \t\n\v\"") == std::wstring::npos) {
        return arg;
    }
    std::wstring out = L"\"";
    std::size_t backslashes = 0;
    for (const wchar_t c : arg) {
        if (c == L'\\') {
            ++backslashes;
            continue;
        }
        if (c == L'"') {
            out.append((backslashes * 2) + 1, L'\\');
        } else {
            out.append(backslashes, L'\\');
        }
        backslashes = 0;
        out.push_back(c);
    }
    out.append(backslashes * 2, L'\\');
    out.push_back(L'"');
    return out;
}

int run(const fs::path& program, std::span<char*> args) {
    // The narrow argv is in the ANSI code page and may have lost characters:
    // take the arguments again, as UTF-16, from the original command line.
    int argc = 0;
    LPWSTR* wide = CommandLineToArgvW(GetCommandLineW(), &argc);
    if (wide == nullptr) {
        std::cerr << "Erro: não foi possível ler a linha de comando\n";
        return 1;
    }
    std::wstring command = quote(program.wstring());
    const std::span all(wide, static_cast<std::size_t>(argc));
    // Same arguments as `args` (the tail of argv after "km" or "remap").
    for (const LPWSTR arg : all.last(std::min(args.size(), all.size()))) {
        command += L' ';
        command += quote(arg);
    }
    LocalFree(static_cast<HLOCAL>(wide));

    STARTUPINFOW startup{};
    startup.cb = sizeof(startup);
    PROCESS_INFORMATION process{};
    if (CreateProcessW(program.c_str(), command.data(), nullptr, nullptr, FALSE, 0, nullptr,
                       nullptr, &startup, &process) == 0) {
        std::cerr << "Erro: não foi possível executar " << program.string() << " (código "
                  << GetLastError() << ")\n";
        return 1;
    }
    WaitForSingleObject(process.hProcess, INFINITE);
    DWORD code = 1;
    GetExitCodeProcess(process.hProcess, &code);
    CloseHandle(process.hThread);
    CloseHandle(process.hProcess);
    return static_cast<int>(code);
}
#else
constexpr const char* kExtension = "";

fs::path self_directory() {
    std::error_code ec;
    const auto exe = fs::read_symlink("/proc/self/exe", ec);
    return ec ? fs::path{} : exe.parent_path();
}

int run(const fs::path& program, std::span<char*> args) {
    std::string path = program.string();
    std::vector<char*> argv;
    argv.reserve(args.size() + 2);
    argv.push_back(path.data());
    argv.insert(argv.end(), args.begin(), args.end());
    argv.push_back(nullptr);
    pid_t pid = 0;
    const int rc = posix_spawn(&pid, path.c_str(), nullptr, nullptr, argv.data(), environ);
    if (rc != 0) {
        std::cerr << "Erro: não foi possível executar " << path << ": "
                  << std::generic_category().message(rc) << '\n';
        return 1;
    }
    int status = 0;
    while (waitpid(pid, &status, 0) < 0) {
        if (errno != EINTR) {
            return 1;
        }
    }
    return WIFEXITED(status) ? WEXITSTATUS(status) : 1;
}
#endif

// Runs `<name>` from the folder of this executable; `what` names the module
// in the message shown when it is missing.
int forward_to(const char* name, const char* what, std::span<char*> args) {
    const fs::path dir = self_directory();
    fs::path program = dir / name;
    program += kExtension;
    std::error_code ec;
    if (dir.empty() || !fs::is_regular_file(program, ec)) {
        std::cerr << "Erro: o módulo de " << what << " (" << name << ") não foi encontrado"
                  << (dir.empty() ? std::string{} : " em " + dir.string())
                  << ".\nEsta compilação pode ter sido feita sem os componentes Rust "
                     "(MDN_SCAN_BUILD_RUST=OFF).";
        if (std::string_view(name) == "mdn-scan-km") {
            std::cerr << " O comando \"mdn-scan km read\" continua disponível.";
        }
        std::cerr << '\n';
        return 1;
    }
    return run(program, args);
}

}  // namespace

int forward_to_km(std::span<char*> args_after_km) {
    return forward_to("mdn-scan-km", "quilometragem", args_after_km);
}

int forward_to_remap(std::span<char*> args_after_remap) {
    return forward_to("mdn-scan-remap", "calibração de ECU", args_after_remap);
}

}  // namespace mdn_scan
