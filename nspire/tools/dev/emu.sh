#!/bin/bash
# install out/ into the emulator and run a harness flow: emu.sh SECONDS FLOW.fbs
source "$(dirname "$0")/env.sh"
SH=~/fb-kit/shots
mkdir -p "$SH"; rm -f "$SH"/*.png
bash "$H/tools/fbharness/run-install.sh" "$H/out/hzport.tns" "${DATA:-$H/out/hzport_data.tns}" ${1:-70} "$H/tools/fbharness/${2:-hzport-trees.fbs}" > /dev/null
cp ~/fb-kit/run/*.png "$SH/" 2>/dev/null
tr -cd '\11\12\15\40-\176' < ~/fb-kit/run/log.txt | grep -a 'serial' | grep -av 'Module ID\|chunk [2-9]/\|chunk [12][0-9]/\|frame' | cut -c1-200 | tail -${TAIL:-40}
