#!/bin/bash
# the three recordings side by side, labelled, into out/videos/horizon-framegen-compare.mp4
source "$(dirname "$0")/env.sh"
V="$H/out/videos"
F=/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf
lab() { echo "scale=480:360:flags=neighbor,drawtext=fontfile=$F:text='$1':x=10:y=330:fontsize=22:fontcolor=white:box=1:boxcolor=black@0.6:boxborderw=6"; }
ffmpeg -loglevel error -y -i "$V/horizon-framegen-off.mp4" -i "$V/horizon-framegen-normal.mp4" -i "$V/horizon-framegen-max.mp4" \
  -filter_complex "[0:v]$(lab 'Frame Generation OFF')[a];[1:v]$(lab 'Frame Generation NORMAL')[b];[2:v]$(lab 'Frame Generation MAX')[c];[a][b][c]hstack=inputs=3[v]" \
  -map "[v]" -c:v libx264 -preset veryfast -crf 18 -pix_fmt yuv420p -shortest "$V/horizon-framegen-compare.mp4"
ls -la "$V"
