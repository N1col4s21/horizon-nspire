#!/bin/bash
source "$(dirname "$0")/env.sh"
bash "$D/pcbuild.sh"
mkdir -p /tmp/hz-test
HZ_HOLDERS=1 HZ_MOB_PLAY=1 HZ_SEED=42 timeout 900 $PC $RES ~/hz-deco/worldgen ~/hzr.pack ~/hzr.atlas /tmp/hz-test 2>&1 | grep -a "holders:\|rror\|panic" | head -80
for f in chest chest-double furnace; do cp /tmp/hz-test/$f.png $HOME/hz-shots/ 2>/dev/null; done
