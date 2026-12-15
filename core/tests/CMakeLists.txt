
include(GoogleTest)

add_executable(capo_core_tests
  version_test.cpp
  dtc_test.cpp
  dtc_manager_test.cpp
  dtc_descriptions_test.cpp
  dtc_meaning_test.cpp
  elm327_response_test.cpp
  elm327_driver_test.cpp
  obd_test.cpp
  scan_json_test.cpp
  mileage_test.cpp
)

mdn_scan_target_defaults(capo_core_tests)

target_link_libraries(capo_core_tests PRIVATE
  capo::core
  GTest::gmock_main
)

gtest_discover_tests(capo_core_tests
  DISCOVERY_MODE PRE_TEST
  PROPERTIES LABELS unit
)

# The generated DTC table must match its TSV source and the TSV must cite only
# sources declared in tools/dtc/sources.toml. Skipped when Python 3.11+ (needed
# for tomllib) is not available, so it never blocks an offline build.
find_package(Python3 3.11 COMPONENTS Interpreter QUIET)
if(Python3_Interpreter_FOUND)
  add_test(NAME dtc_table_up_to_date
    COMMAND Python3::Interpreter -I "${PROJECT_SOURCE_DIR}/tools/dtc/gen_dtc_table.py" --check)
  set_tests_properties(dtc_table_up_to_date PROPERTIES LABELS unit)
endif()

# Needs a running ELM327 emulator; see emulator_integration_test.cpp.
add_executable(capo_integration_tests emulator_integration_test.cpp)
mdn_scan_target_defaults(capo_integration_tests)
target_link_libraries(capo_integration_tests PRIVATE capo::core GTest::gtest_main)
gtest_discover_tests(capo_integration_tests
  DISCOVERY_MODE PRE_TEST
  PROPERTIES LABELS integration)
