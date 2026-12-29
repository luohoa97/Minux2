#!/bin/sh
# Copies the general part of libdrm from a release, unchanged. Replaces `source` and
# `generated`. Needs Python.
#
#   ./import.sh ~/Downloads/libdrm-2.4.134
set -eu

here=$(cd "$(dirname "$0")" && pwd)
cd "$1"
rm -rf "$here/source" "$here/generated"
mkdir -p "$here/source/include/drm" "$here/generated"
cp libdrm_lists.h libdrm_macros.h libsync.h util_*.h xf86atomic.h xf86drm*.[ch] "$here/source"
rm "$here/source/xf86drmSL.c"
cp include/drm/*.h "$here/source/include/drm"
python3 gen_table_fourcc.py include/drm/drm_fourcc.h \
    "$here/generated/generated_static_table_fourcc.h"
