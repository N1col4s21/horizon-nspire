#!/bin/bash
source "$(dirname "$0")/env.sh"
O=~/hz-oom; mkdir -p $O
HZ_BIG=bt HZ_BIG_MIN=400000 HZ_VISIT="8 108 70 0 0 oom" HZ_SEED=12345 timeout 900 $PC $RES ~/hz-deco/worldgen ~/hzr.pack ~/hzr.atlas $O > ~/hz-oom.log 2>&1
grep -a "visit\|big\|BIG\|rror\|panic" ~/hz-oom.log | head -20
grep -a -A25 "big" ~/hz-oom.log | grep -a "hzport\|horizon_world\|structures" | head -30
