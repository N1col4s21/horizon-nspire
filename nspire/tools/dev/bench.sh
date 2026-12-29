#!/bin/bash
# the steady frame rate and game tick of the Mobs save standing still (bench flow)
source "$(dirname "$0")/env.sh"
[ -d ~/hz-prof/mobsave ] || { mkdir -p ~/hz-prof; HZ_MOB_SAVE=1 HZ_MOB_PLAY=1 HZ_SEED=42 timeout 900 $PC $RES ~/hz-deco/worldgen ~/hzr.pack ~/hzr.atlas ~/hz-prof > /dev/null 2>&1; }
P=~/hz-prof/mobpre.fbs
{ echo "mkdir /Horizon/hzr"; echo "mkdir /Horizon/hzr/saves"; echo "mkdir /Horizon/hzr/saves/Mobs"
  for f in ~/hz-prof/mobsave/*; do echo "put $f /Horizon/hzr/saves/Mobs/$(basename "$f")"; done
  echo "wait 1500"; echo "key esc"; } > $P
PRE=$P EXTRA=300 TAIL=200 bash "$D/emu.sh" 40 hzport-bench.fbs | grep -a 'ready\|playing' | cut -c1-170 | tail -4
T=$(tr -cd '\11\12\15\40-\176' < ~/fb-kit/run/log.txt | grep -aoE '^\[serial +[0-9.]+s\] ready' | grep -oE '[0-9.]+' | head -1)
bash "$D/fps2.sh" $(echo "$T + 60" | bc) $(echo "$T + 110" | bc)
