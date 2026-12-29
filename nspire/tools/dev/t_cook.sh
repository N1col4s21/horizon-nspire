#!/bin/bash
source "$(dirname "$0")/env.sh"
python3 "$H/tools/cooking_data.py" "$RES" "$RES/nspire-cooking.json"
