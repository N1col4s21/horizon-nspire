#!/bin/bash
source "$(dirname "$0")/env.sh"
$PC --view-save $HOME/hz-import/NewWorld "$RES" ~/hz-deco/worldgen ~/hzr.pack ~/hzr.atlas $HOME/hz-shots/import-view.png 2>&1 | tail -5
