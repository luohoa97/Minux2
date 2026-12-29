# The program of the boot test `qt`.
cmake_minimum_required(VERSION 3.22)
project(qt-test LANGUAGES CXX)

find_package(Qt6 REQUIRED COMPONENTS Widgets)
qt_standard_project_setup()

qt_add_executable(qt-test window.cc)
target_link_libraries(qt-test PRIVATE Qt6::Widgets)
