#!/bin/bash
# Builds Horizon's prepared resources (incl. the worldgen bundle) from the
# user's own Minecraft 26.3: client from the launcher folder, server jar
# downloaded from Mojang's link in 26.3.json (both sha1-checked by Horizon).
# Libraries: the launcher's, plus the Linux natives it never downloads on
# Windows (tools/fetch_linux_natives.py builds ~/mc26.3/libraries).
# Output: ~/horizon-upstream/.local/
set -e
export PATH="$HOME/.cargo/bin:$PATH"
cd ~/horizon-upstream
cargo +stable build --release -p horizon-prepare
./target/release/horizon-prepare --prepare \
  --server-jar "$HOME/mc26.3/server.jar" \
  --minecraft-dir "/mnt/c/Users/YOU/AppData/Roaming/.minecraft" \
  --libraries-dir "$HOME/mc26.3/libraries" \
  --java-home /usr/lib/jvm/java-25-openjdk-amd64
du -sh .local/* 2>/dev/null
