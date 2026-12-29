# Builds swaybg 1.2.2, which draws a wallpaper. Its source is unchanged.
cmake_minimum_required(VERSION 3.25)
project(swaybg C)

find_program(SCANNER wayland-scanner REQUIRED)
find_package(PkgConfig REQUIRED)
pkg_check_modules(LIBRARIES REQUIRED IMPORTED_TARGET cairo wayland-client)
set(sources start.c)
foreach(file background-image cairo log main pool-buffer)
    list(APPEND sources source/${file}.c)
endforeach()
foreach(protocol
        ${WaylandProtocols_DATADIR}/stable/xdg-shell/xdg-shell.xml
        ${WaylandProtocols_DATADIR}/stable/viewporter/viewporter.xml
        ${WaylandProtocols_DATADIR}/staging/single-pixel-buffer/single-pixel-buffer-v1.xml
        ${WaylandProtocols_DATADIR}/staging/fractional-scale/fractional-scale-v1.xml
        ${CMAKE_CURRENT_SOURCE_DIR}/source/wlr-layer-shell-unstable-v1.xml)
    get_filename_component(name ${protocol} NAME_WE)
    add_custom_command(
        OUTPUT ${name}-protocol.c ${name}-client-protocol.h
        COMMAND ${SCANNER} private-code ${protocol} ${name}-protocol.c
        COMMAND ${SCANNER} client-header ${protocol} ${name}-client-protocol.h
        DEPENDS ${protocol} VERBATIM)
    list(APPEND sources ${name}-protocol.c ${name}-client-protocol.h)
endforeach()

add_executable(swaybg ${sources})
# Ours has the arguments that init can't give.
set_source_files_properties(source/main.c PROPERTIES COMPILE_DEFINITIONS main=swaybg_main)
target_compile_definitions(swaybg PRIVATE
    _POSIX_C_SOURCE=200809L HAVE_GDK_PIXBUF=0 SWAYBG_VERSION="1.2.2")
target_include_directories(swaybg PRIVATE source/include ${CMAKE_CURRENT_BINARY_DIR})
target_link_libraries(swaybg PkgConfig::LIBRARIES)
install(TARGETS swaybg DESTINATION bin)
