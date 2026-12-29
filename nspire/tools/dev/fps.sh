#!/bin/bash
# the whole play's frames a second (frames / (ticks / 20)) of the last emulator run
tr -cd '\11\12\15\40-\176' < ~/fb-kit/run/log.txt | grep -aoE 'after [0-9]+ frames, [0-9]+ ticks' | tail -1 | awk '{printf "%s frames in %.0f s of play: %.1f fps\n", $2, $4/20, $2/($4/20)}'
