cmake_minimum_required(VERSION 3.14)
project(runner LANGUAGES CXX)

# 只编译离屏入口和 SDK 的命令行转换函数，不链接桌面窗口模板。
add_executable(${BINARY_NAME} WIN32 "main.cpp" "utils.cpp" "runner.exe.manifest")
apply_standard_settings(${BINARY_NAME})
target_compile_options(${BINARY_NAME} PRIVATE /utf-8)
target_compile_definitions(${BINARY_NAME} PRIVATE NOMINMAX)
target_link_libraries(${BINARY_NAME} PRIVATE flutter flutter_wrapper_app)
add_dependencies(${BINARY_NAME} flutter_assemble)
