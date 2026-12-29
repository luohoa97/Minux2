function browser --description 'Open web pages in your browser, and go on'
    if not set -q BROWSER
        echo 'browser: There is none here. BROWSER can say which one to use.' >&2
        return 1
    end
    set -l before "$last_pid"
    command $BROWSER $argv &
    # So that the prompt says nothing once the window is closed.
    test "$last_pid" != "$before"; and disown $last_pid
end
