# ext-diag: C++ GDExtension that will expose the diagnostic core to Godot as the
# MdnScanner node. Output goes to godot/bin/, next to mdn_diag.gdextension.
#
# Status: the bridge sources (src/register_types.cpp, src/mdn_scanner.cpp) are
# NOT written yet, so this component is OFF by default and an ordinary configure
# neither builds it nor downloads godot-cpp.
#
# godot-cpp comes from, in order of preference:
#   1. -DMDN_SCAN_GODOT_CPP_DIR=/path/to/godot-cpp   (local checkout, offline)
#   2. the pinned 10.0.0-stable release archive       (needs network once; the
#      download is verified against URL_HASH)

option(MDN_SCAN_BUILD_GDEXTENSION
       "Build the Godot GDExtension (needs godot-cpp: local dir or download)" OFF)
if(NOT MDN_SCAN_BUILD_GDEXTENSION)
  return()
endif()

set(MDN_DIAG_SOURCES
  src/register_types.cpp
  src/mdn_scanner.cpp
)
foreach(_source IN LISTS MDN_DIAG_SOURCES)
  if(NOT EXISTS "${CMAKE_CURRENT_SOURCE_DIR}/${_source}")
    message(FATAL_ERROR
      "MDN_SCAN_BUILD_GDEXTENSION=ON, but ext-diag/${_source} does not exist yet "
      "(the Godot bridge is not implemented). Configure with "
      "-DMDN_SCAN_BUILD_GDEXTENSION=OFF.")
  endif()
endforeach()

set(MDN_SCAN_GODOT_CPP_DIR "" CACHE PATH
    "Local godot-cpp 10.0.0-stable checkout; when set, nothing is downloaded")

include(FetchContent)
set(GODOTCPP_API_VERSION "4.5" CACHE STRING "" FORCE)  # loads in Godot 4.5 and newer
set(GODOTCPP_DISABLE_EXCEPTIONS OFF CACHE BOOL "" FORCE)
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

add_library(mdn_diag SHARED ${MDN_DIAG_SOURCES})
mdn_scan_target_defaults(mdn_diag)
target_link_libraries(mdn_diag PRIVATE capo::core godot::cpp)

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
