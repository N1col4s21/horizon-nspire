#!/bin/bash
source "$(dirname "$0")/env.sh"
bash "$H/build-rust.sh" "$H/hzport" 2>&1 | grep -E "^error|Finished" -A7 | head -40
bash "$H/link.sh" hzport "$H/out" hzport 2>&1 | grep -E "undefined|error|\.tns" | head
