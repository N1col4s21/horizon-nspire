#!/bin/bash
# Builds fbharness in WSL from the Firebird source on the Windows side.
set -e
HERE="$(cd "$(dirname "$0")" && pwd)"
SRC="/mnt/c/Users/YOU/Downloads/firebird-master/firebird-master"
WORK="$HOME/fb-hn"
if [ ! -d "$WORK/core" ]; then
  mkdir -p "$WORK"
  cp -r "$SRC/core" "$SRC/headless" "$WORK/"
fi
cp "$HERE/main.cpp" "$WORK/headless/main.cpp"
cp "$HERE/gif_stub.cpp" "$WORK/core/gif.cpp"
cd "$WORK/headless"
make -j"$(nproc)" OUTPUT=fbharness 2>&1 | grep -E "error|Error|warning: unused" | head -40 || true
ls -la "$WORK/headless/fbharness"
