#!/bin/bash
# a Java world as a calculator save: import.sh "JAVA WORLD FOLDER" OUT_SAVE [max area]
source "$(dirname "$0")/env.sh"
bash "$D/pcbuild.sh"
$PC --import-java "$1" "$2" "$RES" ~/hz-deco/worldgen ~/hzr.pack ~/hzr.atlas ${3:-48} 2>&1 | grep -a "import:\|panic\|rror"
ls -la "$2"
