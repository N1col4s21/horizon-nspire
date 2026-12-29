#!/bin/bash
# rec.sh FG NAME: a video of the "Mobs" save with Frame Generation FG (0 Off,
# 1 Normal, 2 Max) and the FPS counter on: walking and turning, recorded in
# emulated time at 50 pictures a second into out/videos/NAME.mp4
source "$(dirname "$0")/env.sh"
FG=${1:-0}; NAME=${2:-fg$FG}
[ -d ~/hz-prof/mobsave ] || { mkdir -p ~/hz-prof; HZ_MOB_SAVE=1 HZ_MOB_PLAY=1 HZ_SEED=42 timeout 900 $PC $RES ~/hz-deco/worldgen ~/hzr.pack ~/hzr.atlas ~/hz-prof > /dev/null 2>&1; }
R=~/hz-rec; mkdir -p $R
printf 'showFps:true\nframeGeneration:%s\n' "$FG" > $R/options.txt
# the timer's real rate (32768 Hz): game time follows emulated time
echo 32768 > $R/clock.txt
P=$R/pre.fbs
{ echo "mkdir /Horizon/hzr"; echo "mkdir /Horizon/hzr/saves"; echo "mkdir /Horizon/hzr/saves/Mobs"
  for f in ~/hz-prof/mobsave/*; do echo "put $f /Horizon/hzr/saves/Mobs/$(basename "$f")"; done
  echo "put $R/options.txt /Horizon/hzport_options.tns"
  echo "put $R/clock.txt /Horizon/hzport_clock.tns"
  echo "wait 1500"; echo "key esc"; } > $P
F=$R/flow.fbs
{ echo "key enter 200"; echo "wait 3000"; echo "key enter 200"; echo "wait 70000"; echo "shot $R/$NAME-start.png"
  echo "record $R/$NAME.mp4 20"
  echo "wait 1500"
  echo "key 4 1500"; echo "wait 500"
  echo "key w 3000"; echo "wait 300"
  echo "key 6 2500"; echo "wait 300"
  echo "key w 2500"; echo "wait 300"
  echo "key 4 1200"; echo "wait 1500"
  echo "record off"; } > $F
PRE=$P EXTRA=400 HARNESS=~/fb-rec/headless/fbrec bash "$H/tools/fbharness/run-install.sh" "$H/out/hzport.tns" "$H/out/hzport_data.tns" 100 "$F" > /dev/null
mkdir -p "$H/out/videos"
cp $R/$NAME.mp4 "$H/out/videos/$NAME.mp4"
tr -cd '\11\12\15\40-\176' < ~/fb-kit/run/log.txt | grep -a 'ready\|record' | cut -c1-120 | head -5
mkdir -p $R/v/$NAME; cp $R/$NAME.mp4 $R/v/$NAME/v.mp4
python3 ~/fb-rec/pace.py $R/v/$NAME/v.mp4,1.5,13
