#!/bin/bash
source "$(dirname "$0")/env.sh"
python3 "$H/tools/structures_data.py" ~/horizon-upstream/.local/horizon-client/26.3/worldgen "$RES"
$PC --structures-pack "$RES" "$RES/structures/structure-blocks.json" "$RES/structures/structure-blocks.pack"
mv "$RES/structures/structure-blocks.json" ~/structure-blocks.json
