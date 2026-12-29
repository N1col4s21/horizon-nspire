#!/bin/bash
source "$(dirname "$0")/env.sh"
rm -rf ~/fb-kit/nethersave; $PC --nether-save ~/fb-kit/nethersave > /dev/null
PRE="$D/netherpre.fbs" EXTRA=300 TAIL=40 bash "$D/emu.sh" 40 hzport-chat.fbs | grep -aiE "ready|chat|game mode|playing|fail|panic|back to|error|ram boost|died"
