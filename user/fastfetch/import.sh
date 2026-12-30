#!/bin/sh
# Copies what Minux needs from a release of fastfetch, unchanged: the files in `files`, all
# headers, and the lists of logos. Replaces `source` and `generated`, which has what fastfetch's
# own build makes out of its texts and logos. Needs Python.
#
#   ./import.sh ~/Downloads/fastfetch-2.73.1
set -eu

here=$(cd "$(dirname "$0")" && pwd)
release=$(cd "$1" && pwd)

rm -rf "$here/source" "$here/generated"
mkdir "$here/source" "$here/generated"
cd "$release"
cp LICENSE "$here/source"
# Headers for other systems stay behind.
{
    cat "$here/files"
    find src -name '*.h' -o -path 'src/logo/ascii/*.inc' |
        grep -v -e '/apple/' -e '/windows/' -e '/android/' -e '/haiku/' \
            -e '3rdparty/display-library' -e '3rdparty/pawnio' -e '3rdparty/sixel' \
            -e 'logo/image/' -e 'detection/gpu/.*\(adl\|igcl\|nvapi\|nvml\|mtml\|d3d\|_drm\)'
} | while read -r file; do
    mkdir -p "$here/source/$(dirname "$file")"
    cp "$file" "$here/source/$file"
done
python3 -I "$here/generate.py" "$release" "$here/generated"
