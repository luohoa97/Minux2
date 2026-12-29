# Runs right after each `project()`.

# Stand-ins for headers that only matter with X11.
include_directories(SYSTEM ${MINUX_GLUE}/include)

# LXQt's plugin for Qt, which gives programs the look from the settings. There are no plugins
# in files here, so each program has it inside, and with it `messages.c`.
if(MINUX_THEME)
    add_link_options(-Wl,-u,lxqt_theme_plugin,-u,lxqt_keep_messages)
    get_filename_component(libraries ${MINUX_THEME} DIRECTORY)
    string(APPEND CMAKE_CXX_STANDARD_LIBRARIES
        " ${MINUX_THEME} ${libraries}/libQt6XdgIconLoader.a ${libraries}/libQt6Svg.a")
endif()

# Packages for pkg-config, with all that a static one needs.
if(MINUX_STATIC)
    find_package(PkgConfig REQUIRED)
    pkg_check_modules(MINUX REQUIRED ${MINUX_STATIC})
    list(JOIN MINUX_STATIC_LDFLAGS " " libraries)
    string(APPEND CMAKE_CXX_STANDARD_LIBRARIES " ${libraries}")
endif()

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
