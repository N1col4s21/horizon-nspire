#!/bin/bash
source "$(dirname "$0")/env.sh"
PRE="$D/importpre.fbs" EXTRA=300 TAIL=40 bash "$D/emu.sh" 40 hzport-import.fbs | grep -aiE "ready|world|playing|fail|panic|back at|error|ram boost|making|stream [0-9-]+ [0-9-]+:" | grep -v "big alloc" | tail -25
O=$HOME/hz-shots; for f in ~/fb-kit/shots/i*.png; do cp "$f" $O/emu_$(basename "$f"); done
