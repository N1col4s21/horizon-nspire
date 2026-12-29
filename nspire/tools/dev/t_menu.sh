#!/bin/bash
source "$(dirname "$0")/env.sh"
bash "$D/pcbuild.sh"
mkdir -p /tmp/hz-menu
timeout 900 $PC $RES ~/hz-deco/worldgen ~/hzr.pack ~/hzr.atlas /tmp/hz-menu > ~/hz-menu.log 2>&1
grep -a "^m[0-9]\|rror\|panic" ~/hz-menu.log | head -20
O=$HOME/hz-shots
cp /tmp/hz-menu/m*.png $O/ 2>&1
