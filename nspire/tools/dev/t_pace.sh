#!/bin/bash
# distinct pictures a second in the recordings, over START DUR seconds (the walking and turning)
cd ~/hz-rec
for n in horizon-framegen-off horizon-framegen-normal horizon-framegen-max; do
  python3 ~/fb-rec/pace.py v/$n/v.mp4,${1:-1.5},${2:-9.5}
done
# frames while turning (for a look at the warp's edges)
O=$HOME/hz-shots/turn
mkdir -p $O
for n in horizon-framegen-off horizon-framegen-max; do
  for t in 2.0 2.3 6.0 6.3; do
    ffmpeg -loglevel error -y -ss $t -i v/$n/v.mp4 -frames:v 1 -vf scale=480:360 $O/$n-$t.png
  done
done
