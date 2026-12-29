#!/bin/bash
bash "$(dirname "$0")/import.sh" "/mnt/c/Users/YOU/AppData/Roaming/.minecraft/saves/New World" $HOME/hz-import/NewWorld 16 | grep -v java-upgraded
