#!/bin/sh
# Copies what Minux needs from an unpacked release of LLVM into `source/`:
#   ./import.sh ~/Downloads/llvm-project-20.1.8.src
set -eu
from=$(realpath "$1")
cd "$(dirname "$0")"
rm -rf source
mkdir -p source/libcxx source/libcxxabi source/libunwind source/libc
cp -r "$from/libcxx/include" "$from/libcxx/src" "$from/libcxx/LICENSE.TXT" source/libcxx/
cp -r "$from/libcxxabi/include" "$from/libcxxabi/src" source/libcxxabi/
cp -r "$from/libunwind/include" "$from/libunwind/src" source/libunwind/
# Old headers for C++ from 2003, and parts for other systems.
rm -rf source/libcxx/include/__cxx03 source/libcxx/src/experimental source/libcxx/src/pstl
rm -rf source/libcxx/src/support/ibm source/libcxx/src/support/win32 source/libcxxabi/src/vendor source/libcxxabi/src/aix_state_tab_eh.inc
# The library reads numbers with a fraction with these headers from LLVM's C library.
# It doesn't matter that our C library is missing here.
clang++ -std=c++23 -nostdinc++ -M -MG -D_LIBCPP_BUILDING_LIBRARY \
    -DLIBC_NAMESPACE=__llvm_libc_common_utils -Iconfig -Isource/libcxx/include \
    -Isource/libcxx/src -I"$from/libc" "$from/libcxx/src/charconv.cpp" |
    tr ' ' '\n' | grep "^$from/libc/" | sort -u | while read -r file; do
    to=source/libc/${file#"$from/libc/"}
    mkdir -p "$(dirname "$to")"
    cp "$file" "$to"
done
