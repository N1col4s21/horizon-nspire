#!/bin/bash
# Assembles the calculator's data folder (/documents/hzr) from Horizon's
# prepared 26.3 resources: what the calculator reads itself, plus the pack
# Horizon's own loaders build on the PC. Every file gets ".tns" (the OS only
# takes .tns over USB; the runtime finds "x.json" as "x.json.tns").
#   make-calc-data.sh [OUT]   (default ~/hzr-calc)
set -e
export PATH="$HOME/.cargo/bin:$PATH"
H="$(cd "$(dirname "$0")" && pwd)"
RES=~/horizon-upstream/.local/horizon-client/26.3
OUT="${1:-$HOME/hzr-calc}"
cd ~/horizon-upstream
cargo +nightly build --release -p nspire-renderprobe 2>&1 | grep -E "^error" || true
NSPIRE_PACK=$HOME/hzr.pack ./target/release/nspire-renderprobe "$RES" | grep -E "pack:|FINGERPRINT"
# Horizon's sprite layers as a 16px atlas for the rasterizer (needs the full load)
NSPIRE_FULL=1 NSPIRE_ATLAS=$HOME/hzr.atlas NSPIRE_ANIM=$HOME/hzr.anim ./target/release/nspire-renderprobe "$RES" | grep -E "atlas:|animations:|FINGERPRINT"
# the terrain-only worldgen bundle (worldprobe --pack)
[ -d ~/hz-pack/worldgen ] || { echo "run worldprobe-pc --pack first"; exit 1; }
rm -rf "$OUT"; mkdir -p "$OUT"
put() { mkdir -p "$(dirname "$OUT/$2")"; cp "$1" "$OUT/$2.tns"; }
for f in horizon-resources.json facts.json block-tags.json; do put "$RES/$f" "$f"; done
# the player's motion tables (horizon-motion-core: MotionResources, collisions,
# health); the collision cache and movement properties decoded into a pack, as
# their NBT files don't parse in the calculator's memory
(cd "$H/hzport" && CARGO_TARGET_DIR=$HOME/hn-target-pc cargo +nightly build --release --bin hzport-pc 2>&1 | grep -E "^error" || true)
~/hn-target-pc/release/hzport-pc --motion-pack "$RES" ~/hzr-motion.pack
put ~/hzr-motion.pack nspire-motion.pack
# breaking and placing: Horizon's mesher over each block state alone
# and the light tables with what a face's corner light reads, for relighting edits
~/hn-target-pc/release/hzport-pc --blocks-pack "$RES" ~/hzr.pack ~/hzr-blocks.pack ~/hzr-light.pack
put ~/hzr-blocks.pack nspire-blocks.pack
put ~/hzr-light.pack nspire-light.pack
# blocks' ambient effects (torch flames, smoke, drips): Horizon's animate tables
~/hn-target-pc/release/hzport-pc --animate-pack "$RES" ~/hzr-animate.pack
put ~/hzr-animate.pack nspire-animate.pack
# Horizon's biome table (spawns, temperatures), written beside the animate pack
put ~/nspire-biomes.pack nspire-biomes.pack
# what a fishing rod catches: Horizon's loot data cut to the fishing tables
~/hn-target-pc/release/hzport-pc --fishing-loot "$RES" ~/hzr-fishing.json
put ~/hzr-fishing.json nspire-fishing.json
for f in attributes.json landing-definitions.json player-float-ids.json damage-catalog.json damage-tags.json; do
  put "$RES/$f" "$f"
done
# Horizon's GUI: the HUD atlas's sprites at GUI size (nspire-hudprobe), the
# title panorama, the bitmap fonts and the splashes. The default font leaves
# out unifont (its glyph table alone would fill the calculator's memory).
cargo +nightly build --release -p nspire-hudprobe 2>&1 | grep -E "^error" || true
./target/release/nspire-hudprobe "$RES" ~/hzr-gui.pack
put ~/hzr-gui.pack nspire-gui.pack
# items, recipes, drops, tools, creative tabs (Horizon's loaders, nspire-hudprobe --items)
./target/release/nspire-hudprobe --items "$RES" ~/hzr-items.pack
put ~/hzr-items.pack nspire-items.pack
# the first-person hand: the player model's arm and every item held in the
# right hand (nspire-hudprobe --hand); each item zlib'd inside, read by position
./target/release/nspire-hudprobe --hand "$RES" ~/hzr-hand.pack
put ~/hzr-hand.pack nspire-hand.pack
~/hn-target-pc/release/hzport-pc --panorama "$RES" ~/hzr-panorama.bin
put ~/hzr-panorama.bin nspire-panorama.bin
F=assets/minecraft/font
mkdir -p "$OUT/$F/include"
python3 - "$RES/$F/default.json" "$OUT/$F/default.json.tns" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
d["providers"] = [p for p in d["providers"] if "unifont" not in p.get("id", "")]
json.dump(d, open(sys.argv[2], "w"), indent=1)
PY
put "$RES/$F/include/space.json" "$F/include/space.json"
# only the ASCII sheet: the accented and non-Latin ones are 0.8 MB of glyph pixels
python3 - "$RES/$F/include/default.json" "$OUT/$F/include/default.json.tns" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
d["providers"] = [p for p in d["providers"] if p.get("file", "").endswith("font/ascii.png")]
json.dump(d, open(sys.argv[2], "w"), indent=1)
PY
put "$RES/assets/minecraft/textures/font/ascii.png" "assets/minecraft/textures/font/ascii.png"
# the enchanting table's words: the Standard Galactic font (minecraft:alt)
put "$RES/$F/alt.json" "$F/alt.json"
put "$RES/assets/minecraft/textures/font/ascii_sga.png" "assets/minecraft/textures/font/ascii_sga.png"
# the enchantment glint over enchanted items (gui.rs glint_rect)
put "$RES/assets/minecraft/textures/misc/enchanted_glint_item.png" "assets/minecraft/textures/misc/enchanted_glint_item.png"
# enchanting and the anvil (enchanting.rs): their data, and the tooltips' names
~/hn-target-pc/release/hzport-pc --enchant-data "$RES" ~
put ~/nspire-enchant.json nspire-enchant.json
put ~/nspire-enchant-names.json nspire-enchant-names.json
put "$RES/assets/minecraft/texts/splashes.txt" assets/minecraft/texts/splashes.txt
# the GUI sprites' nine-slice borders (ui::load_metadata reads their .png.mcmeta)
(cd "$RES" && find assets/minecraft/textures/gui/sprites -name '*.png.mcmeta') | while read -r f; do put "$RES/$f" "$f"; done
# the English the menus and HUD use (Horizon's lang::Language reads it)
mkdir -p "$OUT/assets/minecraft/lang"
python3 - "$RES/assets/minecraft/lang/en_us.json" "$OUT/assets/minecraft/lang/en_us.json.tns" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
keep = ("menu.", "selectWorld.", "createWorld.", "options.", "gui.", "generator.", "gameMode.",
        "connect.", "multiplayer.downloadingTerrain", "deathScreen.", "container.", "block.minecraft.",
        "item.minecraft.", "key.", "controls.", "title.", "editGamerule.", "difficulty.", "recover_world.",
        "death.", "entity.", "commands.", "argument.", "arguments.", "command.", "parsing.",
        "clear.", "permissions.", "effect.minecraft.", "chat.")
out = {k: v for k, v in d.items() if k.startswith(keep)}
json.dump(out, open(sys.argv[2], "w"), separators=(",", ":"))
print("lang:", len(out), "of", len(d), "keys")
PY
put ~/hzr.pack nspire.pack
put ~/hzr.atlas nspire.atlas
for f in "$RES"/data/minecraft/worldgen/biome/*.json; do put "$f" "data/minecraft/worldgen/biome/$(basename "$f")"; done
for f in "$RES"/assets/minecraft/textures/colormap/*.png; do put "$f" "assets/minecraft/textures/colormap/$(basename "$f")"; done
# the particle types' sprite lists (horizon-render-core's ParticleEngine reads particles/*.json)
for f in "$RES"/assets/minecraft/particles/*.json; do put "$f" "assets/minecraft/particles/$(basename "$f")"; done
for f in ~/hz-pack/worldgen/*.json; do put "$f" "worldgen/$(basename "$f")"; done
# the Nether's terrain bundle (nether.rs): the worldgen cut to the Nether
rm -rf ~/hz-nether-calc; python3 "$(dirname "$0")/tools/nether_trim.py" ~/hz-pack/worldgen ~/hz-nether-calc > /dev/null
for f in ~/hz-nether-calc/*.json; do put "$f" "worldgen-nether/$(basename "$f")"; done
# decoration (trees, flowers, ores): Horizon's feature bundles and the block
# behaviour placement asks, its NBT tables decoded here (the calculator can't parse them)
for f in features placed_features feature_tags state_providers; do put "$RES/worldgen/$f.json" "worldgen/$f.json"; done
for f in survival-rules survival-extra-definitions placement-definitions; do put "$RES/worldgen/blocks/$f.json" "worldgen/blocks/$f.json"; done
~/hn-target-pc/release/hzport-pc --behaviour-pack "$RES" "$RES/worldgen" ~/hzr-behaviour.pack
put ~/hzr-behaviour.pack worldgen/blocks/nspire-behaviour.pack
# Horizon's block simulation (placing, using, neighbour updates, survival):
# its resolved tables, Horizon's own snapshot encoding (hzport-pc --level-pack)
~/hn-target-pc/release/hzport-pc --level-pack "$RES" ~/hzr-level.pack
put ~/hzr-level.pack nspire-level.pack
# dropped items (Horizon's ItemEntity): the block facts their tick reads
~/hn-target-pc/release/hzport-pc --item-facts "$RES" ~/hzr-itemfacts.pack
put ~/hzr-itemfacts.pack nspire-itemfacts.pack
# the mobs: each type's record and the mob data, the entity textures (both
# read at random places: kept as they are), the mob loot tables
mkdir -p ~/hzr-mobs
~/hn-target-pc/release/hzport-pc --mobs-pack "$RES" ~/hzr-mobs
put ~/hzr-mobs/nspire-mobs.pack nspire-mobs.pack
put ~/hzr-mobs/nspire-entity-textures.pack nspire-entity-textures.pack
put ~/hzr-mobs/nspire-mobloot.pack nspire-mobloot.pack
put ~/hzr-mobs/nspire-blockloot.pack nspire-blockloot.pack
# the animated textures' frames (fire, water, lava...): read a frame at a time
put ~/hzr.anim nspire.anim
# the axe's, hoe's and shovel's block transformers (read at their first use)
for t in axe hoe shovel; do put "$RES/data/minecraft/block_transformer/$t.json" "data/minecraft/block_transformer/$t.json"; done
# Store the files read front to back zlib-compressed as "name.z" (horizon_core::nspire_fs
# inflates them while reading: same memory, ~6x less flash). The GUI and blocks packs
# are read at random places and stay as they are.
python3 - "$OUT" <<'PY'
import os, sys, zlib
out = sys.argv[1]
names = ["facts.json", "nspire.pack", "nspire-light.pack", "nspire-animate.pack", "nspire-fishing.json", "nspire-level.pack", "nspire-itemfacts.pack", "nspire-biomes.pack", "data/minecraft/block_transformer/axe.json", "data/minecraft/block_transformer/hoe.json", "data/minecraft/block_transformer/shovel.json", "nspire.atlas", "nspire-motion.pack",
         "nspire-items.pack", "nspire-panorama.bin", "assets/minecraft/lang/en_us.json",
         "worldgen/blocks/nspire-behaviour.pack"]
names += ["worldgen/" + f[:-4] for f in os.listdir(os.path.join(out, "worldgen")) if f.endswith(".json.tns")]
names += ["worldgen/blocks/" + f[:-4] for f in os.listdir(os.path.join(out, "worldgen/blocks")) if f.endswith(".json.tns")]
before = after = 0
for n in names:
    src = os.path.join(out, n + ".tns")
    data = open(src, "rb").read()
    z = zlib.compress(data, 9)
    open(os.path.join(out, n + ".z.tns"), "wb").write(z)
    os.remove(src)
    before += len(data); after += len(z)
print(f"compressed {len(names)} files: {before/1e6:.1f} MB -> {after/1e6:.1f} MB")
PY
du -sh "$OUT"; find "$OUT" -type f | wc -l
