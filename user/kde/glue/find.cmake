# Runs right after each `project()`.

# The numbers of keys and buttons.
include_directories(SYSTEM ${MINUX_GLUE}/include ${MINUX_GLUE}/../../wlroots/other)

if(MINUX_FIND)
    find_package(Qt6 REQUIRED COMPONENTS ${MINUX_FIND})
endif()

# Examples, tests, handbooks and translations aren't in our copy of the sources, but some
# packages always want them.
if(NOT COMMAND _add_subdirectory)
    macro(add_subdirectory directory)
        if(EXISTS "${CMAKE_CURRENT_SOURCE_DIR}/${directory}" OR IS_ABSOLUTE "${directory}")
            _add_subdirectory(${ARGV})
        endif()
    endmacro()
endif()

# Qt's code generator asks the compiler which system this is, but without our settings, and
# then it hears Linux.
if(CMAKE_CXX_COMPILER_PREDEFINES_COMMAND)
    separate_arguments(MINUX_FLAGS NATIVE_COMMAND "${CMAKE_CXX_FLAGS}")
    list(INSERT CMAKE_CXX_COMPILER_PREDEFINES_COMMAND 1 ${MINUX_FLAGS})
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
