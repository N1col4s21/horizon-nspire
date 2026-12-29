#!/bin/bash
# frames a second between two times of the last emulator run (the serial "frame N" lines): fps2.sh FROM TO
tr -cd '\11\12\15\40-\176' < ~/fb-kit/run/log.txt | grep -aoE '^\[serial +[0-9.]+s\] frame [0-9]+' | sed -E 's/^\[serial +([0-9.]+)s\] frame ([0-9]+)/\1 \2/' | awk -v a=${1:-110} -v b=${2:-180} '$1>=a && $1<=b {if (!t0) {t0=$1; f0=$2} t1=$1; f1=$2} END {printf "%.1f fps from %d to %d s (%d frames)\n", (f1-f0)/(t1-t0), t0, t1, f1-f0}'
