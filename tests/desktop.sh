#!/usr/bin/env bash
# Run only under a private X server and session bus, always using demo data.
set -euo pipefail
state=$(mktemp -d)
export XDG_CONFIG_HOME="$state/config" XDG_STATE_HOME="$state/state"
export GTK_A11Y=none GSK_RENDERER=cairo GDK_BACKEND=x11
export G_DEBUG=fatal-criticals
target/debug/aurora-gtk --demo >"$state/output" 2>&1 &
app=$!
finish() {
    kill "$app" 2>/dev/null || true
    cat "$state/output"
    rm -rf "$state"
}
trap finish EXIT
win=$(timeout 20s xdotool search --sync --onlyvisible --name '^Aurora' | head -1)
xdotool windowfocus "$win"
# Exercise the read-only combined checkup and wait for the demo reveal.
xdotool key --clearmodifiers ctrl+Return
sleep 3
kill -0 "$app"
for size in '1070 780' '850 620'; do
    read -r width height <<< "$size"
    xdotool windowsize "$win" "$width" "$height"
    for key in ctrl+1 ctrl+2 ctrl+r ctrl+f Escape ctrl+3 ctrl+4 ctrl+r ctrl+5 ctrl+1; do
        xdotool key --clearmodifiers "$key"
        sleep 0.2
        kill -0 "$app"
    done
done
test ! -e "$XDG_STATE_HOME/aurora"
test ! -e "$XDG_CONFIG_HOME/aurora"
