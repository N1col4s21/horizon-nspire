#!/bin/bash
source "$(dirname "$0")/env.sh"
mkdir -p ~/hzr-mobs
$PC --mobs-pack "$RES" ~/hzr-mobs 2>&1 | tail -3
bash "$D/t_cp.sh"
