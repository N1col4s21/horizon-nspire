#!/bin/bash
source "$(dirname "$0")/env.sh"
OUTF="$H/tools/nether_named_tags.txt"
cd ~/horizon-upstream/crates
grep -rhoE "\"#?minecraft:[a-z0-9_/.-]+\"" --include=*.rs horizon-world/src horizon-client-render/src/assets.rs | tr -d "\"#" | sort -u > "$OUTF"
wc -l "$OUTF"; grep -c uncarvable "$OUTF"
