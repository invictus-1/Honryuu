# Builds libtorrent (static, without WebTorrent) and Honryuu's wall around it.
# Run through scripts/build-engine.cmd.
cmake_minimum_required(VERSION 3.20)
project(honryuu_engine CXX C)

file(TO_CMAKE_PATH "$ENV{USERPROFILE}/Dev/honryuu-deps" DEPS_HERE)
set(HONRYUU_DEPS "${DEPS_HERE}" CACHE PATH "Unpacked sources and built libraries")
set(HONRYUU_BOOST_INCLUDE "${HONRYUU_DEPS}/src/boost/boost-1.92.0")
set(Boost_DIR "${CMAKE_CURRENT_SOURCE_DIR}/cmake/boost")
set(OPENSSL_ROOT_DIR "${HONRYUU_DEPS}/out/openssl")
set(OPENSSL_USE_STATIC_LIBS ON)

# Hardening for all C++ code: Control Flow Guard, Spectre mitigation off by
# default in MSVC so ask for it, and treat the stack carefully.
add_compile_options(/guard:cf /Qspectre /sdl- /GS /W3 /utf-8)
add_compile_definitions(_WIN32_WINNT=0x0A00 WIN32_LEAN_AND_MEAN NOMINMAX)
# Boost would put its own place on this PC into every error, and with it somebody's Windows name.
add_compile_definitions(BOOST_DISABLE_CURRENT_LOCATION)

if(HONRYUU_ATTACK)
	add_compile_options(/fsanitize=address /fsanitize=fuzzer /Zi)
	add_link_options(/INCREMENTAL:NO /DEBUG)
endif()

set(BUILD_SHARED_LIBS OFF CACHE BOOL "" FORCE)
set(static_runtime ON CACHE BOOL "" FORCE)
set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded")
set(webtorrent OFF CACHE BOOL "" FORCE)
set(i2p OFF CACHE BOOL "" FORCE)
set(deprecated-functions OFF CACHE BOOL "" FORCE)
set(logging OFF CACHE BOOL "" FORCE)
set(build_tests OFF CACHE BOOL "" FORCE)
set(build_examples OFF CACHE BOOL "" FORCE)
set(build_tools OFF CACHE BOOL "" FORCE)
set(python-bindings OFF CACHE BOOL "" FORCE)

add_subdirectory("${HONRYUU_DEPS}/src/libtorrent/libtorrent-rasterbar-2.1.3" libtorrent EXCLUDE_FROM_ALL)

add_library(honryuu_wall STATIC wall.cpp wall.h)
target_link_libraries(honryuu_wall PUBLIC torrent-rasterbar)

# Step 3's attackers, in their own build folder (scripts/build-attack.cmd).
# Never part of the app: the app's own build doesn't have this switch on.
option(HONRYUU_ATTACK "Build the attackers, with address checker and fuzzer" OFF)
if(HONRYUU_ATTACK)
	foreach(t torrent magnet tracker http resume)
		add_executable(attack_${t} attack/fuzz.cpp)
		string(TOUPPER ${t} T)
		target_compile_definitions(attack_${t} PRIVATE FUZZ_${T})
		target_link_libraries(attack_${t} PRIVATE torrent-rasterbar clang_rt.fuzzer_MT-x86_64.lib)
	endforeach()
	add_executable(attack_live attack/live.cpp)
	target_link_libraries(attack_live PRIVATE honryuu_wall clang_rt.fuzzer_no_main_MT-x86_64.lib)
endif()
