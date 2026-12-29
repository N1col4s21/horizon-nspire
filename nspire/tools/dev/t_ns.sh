#!/bin/bash
source "$(dirname "$0")/env.sh"
rm -rf /tmp/ns; $PC --nether-save /tmp/ns 2>&1 | tail -5; ls /tmp/ns
