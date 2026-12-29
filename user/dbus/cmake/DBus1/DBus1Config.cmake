# What CMake wants to know about the library of D-Bus. Its own file for this comes from its
# own build.
get_filename_component(DBus1_ROOT_DIR "${CMAKE_CURRENT_LIST_DIR}/../../.." ABSOLUTE)
set(DBus1_VERSION "1.16.4")
set(DBus1_INCLUDE_DIR "${DBus1_ROOT_DIR}/include/dbus-1.0")
set(DBus1_INCLUDE_DIRS "${DBus1_INCLUDE_DIR}")
set(DBus1_LIBRARY "${DBus1_ROOT_DIR}/lib/libdbus-1.a")
set(DBus1_LIBRARIES dbus-1)
if(NOT TARGET dbus-1)
    add_library(dbus-1 STATIC IMPORTED GLOBAL)
    set_target_properties(dbus-1 PROPERTIES
        IMPORTED_LOCATION "${DBus1_LIBRARY}"
        INTERFACE_INCLUDE_DIRECTORIES "${DBus1_INCLUDE_DIR}")
endif()
