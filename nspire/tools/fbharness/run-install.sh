#!/bin/bash
# Installs a program the way a user would (program + data bundle copied into
# one folder of My Documents) and runs it from the "Document Received" dialog.
#   run-install.sh PROGRAM.tns DATA.tns|- SECONDS [after.fbs]
# DATA "-" sends no data (to see the missing-data dialog).
set -e
K=~/fb-kit
OUT=$K/run
PROG="$1"; DATA="$2"; SECS="$3"; AFTER="$4"
rm -rf "$OUT"; mkdir -p "$OUT"
# the harness splits commands on spaces: send copies from a space-free path
cp "$PROG" "$OUT/hzport.tns"; PROG="$OUT/hzport.tns"
if [ "$DATA" != "-" ]; then cp "$DATA" "$OUT/hzport_data.tns"; DATA="$OUT/hzport_data.tns"; fi
S="$OUT/run.fbs"
{
  echo "connect"
  echo "mkdir /Horizon"
  if [ "$DATA" != "-" ]; then
    echo "put $DATA /Horizon/hzport_data.tns"
    echo "wait 1500"
    echo "key esc"
  fi
  # PRE: more commands before the program starts (files to put)
  if [ -n "$PRE" ] && [ -f "$PRE" ]; then cat "$PRE"; fi
  echo "put $PROG /Horizon/hzport.tns"
  echo "wait 1500"
  echo "key enter"
  for i in $(seq 1 "$SECS"); do
    echo "wait 1000"
    if [ $((i % 15)) -eq 0 ] || [ "$i" -eq "$SECS" ]; then echo "shot $OUT/t$(printf %04d $i).png"; fi
  done
  if [ -n "$AFTER" ] && [ -f "$AFTER" ]; then cat "$AFTER"; fi
  echo "get /Horizon/hzport_log.tns $OUT/hzport_log.tns"
} > "$S"
${HARNESS:-~/fb-hn/headless/fbharness} --snapshot $K/setup3.snap --script "$S" --max-seconds $((SECS + ${EXTRA:-900})) > "$OUT/log.txt" 2>&1 || true
tr -cd '\11\12\15\40-\176' < "$OUT/log.txt" | grep -aE 'serial|harness\] (usb op|[0-9.]+ s emulated)|Warning' | grep -vE 'frame [0-9]+:' | tail -30
echo "=== hzport_log.tns"; cat "$OUT/hzport_log.tns" 2>/dev/null || echo "(not fetched)"
