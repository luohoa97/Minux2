# The program that KSyntaxHighlighting runs while it's built, for this computer.
cmake_minimum_required(VERSION 3.25)
project(minux-kde-programs-tools CXX)
set(CMAKE_CXX_STANDARD 20)
set(CMAKE_RUNTIME_OUTPUT_DIRECTORY ${CMAKE_BINARY_DIR}/bin)
find_package(Qt6 REQUIRED COMPONENTS Core)
set(source ${KDE}/kf6-syntax-highlighting/src)
add_executable(katehighlightingindexer
    ${source}/indexer/katehighlightingindexer.cpp ${source}/lib/worddelimiters.cpp)
target_include_directories(katehighlightingindexer PRIVATE ${source}/lib)
target_link_libraries(katehighlightingindexer Qt6::Core)
