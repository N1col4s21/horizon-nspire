#!/bin/bash
source "$(dirname "$0")/env.sh"
O=$HOME/hz-shots/struct
mkdir -p $O
HZ_WANT=${WANT:-village} timeout 1200 $PC --structures "$RES" ~/hzr.pack ~/hzr.atlas ${SEED:-42} ${R:-8} $O > ~/hz-struct.log 2>&1
grep -a "panic\|rror" ~/hz-struct.log | head -5
grep -a "^structures: [0-9a-z]" ~/hz-struct.log | head -20
