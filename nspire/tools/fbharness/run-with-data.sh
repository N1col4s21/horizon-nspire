#!/bin/bash
# Like run-tns.sh, but first copies a data folder into /documents/<name> on
# the emulated calculator (files must already end in .tns).
#   run-with-data.sh PROGRAM.tns SECONDS DATA_DIR REMOTE_NAME [file-to-fetch ...]
set -e
K=~/fb-kit
OUT=$K/run
PROG="$1"; SECS="$2"; DATA="$3"; REMOTE="$4"; shift 4
NAME=$(basename "$PROG")
rm -rf "$OUT"; mkdir -p "$OUT"
cp "$PROG" "$OUT/$NAME"
S="$OUT/run.fbs"
{
  echo "connect"
  (cd "$DATA" && find . -type d | sed 's#^\.##' | while read -r d; do echo "mkdir /$REMOTE$d"; done)
  (cd "$DATA" && find . -type f | sed 's#^\./##' | while read -r f; do echo "put $DATA/$f /$REMOTE/$f"; done)
  # dismiss the last "Document Received" dialog
  echo "wait 1500"
  echo "key esc"
  echo "put $OUT/$NAME /$NAME"
  echo "wait 1500"
  echo "key enter"
  for i in $(seq 1 "$SECS"); do
    echo "wait 1000"
    if [ $((i % 30)) -eq 0 ] || [ "$i" -eq "$SECS" ]; then echo "shot $OUT/t$(printf %04d $i).png"; fi
  done
  # optional: more harness commands (key presses, shots) from $AFTER
  if [ -n "$AFTER" ] && [ -f "$AFTER" ]; then cat "$AFTER"; fi
  for f in "$@"; do echo "get /$f $OUT/$f"; done
} > "$S"
~/fb-hn/headless/fbharness --snapshot $K/setup3.snap --script "$S" --max-seconds $((SECS + 900)) > "$OUT/log.txt" 2>&1 || true
tr -cd '\11\12\15\40-\176' < "$OUT/log.txt" | grep -aE 'serial|harness\] (usb|time|script|[0-9.]+ s emulated)|Warning' | grep -v 'usb result 100' | tail -60
for f in "$@"; do
  if [ -f "$OUT/$f" ]; then echo "=== $f"; cat "$OUT/$f"; echo; else echo "=== $f: not fetched"; fi
done
