#!/bin/bash
source "$(dirname "$0")/env.sh"
bash "$D/pcbuild.sh"
mkdir -p /tmp/hz-test
HZ_DEATH=1 HZ_MOB_PLAY=1 HZ_SEED=42 timeout 900 $PC $RES ~/hz-deco/worldgen ~/hzr.pack ~/hzr.atlas /tmp/hz-test 2>&1 | grep -a "death\|rror\|panic" | head -30
O=$HOME/hz-shots
for f in hardcore-hud death death-hardcore death-confirm spectator; do cp /tmp/hz-test/$f.png $O/ 2>/dev/null; done
