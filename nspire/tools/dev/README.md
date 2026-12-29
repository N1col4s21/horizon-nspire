# Dev scripts (run in WSL: `bash tools/dev/NAME.sh`)

- `pcbuild.sh` — builds `hzport-pc` into `~/hn-target-pc` (errors only).
- `calcbuild.sh` — builds the calculator program into `out/hzport.tns`.
- `data.sh` — regenerates the mob/loot packs, the enchanting data, the Nether
  bundle etc. into `~/hzr-calc` and bundles `out/hzport_data.tns`.
- `out2.sh` — `out2/`: the same program with the 8x8 block atlas.
- `emu.sh SECONDS FLOW.fbs` — installs `out/` into the Firebird harness and runs
  a flow from `tools/fbharness/` (`PRE=file.fbs` puts files first, `EXTRA=s`).
- `creative.sh` — the creative-inventory regression in the emulator.
- `nether.sh` — the Nether save played in the emulator.
- `pctest.sh MODE [ticks]` — a PC test mode (`HZ_...`) on the mob-play world.
