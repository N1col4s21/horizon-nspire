#!/bin/bash
source "$(dirname "$0")/env.sh"
export PATH="$HOME/Ndless/ndless-sdk/toolchain/install/bin:$PATH"
grep -a "ready\|playing" ~/hz-prof/emu.txt | cut -c1-220 | tail -4
python3 "$D/profmap.py" ~/fb-kit/run/prof.txt ~/hn-obj/hzport.elf ~/fb-kit/run/log.txt ${1:-50}
