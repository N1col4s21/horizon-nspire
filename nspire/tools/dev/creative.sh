#!/bin/bash
# the creative inventory in the emulator (the creative "Nether" save): pictures + heap
source "$(dirname "$0")/env.sh"
rm -rf ~/fb-kit/nethersave; $PC --nether-save ~/fb-kit/nethersave > /dev/null
PRE="$D/netherpre.fbs" EXTRA=600 TAIL=30 bash "$D/emu.sh" 40 hzport-creative.fbs | grep -aiE 'ready|inventory|playing|fail|panic|back to|error|ram boost|heap'
