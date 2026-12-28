#!/usr/bin/env bash
# Run in a private X server, e.g. xvfb-run -a -s '-screen 0 1440x960x24' \
#   bash scripts/test-desktop.sh target/release/starfold
set -euo pipefail
binary=${1:-target/debug/starfold}
private=$(mktemp -d)
pid=
cleanup() {
  if [[ -n $pid ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" || true; fi
  rm -rf -- "$private"
}
trap cleanup EXIT
unset WAYLAND_DISPLAY WAYLAND_SOCKET PT_PICKER_OUTPUT PT_PICK_MULTIPLE PT_PICK_DIRECTORY PT_SAVE_NAME
export STARFOLD_DIR="$private/app" STARFOLD_CONFIG_DIR="$private/config" XDG_RUNTIME_DIR="$private"
mkdir -p "$private/files/Folder" "$STARFOLD_CONFIG_DIR" "$STARFOLD_DIR"
printf '[ui]\ntheme = "playtronics"\npresentation = "cells"\n' > "$STARFOLD_CONFIG_DIR/config.toml"
cp "$STARFOLD_CONFIG_DIR/config.toml" "$STARFOLD_DIR/config.toml"
touch "$private/files/Document.pdf"
launch() {
  "$binary" "$private/files" </dev/null &
  pid=$!
  win=$(timeout 15 xdotool search --all --onlyvisible --sync --pid "$pid" --name 'STAR/FOLD')
  xdotool windowfocus "$win"
  sleep 1
}
finish() {
  timeout 10 tail --pid="$pid" -f /dev/null
  wait "$pid"
  pid=
}
launch
# Exercise the window's real clipboard shortcut translation on a private display.
xdotool key --delay 120 End ctrl+c Home Return
sleep .3
xdotool key ctrl+v
for _ in {1..50}; do
  [[ -f "$private/files/Folder/Document.pdf" ]] && break
  sleep .1
done
test -f "$private/files/Folder/Document.pdf"
test -f "$private/files/Document.pdf"
xdotool key F9 q
finish
export PT_SAVE_NAME='example.txt' PT_PICKER_OUTPUT="$private/selection"
launch
xdotool key Escape
finish
test ! -e "$PT_PICKER_OUTPUT"
launch
eval "$(xdotool getwindowgeometry --shell "$win" | grep -E '^(WIDTH|HEIGHT)=[0-9]+$')"
xdotool mousemove --window "$win" "$((WIDTH-66))" "$((HEIGHT-26))" click 1
finish
test "$(cat "$PT_PICKER_OUTPUT")" = "$private/files/example.txt"
test ! -e "$private/files/example.txt"
