add_library(capo_core STATIC
  src/version.cpp
  src/result.cpp
  src/dtc/dtc.cpp
  src/dtc/dtc_manager.cpp
  src/dtc/descriptions.cpp
  src/transport/endpoint.cpp
  src/transport/tcp.cpp
  src/elm327/response.cpp
  src/elm327/elm327.cpp
  src/obd/obd.cpp
  src/vehicle/vin.cpp
  src/diag/scan.cpp
  src/diag/mileage.cpp
  src/diag/messages.cpp
)

if(WIN32)
  target_sources(capo_core PRIVATE src/transport/serial_win32.cpp)
  target_link_libraries(capo_core PUBLIC ws2_32 advapi32)
else()
  target_sources(capo_core PRIVATE src/transport/serial_posix.cpp)
endif()

add_library(capo::core ALIAS capo_core)

mdn_scan_target_defaults(capo_core)

# Also linked into the Godot extension, a shared library.
set_target_properties(capo_core PROPERTIES POSITION_INDEPENDENT_CODE ON)

target_include_directories(capo_core PUBLIC
  "$<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>"
)

target_compile_definitions(capo_core PRIVATE
  CAPO_VERSION_MAJOR=${PROJECT_VERSION_MAJOR}
  CAPO_VERSION_MINOR=${PROJECT_VERSION_MINOR}
  CAPO_VERSION_PATCH=${PROJECT_VERSION_PATCH}
  CAPO_VERSION_STRING="${PROJECT_VERSION}"
)

if(MDN_SCAN_BUILD_TESTS)
  add_subdirectory(tests)
endif()

if(MDN_SCAN_BUILD_FUZZERS)
  add_subdirectory(fuzz)
endif()
