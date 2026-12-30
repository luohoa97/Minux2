# The window that installs a `.hatpak`.
cmake_minimum_required(VERSION 3.22)
project(install-hatpak LANGUAGES CXX)

find_package(Qt6 REQUIRED COMPONENTS Widgets)
qt_standard_project_setup()

qt_add_executable(install-hatpak main.cc)
target_link_libraries(install-hatpak PRIVATE Qt6::Widgets)

install(TARGETS install-hatpak)
install(FILES install-hatpak.desktop DESTINATION share/applications)
