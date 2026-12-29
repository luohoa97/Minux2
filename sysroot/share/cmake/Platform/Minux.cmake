# There are no shared libraries, and files have the names that they have on Linux.
set(UNIX 1)
set(MINUX 1)
set_property(GLOBAL PROPERTY TARGET_SUPPORTS_SHARED_LIBS FALSE)
set(CMAKE_FIND_LIBRARY_PREFIXES "lib")
set(CMAKE_FIND_LIBRARY_SUFFIXES ".a")

# Headers and libraries are in `include` and `lib` directly, without a `usr`.
list(APPEND CMAKE_SYSTEM_PREFIX_PATH /)
