# mdn-scan: command-line entry point. Placeholder until the Godot export is
# packaged; it keeps the release pipeline (packages, AppImage, provenance)
# exercised end to end.

add_executable(mdn-scan main.cpp)
mdn_scan_target_defaults(mdn-scan)
target_link_libraries(mdn-scan PRIVATE capo::core)

install(TARGETS mdn-scan RUNTIME DESTINATION ${CMAKE_INSTALL_BINDIR})

if(MDN_SCAN_BUILD_TESTS)
  add_test(NAME app.version COMMAND mdn-scan --version)
  set_tests_properties(app.version PROPERTIES
    LABELS unit
    PASS_REGULAR_EXPRESSION "^mdn-scan ${PROJECT_VERSION}\r?\n$")
  add_test(NAME app.unknown_option COMMAND mdn-scan --does-not-exist)
  set_tests_properties(app.unknown_option PROPERTIES LABELS unit WILL_FAIL ON)

  # Argument parsing: an option's value is taken with it, never read as a
  # command or as the next option. Patterns avoid accented letters so they
  # match whatever the console code page.
  function(mdn_scan_cli_test name pattern)
    add_test(NAME app.${name} COMMAND mdn-scan ${ARGN})
    set_tests_properties(app.${name} PROPERTIES
      LABELS unit
      PASS_REGULAR_EXPRESSION "${pattern}")
  endfunction()
  mdn_scan_cli_test(option_needs_value "Erro: --baud precisa de um valor" scan --baud)
  mdn_scan_cli_test(last_option_needs_value "Erro: --pids precisa de um valor" scan --pids)
  mdn_scan_cli_test(value_is_not_a_command "^Uso: mdn-scan" --output scan)
  mdn_scan_cli_test(parsing_resumes_after_value "Erro: contagem inv" --interval 10 --count 0 live)
  mdn_scan_cli_test(second_positional_rejected "Erro: op[^ ]+ desconhecida: extra" scan extra)
  mdn_scan_cli_test(unknown_command "Erro: comando desconhecido: bogus" bogus)
endif()
