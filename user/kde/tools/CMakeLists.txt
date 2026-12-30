# The programs that KDE's packages run while they are built, for this computer. Each package
# could build its own, but only together with all of its library.
cmake_minimum_required(VERSION 3.25)
project(minux-kde-tools CXX)
set(CMAKE_CXX_STANDARD 20)
set(CMAKE_AUTOMOC ON)
find_package(Qt6 REQUIRED COMPONENTS Core Xml)
add_compile_definitions(QT_NO_CAST_FROM_ASCII)
# It includes this as `../core/kconfig_version.h`.
file(WRITE ${CMAKE_BINARY_DIR}/core/kconfig_version.h "#define KCONFIG_VERSION_STRING \"6\"\n")
include_directories(${CMAKE_BINARY_DIR}/bin)
set(CMAKE_RUNTIME_OUTPUT_DIRECTORY ${CMAKE_BINARY_DIR}/bin)

set(kconfig ${KDE}/kf6-kconfig/src/kconfig_compiler)
file(GLOB kconfig_sources ${kconfig}/*.cpp)
add_executable(kconfig_compiler_kf6 ${kconfig_sources})
target_link_libraries(kconfig_compiler_kf6 Qt6::Xml)

add_executable(generate-symbolic-dark ${KDE}/kf6-breeze-icons/tools/generate-symbolic-dark.cpp)
add_executable(qrcAlias ${KDE}/kf6-breeze-icons/tools/qrcAlias.cpp)
add_executable(parsetrigrams6 ${KDE}/kf6-sonnet/data/parsetrigrams.cpp)
add_executable(kcmdesktopfilegenerator ${KDE}/kf6-kcmutils/tools/kcmmetadatagenerator.cpp)
add_executable(qtwaylandscanner_kde ${KDE}/kwin/src/wayland/tools/qtwaylandscanner.cpp)
foreach(program generate-symbolic-dark qrcAlias parsetrigrams6 kcmdesktopfilegenerator qtwaylandscanner_kde)
    target_link_libraries(${program} Qt6::Core)
endforeach()
# KWin compiles it without this, too.
target_compile_options(qtwaylandscanner_kde PRIVATE -UQT_NO_CAST_FROM_ASCII)

# Where the packages look for them, with KF6_HOST_TOOLING.
function(provide file target program)
    file(WRITE ${CMAKE_BINARY_DIR}/${file}.cmake
"if(TARGET KF6::${target})
    return()
endif()
add_executable(KF6::${target} IMPORTED)
set_target_properties(KF6::${target} PROPERTIES IMPORTED_LOCATION ${program})
")
endfunction()
provide(KF6Config/KF6ConfigCompilerTargets kconfig_compiler ${CMAKE_BINARY_DIR}/bin/kconfig_compiler_kf6)
provide(KF6KCMUtils/KF6KCMUtilsToolingTargets kcmdesktopfilegenerator ${CMAKE_BINARY_DIR}/bin/kcmdesktopfilegenerator)
# These two only make files that Minux has no use for.
provide(KF6Package/KF6PackageToolsTargets kpackagetool6 /bin/true)
provide(KF6Auth/KF6AuthToolsTargets kauth-policy-gen /bin/true)
