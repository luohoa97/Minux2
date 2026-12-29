# Runs right after each `project()`.
if(MINUX_FIND)
    find_package(Qt6 REQUIRED COMPONENTS ${MINUX_FIND})
endif()

# Examples, tests, handbooks and translations aren't in our copy of the sources, but some
# packages always want them.
macro(add_subdirectory directory)
    if(EXISTS "${CMAKE_CURRENT_SOURCE_DIR}/${directory}" OR IS_ABSOLUTE "${directory}")
        _add_subdirectory(${ARGV})
    endif()
endmacro()
