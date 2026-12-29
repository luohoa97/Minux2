#!/bin/sh
# Copies the icons that LXQt's programs use from an unpacked breeze-icons (this has 6.30.0)
# into `files/`:
#   ./icons.sh ~/Downloads/breeze-icons
set -eu
from=$(realpath "$1")
cd "$(dirname "$0")/files/usr/share/icons"
rm -rf breeze
mkdir breeze
cp "$from/COPYING-ICONS" "$from/COPYING.LIB" breeze/
names="application-x-executable applications-all applications-development applications-engineering
    applications-accessories applications-games applications-graphics applications-internet applications-multimedia
    applications-office applications-other applications-science applications-system
    application-octet-stream application-pdf application-x-archive audio-x-generic
    emblem-symbolic-link folder-documents folder-download folder-pictures folder-music
    font-x-generic image-x-generic package-x-generic tab-new text-x-script
    video-x-generic view-hidden view-list-details view-list-icons view-list-text
    view-list-tree view-preview view-sort-ascending window-new
    applications-utilities bookmark-new bookmark-remove bookmarks computer configure
    configure-toolbars dialog-cancel dialog-close dialog-error dialog-information dialog-ok
    dialog-warning document-open document-save drive-harddisk edit-clear edit-clear-all
    edit-copy edit-cut edit-delete edit-find edit-paste edit-rename folder folder-new
    folder-open go-down go-home go-next go-previous go-up help-about internet-web-browser
    list-add list-remove media-eject preferences-desktop preferences-desktop-color
    preferences-desktop-filetype-association preferences-desktop-font
    preferences-desktop-icons preferences-desktop-notification
    preferences-desktop-notification-bell preferences-desktop-theme preferences-other preferences-plugin
    preferences-system process-stop
    system-file-manager system-lock-screen system-log-out
    system-reboot system-search
    system-shutdown system-suspend system-suspend-hibernate text-html
    text-x-generic transform-move unknown user-desktop user-home user-trash
    utilities-terminal view-refresh window-close"
directories=
sections=
for context in actions:Actions apps:Applications categories:Categories devices:Devices \
    mimetypes:MimeTypes places:Places preferences:Preferences status:Status; do
    for size in 16 22 32 48; do
        directory=${context%:*}/$size
        mkdir -p "breeze/$directory"
        for name in $names; do
            # Many are links to another one.
            cp -L "$from/icons/$directory/$name.svg" "breeze/$directory/" 2>/dev/null || :
        done
        rmdir "breeze/$directory" 2>/dev/null && continue
        directories=$directories${directories:+,}$directory
        sections="$sections
[$directory]
Context=${context#*:}
Size=$size
Type=Scalable
MinSize=$((size == 16 ? 8 : size))
MaxSize=$((size == 48 ? 512 : size + 9))
"
    done
done
find breeze -type d -empty -delete
cat > breeze/index.theme <<END
[Icon Theme]
Name=Breeze
Comment=The icons that LXQt uses here, from KDE's Breeze
Inherits=hicolor
Directories=$directories
$sections
END
