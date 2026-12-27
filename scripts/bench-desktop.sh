#!/bin/sh
# Runs `pdfern-app --bench` on the GPU in a private, invisible GNOME session.
#   scripts/bench-desktop.sh <pdfern-app binary> <file.pdf>
set -eu
export APP="$1" PDF="$2"
exec dbus-run-session -- sh -c '
gnome-shell --headless --wayland --no-x11 --unsafe-mode --virtual-monitor 1500x1000@60 \
    --wayland-display pdfern-bench >/dev/null 2>&1 &
shell=$!
sleep 4
gdbus call --session --dest org.gnome.Shell --object-path /org/gnome/Shell \
    --method org.freedesktop.DBus.Properties.Set org.gnome.Shell OverviewActive "<false>" >/dev/null
sleep 1
env -u DISPLAY WAYLAND_DISPLAY=pdfern-bench timeout 40 "$APP" "$PDF" --bench
kill $shell' 2>/dev/null
