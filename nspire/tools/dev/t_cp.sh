#!/bin/bash
source "$(dirname "$0")/env.sh"
for f in nspire-mobs nspire-entity-textures nspire-mobloot nspire-blockloot; do cp ~/hzr-mobs/$f.pack "$RES/$f.pack"; done
