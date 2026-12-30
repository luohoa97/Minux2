# What KWin needs besides Qt and KDE. It is the only one of KDE's programs that uses the graphics
# card, so it gets Mesa where the others get `nogl`. Vulkan is only headers, and looking for devices
# is a stand-in from `include/`. Two other libraries are built from their own sources.
foreach(minux_name EGL::EGL Libdrm::Libdrm UDev::UDev gbm::gbm)
    add_library(${minux_name} INTERFACE IMPORTED GLOBAL)
endforeach()
find_path(MINUX_LIBDRM drm_fourcc.h PATH_SUFFIXES libdrm include/libdrm REQUIRED)
target_include_directories(Libdrm::Libdrm INTERFACE "${MINUX_LIBDRM}")
target_link_libraries(Libdrm::Libdrm INTERFACE drm)

find_library(MINUX_MESA mesa REQUIRED)
target_link_libraries(EGL::EGL INTERFACE "${MINUX_MESA}")
target_link_libraries(gbm::gbm INTERFACE "${MINUX_MESA}")
set(gbm_VERSION 26.2.8)
# Qt's libraries ask for them by these names.
foreach(minux_name GLESv2 EGL OPENGL_egl OPENGL_gles2 OPENGL_gles3)
    set(${minux_name}_LIBRARY "${MINUX_MESA}" CACHE FILEPATH "" FORCE)
endforeach()

# Only for finding out where a program with X11 runs.
add_compile_definitions(AI_CANONNAME=0)

add_library(Vulkan::Vulkan INTERFACE IMPORTED GLOBAL)
target_include_directories(Vulkan::Vulkan INTERFACE "${CMAKE_SOURCE_DIR}/../vulkan-headers/include")
enable_language(C)
add_library(minux_vulkan STATIC "${CMAKE_CURRENT_LIST_DIR}/vulkan.c")
target_include_directories(minux_vulkan PRIVATE "${CMAKE_SOURCE_DIR}/../vulkan-headers/include")
target_link_libraries(Vulkan::Vulkan INTERFACE minux_vulkan)

set(minux_source "${CMAKE_SOURCE_DIR}/../lcms2")
file(GLOB minux_files "${minux_source}/src/*.c")
add_library(minux_lcms2 STATIC ${minux_files})
target_include_directories(minux_lcms2 PUBLIC "${minux_source}/include")
add_library(lcms2::lcms2 ALIAS minux_lcms2)

# Writes the functions that look for OpenGL's when they are first called.
find_package(Python3 REQUIRED COMPONENTS Interpreter)
set(minux_source "${CMAKE_SOURCE_DIR}/../libepoxy")
set(minux_made "${CMAKE_BINARY_DIR}/epoxy")
set(minux_files "")
file(MAKE_DIRECTORY "${minux_made}/include/epoxy" "${minux_made}/src")
foreach(minux_name gl egl)
    execute_process(
        COMMAND "${Python3_EXECUTABLE}" -I "${minux_source}/src/gen_dispatch.py" --source --header
            "--outputdir=${minux_made}/src" "${minux_source}/registry/${minux_name}.xml"
        COMMAND_ERROR_IS_FATAL ANY)
    file(RENAME "${minux_made}/src/${minux_name}_generated.h" "${minux_made}/include/epoxy/${minux_name}_generated.h")
    list(APPEND minux_files "${minux_made}/src/${minux_name}_generated_dispatch.c")
endforeach()
file(WRITE "${minux_made}/src/config.h" "#define ENABLE_EGL 1\n#define EPOXY_PUBLIC __attribute__((visibility(\"default\"))) extern\n")
add_library(minux_epoxy STATIC ${minux_files} "${CMAKE_CURRENT_LIST_DIR}/epoxy.c" "${minux_source}/src/dispatch_common.c" "${minux_source}/src/dispatch_egl.c")
target_include_directories(minux_epoxy
    PUBLIC "${minux_made}/include" "${minux_source}/include"
    PRIVATE "${minux_made}/src" "${minux_source}/src")
target_compile_options(minux_epoxy PRIVATE -w)
# It loads Mesa, which is built in here.
target_compile_definitions(minux_epoxy PRIVATE dlopen=minux_open_mesa dlsym=minux_find_in_mesa)
target_link_libraries(minux_epoxy PUBLIC "${MINUX_MESA}")
add_library(epoxy::epoxy ALIAS minux_epoxy)
