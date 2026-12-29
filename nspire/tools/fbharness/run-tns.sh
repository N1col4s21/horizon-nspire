#!/bin/bash
# Runs an Ndless program in the emulator and brings back its files.
#   run-tns.sh PROGRAM.tns SECONDS [file-to-fetch ...]
# Starts from the "Ndless installed" snapshot, sends the program over USB,
# opens it from the "Document Received" dialog, lets it run SECONDS emulated
# seconds, screenshots, then downloads each named file from /documents.
# Output lands in ~/fb-kit/run/.
set -e
K=~/fb-kit
OUT=$K/run
PROG="$1"; SECS="$2"; shift 2
NAME=$(basename "$PROG")
rm -rf "$OUT"; mkdir -p "$OUT"
cp "$PROG" "$OUT/$NAME"
S="$OUT/run.fbs"
{
  echo "connect"
  echo "put $OUT/$NAME /$NAME"
  echo "wait 1500"
  echo "key enter"
  for i in $(seq 1 "$SECS"); do
    echo "wait 1000"
    if [ $((i % 5)) -eq 0 ] || [ "$i" -eq "$SECS" ]; then echo "shot $OUT/t$(printf %03d $i).png"; fi
  done
  for f in "$@"; do echo "get /$f $OUT/$f"; done
} > "$S"
~/fb-hn/headless/fbharness --snapshot $K/setup3.snap --script "$S" --max-seconds $((SECS + 120)) > "$OUT/log.txt" 2>&1 || true
tr -cd '\11\12\15\40-\176' < "$OUT/log.txt" | grep -vE 'Module ID lookup|^\s*$|Sending file' | tail -40
for f in "$@"; do
  if [ -f "$OUT/$f" ]; then echo "=== $f"; cat "$OUT/$f"; echo; else echo "=== $f: not fetched"; fi
done
