# Building horizon-nspire

This is a developer pipeline, written while the port was made. It works, but it is not a polished one-click tool.
Everything runs in **Ubuntu or WSL**. The scripts expect this repository checked out at `~/horizon-upstream`
(that is what the port's scripts call the Horizon checkout):

```bash
git clone -b nspire https://github.com/N1col4s21/horizon-nspire ~/horizon-upstream
cd ~/horizon-upstream/nspire
```

## What you need

- Rust **nightly** (`rustup toolchain install nightly --component rust-src`) and stable (for `horizon-prepare`).
- The [Ndless SDK](https://github.com/ndless-nspire/Ndless) built in `~/Ndless/ndless-sdk` (`nspire-gcc`, `genzehn`).
- Python 3 with Pillow, `ffmpeg` only for the test videos.
- For the data: **your own Minecraft Java Edition 26.3** (the launcher's `.minecraft` folder), its server jar
  (from the download link in `26.3.json`) and Java 25.

## 1. The toolchain

```bash
./setup-toolchain.sh
```

Makes the `hn` rustup toolchain: a hard-linked copy of nightly whose std builds against `vendor/libc` (Ndless'
newlib has different type sizes than the 3DS libc std normally uses). The target is `targets/armv5te-ndless.json`
(ARM926EJ-S, soft float, std's newlib platform layer, panic = abort).

## 2. The program

```bash
./build-rust.sh hzport
./link.sh hzport out hzport        # -> out/hzport.tns
```

`build-rust.sh` builds the staticlib with `-Zbuild-std` and size options (location details and the panic machinery
left out: every byte of program comes out of the calculator's heap). `link.sh` compiles the C runtime in `rt/`
(LCD, keys, touchpad, timer clock, pthreads shim, `.tns` file name wrapper, RAM Boost), links with libgcc's ARM
soft-float, and runs `genzehn` with the new LCD API flags.

## 3. The data (`hzport_data.tns`)

The data is Minecraft's own files, converted on the PC into compact binary packs the calculator can load without
parsing JSON or NBT. Nothing here downloads Minecraft for you: it reads the copy you own.

```bash
# Horizon's prepared resources from your Minecraft 26.3 (edit the paths at the top first)
python3 tools/fetch_linux_natives.py         # the Linux native libraries the Windows launcher lacks
./prepare-data.sh                            # -> ~/horizon-upstream/.local/horizon-client/26.3

# the terrain bundle, the render pack, the atlas and the calculator's data folder
(cd worldprobe && cargo +nightly run --release --bin worldprobe-pc -- --pack \
    ~/horizon-upstream/.local/horizon-client/26.3/worldgen ~/hz-pack)
./make-calc-data.sh                          # -> ~/hzr-calc

# the later packs (mobs, structures, trades, advancements, the End...) and the bundle
bash tools/dev/data.sh                       # -> out/hzport_data.tns
```

`hzport-pc` (built by these scripts with `cargo +nightly build --release --bin hzport-pc` in `hzport/`) is the PC
side of the port: it writes the packs (`--mobs-pack`, `--structures-pack`, `--blocks-pack`, `--level-pack`, …),
bundles the data (`--bundle`) and renders test pictures.

**Always copy a program and a data file built together.** The packs change with the program.

## Testing without a calculator

- `hzport-pc` has test modes driven by environment variables (`HZ_VISIT`, `HZ_DRAGON`, `HZ_WARP`, `HZ_TRADE`, …);
  the scripts in `tools/dev/t_*.sh` show how each is called.
- `tools/fbharness/` holds scripted runs for a headless [Firebird](https://github.com/nspire-emus/firebird) harness
  (install, open a world, walk, take screenshots, record video). The harness itself is a small patch of Firebird's
  headless build and is not part of this repository.
- In Firebird the game's clock is calibrated against the PC's clock and runs too slowly; put a file
  `hzport_clock.tns` containing `32768` next to the program to fix the timer rate for tests. Not needed on a real
  calculator.

## Layout

| Path | What |
|---|---|
| `crates/` | Horizon's crates with the `nspire` changes (packed data, row tables, streaming loaders) |
| `crates/horizon-render-core`, `crates/horizon-motion-core` | the GPU-free render and the game logic halves of Horizon's client, compiled from its sources in place |
| `crates/nspire-renderprobe`, `crates/nspire-hudprobe` | PC tools that build the render, GUI, item and hand packs |
| `nspire/hzport/` | the port: renderer, game loop, menus, world streaming, everything calculator-side |
| `nspire/rt/` | the C runtime and the `ndless-rt` Rust crate |
| `nspire/tools/` | data scripts (Python) and test scripts |
| `nspire/worldprobe`, `nspire/rendercalc`, `nspire/hzgame`, `nspire/rusthello` | early probes from the start of the port |
