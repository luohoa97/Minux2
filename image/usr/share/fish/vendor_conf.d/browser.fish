# `help` waits for browsers that it doesn't know, and this one's window can stay open. There
# is no BROWSER where nothing shows windows.
if set -q BROWSER; and not set -q fish_help_browser
    set -g fish_help_browser browser
end
