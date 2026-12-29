#!/bin/bash
source "$(dirname "$0")/env.sh"
bash "$D/pcbuild.sh"
mkdir -p /tmp/hz-test
HZ_CHATKEYS=1 HZ_MOB_PLAY=1 HZ_SEED=42 timeout 900 $PC $RES ~/hz-deco/worldgen ~/hzr.pack ~/hzr.atlas /tmp/hz-test 2>&1 | grep -a "keys:\|rror\|panic" | head -80

cp /tmp/hz-test/chat-suggest.png $HOME/hz-shots/ 2>/dev/null
