#!/bin/bash
source "$(dirname "$0")/env.sh"
O=$HOME/hz-shots/struct
mkdir -p $O
HZ_SDEBUG=1 HZ_VISIT="$1" HZ_SEED=${SEED:-42} timeout 900 $PC $RES ~/hz-deco/worldgen ~/hzr.pack ~/hzr.atlas $O > ~/hz-visit.log 2>&1
grep -a "visit\|structures: mob\|rror\|panic" ~/hz-visit.log | head -20
