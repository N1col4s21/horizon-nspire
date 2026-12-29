#!/bin/bash
source "$(dirname "$0")/env.sh"
export PATH="$HOME/Ndless/ndless-sdk/toolchain/install/bin:$PATH"
python3 "$D/profhot.py" ~/fb-kit/run/prof.txt ~/hn-obj/hzport.elf ~/fb-kit/run/log.txt "$1" ${2:-6}
