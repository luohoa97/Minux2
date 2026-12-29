#!/bin/sh
# Copies what Minux needs from unpacked releases into `source/`, without changing a file:
#   ./import.sh ~/Downloads/lxqt
# There, each package has a directory with its name from the list below. The releases are
# those that Ubuntu has as `NAME_VERSION.orig.tar.xz`:
#   kf6-extra-cmake-modules 6.30.0, kf6-kwindowsystem 6.30.0, layer-shell-qt 6.7.5,
#   libexif 0.6.26, libfm-qt 2.5.0, liblxqt 2.5.0, libqtxdg 4.5.0,
#   lxqt-build-tools 2.5.0, lxqt-config 2.5.0, lxqt-globalkeys 2.5.0,
#   lxqt-menu-data 2.5.0, lxqt-notificationd 2.5.0, lxqt-panel 2.5.0, lxqt-qtplugin 2.5.0,
#   lxqt-runner 2.5.0, lxqt-themes 2.5.0, muparser 2.3.4, pcmanfm-qt 2.5.0,
#   qt6-svg 6.11.2, wayland-protocols 1.50
# `minux.patch` has our changes. They get made in a copy for the build.
set -eu
from=$(realpath "$1")
cd "$(dirname "$0")"
rm -rf source
mkdir source
packages="kf6-extra-cmake-modules kf6-kwindowsystem layer-shell-qt libexif libfm-qt liblxqt
    libqtxdg lxqt-build-tools lxqt-config lxqt-globalkeys lxqt-menu-data
    lxqt-notificationd lxqt-panel lxqt-qtplugin lxqt-runner lxqt-themes muparser
    pcmanfm-qt qt6-svg wayland-protocols"
for package in $packages; do
    cp -r "$from/$package" source/
done
cd source
# What only the projects themselves use.
rm -rf */.[a-z]* */autotests */tests */test */examples */docs */coin */dist */util \
    */CHANGELOG */metainfo.yaml */*.doxygen */licenseRule.json
cp "$from/qt6-svg/.cmake.conf" qt6-svg/
# English only for now.
find . -name '*.ts' -delete
find . -name '*_*.desktop.yaml' -path '*/translations/*' -delete
rm -rf kf6-kwindowsystem/poqm
# Parts of the panel that need something Minux doesn't have.
for plugin in backlight colorpicker cpuload customcommand directorymenu dom kbindicator \
    mount networkmonitor qeyes sensors statusnotifier sysstat tray volume; do
    rm -rf "lxqt-panel/plugin-$plugin"
done
rm -f lxqt-panel/customcommand.png
# The service for global keys, of which the panel only needs the
# library and two files of the service.
rm -rf lxqt-globalkeys/config lxqt-globalkeys/autostart
find lxqt-globalkeys/daemon -type f ! -name "*.client.xml" ! -name "*.native.xml" -delete
# Settings for what Minux doesn't have, or doesn't have yet.
for part in config-brightness config-input config-locale config-monitor; do
    rm -rf "lxqt-config/lxqt-$part"
done
rm -rf lxqt-config/liblxqt-config-cursor lxqt-config/*.png lxqt-config/man lxqt-config/*/man
rm -rf lxqt-qtplugin/src/statusnotifieritem lxqt-qtplugin/src/lxqtsystemtrayicon.*
# Only the library, and nothing for Autotools or X11.
rm -rf libexif/auto-m4 libexif/binary-dist libexif/contrib libexif/doc libexif/m4m libexif/po
rm -f libfm-qt/src/xdndworkaround.* pcmanfm-qt/icons/*.png
rm -rf libfm-qt/src/tests
# The runner's service, and its icons for VirtualBox.
rm -rf lxqt-runner/autostart lxqt-runner/man lxqt-runner/*vbox-icons*
rm -rf muparser/samples muparser/test muparser/appveyor.yml muparser/Install.txt
# 26 MB of pictures.
rm -rf lxqt-themes/wallpapers
find . -type d -empty -delete
