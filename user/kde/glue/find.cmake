# Runs right after each `project()`.

# The numbers of keys and buttons.
include_directories(SYSTEM ${MINUX_GLUE}/include ${MINUX_GLUE}/../../wlroots/other)

# So that the linker can put all of it into shared libraries. CMake's own setting for this could
# also make the programs movable, which Minux doesn't load.
add_compile_options("$<$<COMPILE_LANGUAGE:C,CXX>:-fPIC>")

# KWin installs these too, but only what our KWin has. Without this, a second build would take
# that one, because it's there by then.
set(KWinDBusInterface_DIR "${MINUX_GLUE}/lib/cmake/KWinDBusInterface" CACHE PATH "" FORCE)

if(MINUX_FIND)
    find_package(Qt6 REQUIRED COMPONENTS ${MINUX_FIND})
endif()

# Some packages of KDE say that they need this, but don't look for it.
if(PROJECT_IS_TOP_LEVEL)
    find_package(PkgConfig QUIET)
    pkg_check_modules(XKBCOMMON QUIET IMPORTED_TARGET xkbcommon)
endif()

# Examples, tests, handbooks and translations aren't in our copy of the sources, but some
# packages always want them. MINUX_SKIP lists more that a package can do without here, as
# paths in it.
if(NOT COMMAND _add_subdirectory)
    macro(add_subdirectory directory)
        if(IS_ABSOLUTE "${directory}")
            _add_subdirectory(${ARGV})
        else()
            file(RELATIVE_PATH minux_directory "${CMAKE_SOURCE_DIR}" "${CMAKE_CURRENT_SOURCE_DIR}/${directory}")
            string(REGEX REPLACE "/$" "" minux_directory "${minux_directory}")
            if(EXISTS "${CMAKE_CURRENT_SOURCE_DIR}/${directory}" AND NOT minux_directory IN_LIST MINUX_SKIP)
                _add_subdirectory(${ARGV})
            endif()
        endif()
    endmacro()
endif()

# MINUX_WITHOUT lists packages that only the skipped parts need, or that have a stand-in in
# `without`. This says that they were found. A name can be a component, such as KF6Wallet.
if(MINUX_WITHOUT AND NOT COMMAND _find_package)
    macro(find_package name)
        if("${name}" IN_LIST MINUX_WITHOUT)
            set(${name}_FOUND TRUE)
        else()
            set(minux_words ${ARGV})
            foreach(minux_word ${ARGN})
                if("${name}${minux_word}" IN_LIST MINUX_WITHOUT)
                    list(REMOVE_ITEM minux_words ${minux_word})
                endif()
            endforeach()
            _find_package(${minux_words})
        endif()
    endmacro()
    foreach(minux_name ${MINUX_WITHOUT})
        include("${MINUX_GLUE}/without/${minux_name}.cmake" OPTIONAL)
    endforeach()
endif()

# Qt's code generator asks the compiler which system this is, but without our settings, and
# then it hears Linux.
if(CMAKE_CXX_COMPILER_PREDEFINES_COMMAND)
    separate_arguments(MINUX_FLAGS NATIVE_COMMAND "${CMAKE_CXX_FLAGS}")
    list(INSERT CMAKE_CXX_COMPILER_PREDEFINES_COMMAND 1 ${MINUX_FLAGS})
endif()

# Some plugins aren't told that they'll be linked into a program. And some packages have
# helpers that only their own plugins use, which would be in those plugins otherwise.
if(NOT COMMAND _add_library)
    macro(add_library name)
        _add_library(${ARGV})
        set(minux_words ${ARGV})
        if("MODULE" IN_LIST minux_words OR "SHARED" IN_LIST minux_words)
            target_compile_definitions(${name} PRIVATE QT_STATICPLUGIN)
        elseif("STATIC" IN_LIST minux_words AND NOT MINUX_PROGRAMS AND NOT "IMPORTED" IN_LIST minux_words)
            install(TARGETS ${name} ARCHIVE DESTINATION lib)
        endif()
    endmacro()
endif()

# KDE's packages tell others which packages to look for, but not those that only matter if
# everything is static. So look for what the libraries say they need, before CMake checks it.
function(minux_package library result)
    string(REGEX REPLACE "^([A-Za-z0-9]+)::(.*)$" "\\1;\\2" parts "${library}")
    list(GET parts 0 family)
    list(GET parts 1 name)
    # Some packages have more than one library.
    if(family STREQUAL "KF6")
        string(REGEX REPLACE "^(Config|Sonnet|KIO|KCMUtils)(Core|Gui|Ui|Qml|Quick|Widgets|FileWidgets)$" "\\1" name "${name}")
        if(library STREQUAL "KF6::ConfigWidgets")
            set(name ConfigWidgets)
        endif()
    endif()
    set(${result} "${family}${name}" PARENT_SCOPE)
endfunction()

macro(minux_find_all)
    set(minux_again ON)
    set(minux_tried "")
    while(minux_again)
        set(minux_again OFF)
        get_property(minux_targets DIRECTORY PROPERTY IMPORTED_TARGETS)
        foreach(minux_target ${minux_targets})
            get_property(minux_links TARGET ${minux_target} PROPERTY INTERFACE_LINK_LIBRARIES)
            string(REGEX MATCHALL "(KF6|Qt6)::[A-Za-z0-9]+" minux_links "${minux_links}")
            foreach(minux_link ${minux_links})
                if(NOT TARGET ${minux_link} AND NOT minux_link IN_LIST minux_tried)
                    list(APPEND minux_tried ${minux_link})
                    minux_package(${minux_link} minux_name)
                    find_package(${minux_name} QUIET)
                    set(minux_again ON)
                endif()
            endforeach()
        endforeach()
    endwhile()
endmacro()
if(PROJECT_IS_TOP_LEVEL)
    cmake_language(DEFER CALL minux_find_all)
endif()

# Programs here are one file, so whatever a program would load while it runs has to be in it.
# This finds the plugins, writes the code that tells Qt and KDE about them, and links them.
#
# MINUX_PROGRAMS: targets that are programs.
# MINUX_PLUGINS: patterns for the plugins of Qt and of the packages before this one, such as
# `plugins/kf6/kio/*`.
# MINUX_NOT_LINKED: what to leave out of those, as a regular expression, because it has a class
# with the same name as another one that the program needs.
# MINUX_QML: whether a program shows windows written in QML.
function(minux_symbols pattern result)
    execute_process(
        COMMAND ${CMAKE_NM} -g --defined-only ${ARGN}
        OUTPUT_VARIABLE symbols ERROR_QUIET COMMAND_ERROR_IS_FATAL ANY)
    string(REGEX MATCHALL "${pattern}" symbols "${symbols}")
    list(REMOVE_DUPLICATES symbols)
    set(${result} "${symbols}" PARENT_SCOPE)
endfunction()

# The pages of System Settings would be libraries of their own, and several have classes with the
# same names. In one program, the linker would silently take the first one for all of them. So this
# makes one object of each page, where only the plugin itself can be seen from outside.
function(minux_page archive result)
    get_filename_component(name "${archive}" NAME_WE)
    set(object "${CMAKE_BINARY_DIR}/pages/${name}.o")
    file(MAKE_DIRECTORY "${CMAKE_BINARY_DIR}/pages")
    add_custom_command(
        OUTPUT "${object}"
        COMMAND "${MINUX_LINKER}" -r --force-group-allocation -o "${object}.all" --whole-archive "${archive}"
        COMMAND "${MINUX_OBJCOPY}" --wildcard "--keep-global-symbol=_Z*qt_static_plugin_*" "${object}.all" "${object}"
        COMMAND "${CMAKE_COMMAND}" -E rm "${object}.all"
        DEPENDS "${archive}"
        VERBATIM)
    set(${result} "${object}" PARENT_SCOPE)
endfunction()

function(minux_plugins)
    set(qt "${QT6_INSTALL_PREFIX}")
    # Qt also puts itself into this list.
    foreach(prefix ${CMAKE_PREFIX_PATH})
        if(EXISTS "${prefix}/lib/libQt6Quick.a" AND NOT prefix STREQUAL qt)
            set(kde "${prefix}")
        endif()
    endforeach()
    # A program can also be built without any library of KDE.
    set(core "")
    if(TARGET KF6::CoreAddons)
        set(core KF6::CoreAddons)
    endif()
    set(code "#include <QtPlugin>\n#include <QPluginLoader>\nvoid kRegisterStaticPluginFunction(const QString &, const QString &, QStaticPlugin);\n")
    set(body "")
    set(archives "")
    set(pages "")
    foreach(prefix "${qt}" "${kde}")
        foreach(pattern ${MINUX_PLUGINS})
            file(GLOB_RECURSE found RELATIVE "${prefix}" "${prefix}/${pattern}.a" "${prefix}/lib/${pattern}.a")
            # Only System Settings asks for its pages by their directory.
            if(NOT pattern MATCHES "/kcms")
                list(FILTER found EXCLUDE REGEX "plugins/plasma/kcms/")
            endif()
            if(MINUX_NOT_LINKED)
                list(FILTER found EXCLUDE REGEX "${MINUX_NOT_LINKED}")
            endif()
            foreach(archive ${found})
                if(archive MATCHES "plugins/plasma/kcms/")
                    minux_page("${prefix}/${archive}" page)
                    list(APPEND pages "${page}")
                else()
                    list(APPEND archives "${prefix}/${archive}")
                endif()
                minux_symbols("_Z[0-9]+qt_static_plugin_[A-Za-z0-9_]+v" names "${prefix}/${archive}")
                foreach(name ${names})
                    string(REGEX REPLACE "^_Z[0-9]+(.*)v$" "\\1" name "${name}")
                    string(APPEND code "const QStaticPlugin ${name}();\n")
                    string(APPEND body "    qRegisterStaticPluginFunction(${name}());\n")
                    # KDE also looks for its own by directory and name.
                    if(archive MATCHES "plugins/(.*)/(lib)?([^/]+)\\.a$" AND prefix STREQUAL kde AND core)
                        string(APPEND body "    kRegisterStaticPluginFunction(QStringLiteral(\"${CMAKE_MATCH_3}\"), QStringLiteral(\"${CMAKE_MATCH_1}\"), ${name}());\n")
                    endif()
                endforeach()
            endforeach()
        endforeach()
    endforeach()

    # A library that nobody loads doesn't get to add what it has inside, such as icons.
    file(GLOB libraries "${kde}/lib/lib*.a" "${qt}/lib/lib*.a")
    if(MINUX_QML)
        minux_symbols("_Z[0-9]+qInitResources_[A-Za-z0-9_]+v" names ${libraries} ${archives})
        # The same for those of Qt's build system, which are files of their own.
        file(GLOB_RECURSE objects "${kde}/*/objects-Release/*.o" "${qt}/*/objects-Release/*.o")
    else()
        file(GLOB widgets "${kde}/lib/libKF6*.a")
        minux_symbols("_Z[0-9]+qInitResources_[A-Za-z0-9_]+v" names ${widgets} ${archives})
        list(FILTER names EXCLUDE REGEX "qmake_|_raw_")
        set(objects "")
    endif()
    foreach(name ${names})
        string(REGEX REPLACE "^_Z[0-9]+(.*)v$" "\\1" name "${name}")
        string(APPEND code "int ${name}();\n")
        string(APPEND body "    ${name}();\n")
    endforeach()

    # A module of QML with a plugin written by hand doesn't mention the types it has.
    minux_symbols("_Z[0-9]+qml_register_types_[A-Za-z0-9_]+v" names ${archives})
    foreach(name ${names})
        string(REGEX REPLACE "^_Z[0-9]+(.*)v$" "\\1" name "${name}")
        string(APPEND code "void ${name}();\n")
        string(APPEND body "    static void (*volatile ${name}_)() = ${name};\n    (void)${name}_;\n")
    endforeach()

    set(source "${CMAKE_BINARY_DIR}/minux-plugins.cpp")
    file(CONFIGURE OUTPUT "${source}" CONTENT "${code}static bool registered = [] {\n${body}    return true;\n}();\n" @ONLY)
    # The program may be in another directory, which doesn't know how these get made.
    if(pages)
        add_custom_target(minux-pages DEPENDS ${pages})
    endif()
    foreach(program ${MINUX_PROGRAMS})
        if(pages)
            add_dependencies(${program} minux-pages)
        endif()
        target_sources(${program} PRIVATE "${source}" "${MINUX_GLUE}/bus.cpp" "${MINUX_GLUE}/../../lxqt/glue/messages.c")
        # `target_link_libraries` would have to be written the way each program writes it.
        set_property(TARGET ${program} APPEND PROPERTY LINK_LIBRARIES
            ${core} Qt6::DBus ${objects} ${pages}
            -Wl,--wrap=_ZNK15QDBusConnection9interfaceEv
            # Two libraries of KDE carry their own copy of the same little helper.
            -Wl,-z,muldefs
            -Wl,--start-group ${archives} ${libraries} -Wl,--end-group)
    endforeach()
endfunction()
if(PROJECT_IS_TOP_LEVEL AND MINUX_PROGRAMS)
    cmake_language(DEFER CALL minux_plugins)
endif()
