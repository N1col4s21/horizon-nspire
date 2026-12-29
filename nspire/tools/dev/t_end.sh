#!/bin/bash
source "$(dirname "$0")/env.sh"
O=$HOME/hz-shots/struct
HZ_END=1 HZ_VISIT="$1" HZ_SEED=${SEED:-42} timeout 900 $PC $RES ~/hz-deco/worldgen ~/hzr.pack ~/hzr.atlas $O > ~/hz-end.log 2>&1
grep -a "visit\|rror\|panic" ~/hz-end.log | head -20
