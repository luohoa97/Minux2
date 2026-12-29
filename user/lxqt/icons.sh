#!/bin/sh
# Copies the icons that LXQt and the programs on it use from an unpacked breeze-icons
# (this has 6.30.0) into `files/`:
#   ./icons.sh ~/Downloads/breeze-icons
set -eu
from=$(realpath "$1")
cd "$(dirname "$0")/files/usr/share/icons"
rm -rf breeze
mkdir breeze
cp "$from/COPYING-ICONS" "$from/COPYING.LIB" breeze/
names="application-exit application-x-executable applications-accessories applications-all
    applications-development applications-engineering applications-games
    applications-graphics applications-internet applications-multimedia
    applications-office applications-other applications-science applications-system
    applications-utilities bookmark-new bookmark-remove bookmarks computer configure
    configure-toolbars dialog-cancel dialog-close dialog-error dialog-information
    dialog-ok dialog-warning document-open document-open-recent document-print
    document-properties document-save document-save-as drive-harddisk edit-clear
    edit-clear-all edit-copy edit-cut edit-delete edit-find edit-paste edit-redo
    edit-rename edit-select-all edit-undo folder folder-new folder-open go-down go-first
    go-home go-jump go-last go-next go-previous go-up help-about help-contents
    internet-web-browser list-add list-remove media-eject media-playback-pause
    media-playback-start media-seek-backward media-skip-forward object-flip-horizontal
    object-flip-vertical object-rotate-left object-rotate-right preferences-desktop
    preferences-desktop-color preferences-desktop-filetype-association
    preferences-desktop-font preferences-desktop-icons
    preferences-desktop-notification preferences-desktop-notification-bell
    preferences-desktop-theme
    preferences-other preferences-plugin preferences-system process-stop
    system-file-manager system-lock-screen system-log-out system-reboot system-search
    system-shutdown system-suspend system-suspend-hibernate tab-new text-html
    text-x-generic transform-move unknown user-desktop user-home user-trash
    utilities-terminal view-fullscreen view-refresh view-restore window-close window-new
    zoom-fit-best zoom-in zoom-original zoom-out"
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
