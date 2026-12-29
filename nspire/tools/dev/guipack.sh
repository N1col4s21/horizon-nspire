#!/bin/bash
# the GUI pack and the hand pack again (nspire-hudprobe), into RES and ~/hzr-calc
source "$(dirname "$0")/env.sh"
cd ~/horizon-upstream && cargo +nightly build --release -p nspire-hudprobe 2>&1 | grep -E "^error" -A10 | head -30
./target/release/nspire-hudprobe "$RES" ~/hzr-gui.pack | tail -2
./target/release/nspire-hudprobe --hand "$RES" ~/hzr-hand.pack | tail -2
cp ~/hzr-gui.pack "$RES/nspire-gui.pack"; cp ~/hzr-gui.pack ~/hzr-calc/nspire-gui.pack.tns
cp ~/hzr-hand.pack "$RES/nspire-hand.pack"; cp ~/hzr-hand.pack ~/hzr-calc/nspire-hand.pack.tns
