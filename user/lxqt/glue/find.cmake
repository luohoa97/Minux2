# Runs right after each `project()`.

# Stand-ins for headers that only matter with X11.
include_directories(SYSTEM ${MINUX_GLUE}/include)

# Our libraries are static, so whoever uses one also has to find what that one uses.
if(MINUX_FIND)
    find_package(Qt6 REQUIRED COMPONENTS ${MINUX_FIND})
    find_package(PkgConfig REQUIRED)
    pkg_check_modules(XKBCOMMON REQUIRED IMPORTED_TARGET xkbcommon)
    # They draw icons.
    foreach(plugin QSvgPlugin QSvgIconPlugin)
        if("Svg" IN_LIST MINUX_FIND)
            find_package(Qt6${plugin} REQUIRED CONFIG PATHS "${Qt6Svg_DIR}/../Qt6Gui")
        endif()
    endforeach()
endif()
