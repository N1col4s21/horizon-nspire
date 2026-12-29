#!/bin/bash
# The CPU profile of the "Mobs" save (12 mobs in front of the player) on the
# emulated calculator: prof.sh [top N]
source "$(dirname "$0")/env.sh"
export PATH="$HOME/Ndless/ndless-sdk/toolchain/install/bin:$PATH"
rm -rf ~/hz-prof; mkdir -p ~/hz-prof
HZ_MOB_SAVE=1 HZ_MOB_PLAY=1 HZ_SEED=42 timeout 900 $PC $RES ~/hz-deco/worldgen ~/hzr.pack ~/hzr.atlas ~/hz-prof > /dev/null 2>&1
P=~/hz-prof/mobpre.fbs
{ echo "mkdir /Horizon/hzr"; echo "mkdir /Horizon/hzr/saves"; echo "mkdir /Horizon/hzr/saves/Mobs"
  for f in ~/hz-prof/mobsave/*; do echo "put $f /Horizon/hzr/saves/Mobs/$(basename "$f")"; done
  echo "wait 1500"; echo "key esc"; } > $P
PRE=$P EXTRA=300 TAIL=200 bash "$D/emu.sh" 40 hzport-mobview.fbs > ~/hz-prof/emu.txt
grep -a 'ready\|playing' ~/hz-prof/emu.txt | cut -c1-200 | tail -4
python3 "$D/profmap.py" ~/fb-kit/run/prof.txt ~/hn-obj/hzport.elf ~/fb-kit/run/log.txt ${1:-45}
