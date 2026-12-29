#!/bin/bash
source "$(dirname "$0")/env.sh"
ls $RES/assets/minecraft/textures/entity/ | grep -i "end\|portal" ; ls $RES/assets/minecraft/textures/entity/end_portal 2>/dev/null | head
