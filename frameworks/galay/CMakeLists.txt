cmake_minimum_required(VERSION 3.28)
project(galay_httparena LANGUAGES CXX)

find_package(galay CONFIG REQUIRED)
find_package(nlohmann_json CONFIG REQUIRED)
find_package(ZLIB REQUIRED)
find_package(PkgConfig REQUIRED)
pkg_check_modules(BROTLI REQUIRED IMPORTED_TARGET libbrotlienc)

add_executable(server main.cc)
target_compile_features(server PRIVATE cxx_std_23)
target_link_libraries(server PRIVATE
    galay::http
    galay::ssl
    nlohmann_json::nlohmann_json
    ZLIB::ZLIB
    PkgConfig::BROTLI
)
