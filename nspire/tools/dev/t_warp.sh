#!/bin/bash
source "$(dirname "$0")/env.sh"
O=$HOME/hz-shots/warp; mkdir -p $O
HZ_WARP=1 HZ_VISIT="40 0 40 30 60 w" HZ_SEED=42 timeout 900 $PC $RES ~/hz-deco/worldgen ~/hzr.pack ~/hzr.atlas $O > ~/hz-warp.log 2>&1
grep -a "warp:\|panic\|rror" ~/hz-warp.log
