#!/bin/bash
source "$(dirname "$0")/env.sh"
O=$HOME/hz-shots/struct
HZ_ADV=1 HZ_VISIT="${1:-40 0 40 0 30 adv}" HZ_SEED=42 timeout 900 $PC $RES ~/hz-deco/worldgen ~/hzr.pack ~/hzr.atlas $O > ~/hz-adv.log 2>&1
grep -a "adv:\|rror\|panic" ~/hz-adv.log | head -20
