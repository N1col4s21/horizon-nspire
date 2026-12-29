#!/bin/bash
# a PC test mode on the mob-play world: pctest.sh HZ_MODE[=value] [grep pattern]
source "$(dirname "$0")/env.sh"
bash "$D/pcbuild.sh"
mkdir -p /tmp/hz-test
env "$1" HZ_MOB_PLAY=1 HZ_SEED=42 timeout 900 $PC $RES ~/hz-deco/worldgen ~/hzr.pack ~/hzr.atlas /tmp/hz-test 2>&1 | grep -aE "${2:-.}" | head -${3:-60}
