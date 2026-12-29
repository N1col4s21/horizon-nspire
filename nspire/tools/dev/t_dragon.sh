#!/bin/bash
source "$(dirname "$0")/env.sh"
O=$HOME/hz-shots/struct
mkdir -p $O
RUST_BACKTRACE=1 HZ_DRAGON=${1:-600} HZ_END=1 HZ_VISIT="30 0 0 0 0" HZ_SEED=${SEED:-42} timeout 1200 $PC $RES ~/hz-deco/worldgen ~/hzr.pack ~/hzr.atlas $O > ~/hz-dragon.log 2>&1
grep -a "dragon\|rror\|panic" ~/hz-dragon.log | head -60
