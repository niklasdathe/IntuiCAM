#!/bin/bash
# Takes a real screenshot of the desktop app on a machine without a screen or graphics card.
#
#   cargo build --release -p intuicam-app
#   scripts/app_screenshot.sh out.png assets/models/showcase_shaft.intuicam
#
# Everything after the picture's name goes to the app. The safety notice opens first:
#   CLICKS="876,1206 1800,1276" ticks its box and continues (positions at SCALE=2)
#   CLICKS="876,1206 1800,1276 1814,258" also switches the toolpaths to 3D
# SCROLL="2400,1500" scrolls the panel under that point to its end before the picture.
# START: seconds before the first click, WAIT: seconds after each click.
# Debian/Ubuntu packages: xvfb xdotool imagemagick mesa-vulkan-drivers libegl1
#   libgl1-mesa-dri libxkbcommon-x11-0 libxcursor1 libxi6 libxrandr2
set -euo pipefail
out=${1:?usage: app_screenshot.sh OUT.png [app arguments]}
shift
app=${APP:-target/release/intuicam-app}
[ -x "$app" ] || { echo "$app is missing: cargo build --release -p intuicam-app" >&2; exit 1; }

export DISPLAY=:${DISPLAY_NUMBER:-97}
export WINIT_X11_SCALE_FACTOR=${SCALE:-2}
home=$(mktemp -d) # a first start, without settings kept from the last one
pids=()
trap 'kill "${pids[@]}" 2>/dev/null || true; rm -rf "$home"' EXIT

Xvfb "$DISPLAY" -screen 0 3000x1900x24 >/dev/null 2>&1 &
pids+=($!)
sleep 1
env -u WAYLAND_DISPLAY HOME="$home" XDG_DATA_HOME="$home" "$app" "$@" >"$home/app.log" 2>&1 &
pids+=($!)

window=
for _ in $(seq 60); do
    window=$(xdotool search --onlyvisible --name '^IntuiCAM$' 2>/dev/null | head -1 || true)
    [ -n "$window" ] && break
    sleep 0.5
done
[ -n "$window" ] || { echo "no window appeared:" >&2; cat "$home/app.log" >&2; exit 1; }
sleep "${START:-8}"
for click in ${CLICKS:-}; do
    xdotool mousemove --window "$window" "${click%,*}" "${click#*,}" click 1
    sleep "${WAIT:-5}"
done
if [ -n "${SCROLL:-}" ]; then
    xdotool mousemove --window "$window" "${SCROLL%,*}" "${SCROLL#*,}"
    xdotool click --repeat 40 --delay 30 5
    sleep 2
fi
import -window "$window" "$out"
