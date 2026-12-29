#!/bin/bash
source "$(dirname "$0")/env.sh"
$PC --trade-data "$RES" "$RES/nspire-trades"
O=$HOME/hz-shots/struct
HZ_TRADE=1 HZ_VISIT="${1:-40 0 40 0 30 trade}" HZ_SEED=${SEED:-42} timeout 900 $PC $RES ~/hz-deco/worldgen ~/hzr.pack ~/hzr.atlas $O > ~/hz-trade.log 2>&1
grep -a "trade\|rror\|panic" ~/hz-trade.log | head -40
