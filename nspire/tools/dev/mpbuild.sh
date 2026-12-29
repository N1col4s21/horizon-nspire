#!/bin/bash
# Multiplayer builds: pc = hzport-pc (Linux), calc = hzport.tns, bridge = hzbridge.exe (Windows)
source "$(dirname "$0")/env.sh"
what="${1:-pc}"
case "$what" in
  pc)
    cd "$H/hzport" && CARGO_TARGET_DIR=$HOME/hn-target-pc cargo +nightly build --release --bin hzport-pc --message-format short 2>&1 | grep -E "^src.*(error|warning)|^error" | head -${2:-60}
    ;;
  calc)
    bash "$H/build-rust.sh" "$H/hzport" 2>&1 | grep -E "^error|^src.*error|Finished" -A7 | head -60
    bash "$H/link.sh" hzport "$H/out" hzport 2>&1 | grep -E "undefined|error|\.tns" | head
    ;;
  bridge)
    cd "$H/hzbridge" && CARGO_TARGET_DIR=$HOME/hn-target-win cargo build --release --target x86_64-pc-windows-gnu --message-format short 2>&1 | grep -E "^src.*(error|warning)|^error" | head -40
    cp ~/hn-target-win/x86_64-pc-windows-gnu/release/hzbridge.exe "$H/out/hzbridge.exe" && ls -la "$H/out/hzbridge.exe"
    ;;
esac
