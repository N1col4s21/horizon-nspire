#!/bin/bash
source "$(dirname "$0")/env.sh"
(cd "$H/hzport" && CARGO_TARGET_DIR=$HOME/hn-target-pc cargo +nightly build --release --bin hzport-pc 2>&1 | grep -E "^error" -A12 | head -80)
