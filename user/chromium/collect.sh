#!/bin/sh
# Collects a finished build as a directory laid out like a hatpak, with the archive that
# package.sha256 names beside it.
#
# Usage: collect.sh CHROMIUM_SOURCE BUILD_DIRECTORY NEW_DIRECTORY
set -eu
here=$(cd "$(dirname "$0")" && pwd)
source=$1 build=$2 to=$3
mkdir -p "$to/bin" "$to/share/chromium/locales" "$to/share/needs" "$to/share/applications" "$to/share/icons"
"$source/third_party/llvm-build/Release+Asserts/bin/llvm-strip" -o "$to/bin/chromium" "$build/chrome"
for name in resources.pak chrome_100_percent.pak chrome_200_percent.pak icudtl.dat snapshot_blob.bin; do
    cp "$build/$name" "$to/share/chromium/"
done
cp "$source/LICENSE" "$to/share/chromium/"
for file in "$build"/locales/*.pak; do
    case $file in
    *_FEMININE* | *_MASCULINE* | *_NEUTER* | *-XB* | *-XA*) ;;
    *) cp "$file" "$to/share/chromium/locales/" ;;
    esac
done
cp "$source/chrome/app/theme/chromium/product_logo_128.png" "$to/share/icons/chromium.png"
cp "$here/about" "$to/"
cp "$here/chromium.needs" "$to/share/needs/"
cp "$here/chromium.desktop" "$to/share/applications/"
version=$(sed -n 's/^version //p' "$here/about")
archive=$(cd "$(dirname "$to")" && pwd)/chromium-$version.tar.xz
tar -C "$to" --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -cf - about bin share | xz -T0 -3 >"$archive"
(cd "$(dirname "$archive")" && sha256sum "chromium-$version.tar.xz") >"$here/package.sha256"
echo "$archive"
