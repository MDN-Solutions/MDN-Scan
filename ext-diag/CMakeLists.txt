# ext-diag: C++ GDExtension that exposes the diagnostic core to Godot as the
# MdnScanner node. Output goes to godot/bin/, next to mdn_diag.gdextension.
#
# mdn_diag_job (the scan itself, without Godot types) and its tests are always
# built. The extension is OFF by default, so an ordinary configure does not
# download godot-cpp.
#
# godot-cpp comes from, in order of preference:
#   1. -DMDN_SCAN_GODOT_CPP_DIR=/path/to/godot-cpp   (local checkout, offline)
#   2. the pinned 10.0.0-stable release archive       (needs network once; the
#      download is verified against URL_HASH)

add_library(mdn_diag_job STATIC src/scan_job.cpp)
mdn_scan_target_defaults(mdn_diag_job)
set_target_properties(mdn_diag_job PROPERTIES POSITION_INDEPENDENT_CODE ON)
target_include_directories(mdn_diag_job PUBLIC "${CMAKE_CURRENT_SOURCE_DIR}/src")
target_link_libraries(mdn_diag_job PUBLIC capo::core)

if(MDN_SCAN_BUILD_TESTS)
  include(GoogleTest)
  add_executable(mdn_diag_tests tests/scan_job_test.cpp)
  mdn_scan_target_defaults(mdn_diag_tests)
  target_include_directories(mdn_diag_tests PRIVATE "${PROJECT_SOURCE_DIR}/core/tests")
  target_link_libraries(mdn_diag_tests PRIVATE mdn_diag_job GTest::gtest_main)
  gtest_discover_tests(mdn_diag_tests
    DISCOVERY_MODE PRE_TEST
    PROPERTIES LABELS unit)
endif()

option(MDN_SCAN_BUILD_GDEXTENSION
       "Build the Godot GDExtension (needs godot-cpp: local dir or download)" OFF)
if(NOT MDN_SCAN_BUILD_GDEXTENSION)
  return()
endif()

find_package(Threads REQUIRED)

set(MDN_SCAN_GODOT_CPP_DIR "" CACHE PATH
    "Local godot-cpp 10.0.0-stable checkout; when set, nothing is downloaded")

include(FetchContent)
set(GODOTCPP_API_VERSION "4.5" CACHE STRING "" FORCE)  # loads in Godot 4.5 and newer
set(GODOTCPP_DISABLE_EXCEPTIONS OFF CACHE BOOL "" FORCE)
# Same MSVC runtime as the rest of the project (/MD); two runtimes do not link.
set(GODOTCPP_USE_STATIC_CPP OFF CACHE BOOL "" FORCE)
set(GODOTCPP_TARGET "template_debug" CACHE STRING "")
if(MDN_SCAN_GODOT_CPP_DIR)
  if(NOT EXISTS "${MDN_SCAN_GODOT_CPP_DIR}/CMakeLists.txt")
    message(FATAL_ERROR "MDN_SCAN_GODOT_CPP_DIR=${MDN_SCAN_GODOT_CPP_DIR} has no CMakeLists.txt")
  endif()
  FetchContent_Declare(godot-cpp
    SOURCE_DIR "${MDN_SCAN_GODOT_CPP_DIR}"
    SYSTEM
    EXCLUDE_FROM_ALL)
else()
  FetchContent_Declare(godot-cpp
    URL https://github.com/godotengine/godot-cpp/archive/refs/tags/10.0.0-stable.tar.gz
    URL_HASH SHA256=ebbf64f0f8f8b8b66bc4bc4d3797db97f95b19cf0dfb5b3f8cf56683d9df7db4
    DOWNLOAD_EXTRACT_TIMESTAMP ON
    SYSTEM
    EXCLUDE_FROM_ALL)
endif()
FetchContent_MakeAvailable(godot-cpp)

add_library(mdn_diag SHARED
  src/register_types.cpp
  src/mdn_scanner.cpp
)
mdn_scan_target_defaults(mdn_diag)
target_link_libraries(mdn_diag PRIVATE mdn_diag_job godot::cpp Threads::Threads)

get_target_property(_godot_suffix godot::cpp GODOTCPP_SUFFIX)
set_target_properties(mdn_diag PROPERTIES
  OUTPUT_NAME "mdn_diag${_godot_suffix}"
  PREFIX "lib"
  CXX_VISIBILITY_PRESET hidden
  VISIBILITY_INLINES_HIDDEN ON
  LIBRARY_OUTPUT_DIRECTORY "${PROJECT_SOURCE_DIR}/godot/bin"
  RUNTIME_OUTPUT_DIRECTORY "${PROJECT_SOURCE_DIR}/godot/bin"
  LIBRARY_OUTPUT_DIRECTORY_DEBUG "${PROJECT_SOURCE_DIR}/godot/bin"
  RUNTIME_OUTPUT_DIRECTORY_DEBUG "${PROJECT_SOURCE_DIR}/godot/bin"
  LIBRARY_OUTPUT_DIRECTORY_RELEASE "${PROJECT_SOURCE_DIR}/godot/bin"
  RUNTIME_OUTPUT_DIRECTORY_RELEASE "${PROJECT_SOURCE_DIR}/godot/bin"
  LIBRARY_OUTPUT_DIRECTORY_RELWITHDEBINFO "${PROJECT_SOURCE_DIR}/godot/bin"
  RUNTIME_OUTPUT_DIRECTORY_RELWITHDEBINFO "${PROJECT_SOURCE_DIR}/godot/bin")
