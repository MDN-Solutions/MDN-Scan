
include(GoogleTest)

add_executable(capo_core_tests
  version_test.cpp
  dtc_test.cpp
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
