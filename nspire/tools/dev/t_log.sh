#!/bin/bash
tr -cd "	
 -~" < ~/fb-kit/run/log.txt | grep -a serial | grep -av "frame\|Module" | sed -n 1,60p | cut -c1-160
