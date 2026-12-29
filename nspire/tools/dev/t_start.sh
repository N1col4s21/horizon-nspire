#!/bin/bash
source "$(dirname "$0")/env.sh"
TAIL=200 bash "$D/emu.sh" 30 hzport-start.fbs | grep -a "heap 0x\|RAM Boost" | cut -c1-400
