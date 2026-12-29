#!/bin/bash
# the regenerated parts of the calculator data into ~/hzr-calc, then the bundle
set -e
source "$(dirname "$0")/env.sh"
OUT=~/hzr-calc
$PC --animate-pack "$RES" ~/hzr-animate.pack > /dev/null
mkdir -p ~/hzr-mobs
$PC --mobs-pack "$RES" ~/hzr-mobs | tail -2
for f in nspire-mobs nspire-entity-textures nspire-mobloot nspire-blockloot; do cp ~/hzr-mobs/$f.pack "$OUT/$f.pack.tns"; cp ~/hzr-mobs/$f.pack "$RES/$f.pack"; done
cp ~/hzr.anim "$OUT/nspire.anim.tns"
python3 - "$OUT" "$RES" <<'PY'
import os, sys, zlib
out, res = sys.argv[1], sys.argv[2]
tr = os.path.join(res, "data/minecraft/block_transformer/")
os.makedirs(os.path.join(out, "data/minecraft/block_transformer"), exist_ok=True)
for src, n in [(os.path.expanduser("~/nspire-biomes.pack"), "nspire-biomes.pack"), (os.path.expanduser("~/hzr-animate.pack"), "nspire-animate.pack")] + [(tr + t + ".json", "data/minecraft/block_transformer/" + t + ".json") for t in ("axe", "hoe", "shovel")]:
    data = open(src, "rb").read()
    open(os.path.join(out, n + ".z.tns"), "wb").write(zlib.compress(data, 9))
PY
F=assets/minecraft/font
mkdir -p "$OUT/$F" "$OUT/assets/minecraft/textures/font" "$OUT/assets/minecraft/textures/misc"
cp "$RES/$F/alt.json" "$OUT/$F/alt.json.tns"
cp "$RES/assets/minecraft/textures/font/ascii_sga.png" "$OUT/assets/minecraft/textures/font/ascii_sga.png.tns"
cp "$RES/assets/minecraft/textures/misc/enchanted_glint_item.png" "$OUT/assets/minecraft/textures/misc/enchanted_glint_item.png.tns"
$PC --enchant-data "$RES" ~ > /dev/null
cp ~/nspire-enchant.json "$OUT/nspire-enchant.json.tns"
cp ~/nspire-enchant-names.json "$OUT/nspire-enchant-names.json.tns"
rm -rf ~/hz-nether-calc "$OUT/worldgen-nether"
python3 "$H/tools/nether_trim.py" ~/hz-pack/worldgen ~/hz-nether-calc > /dev/null
mkdir -p "$OUT/worldgen-nether"
for f in ~/hz-nether-calc/*.json; do cp "$f" "$OUT/worldgen-nether/$(basename "$f").tns"; done
# the End's worldgen bundle (end.rs): the same cut, to the End
rm -rf ~/hz-end-calc "$OUT/worldgen-end" "$RES/worldgen-end"
python3 "$H/tools/dim_trim.py" ~/hz-pack/worldgen ~/hz-end-calc end > /dev/null
mkdir -p "$OUT/worldgen-end" "$RES/worldgen-end"
for f in ~/hz-end-calc/*.json; do cp "$f" "$OUT/worldgen-end/$(basename "$f").tns"; cp "$f" "$RES/worldgen-end/"; done
# the End poem and the credits (credits.rs `WinScreen`)
mkdir -p "$OUT/assets/minecraft/texts"
for t in end.txt credits.json postcredits.txt; do cp "$RES/assets/minecraft/texts/$t" "$OUT/assets/minecraft/texts/$t.tns"; done
# the English the menus, HUD and death screen use (make-calc-data.sh's keys), zlib'd
python3 - "$RES/assets/minecraft/lang/en_us.json" "$OUT/assets/minecraft/lang/en_us.json.z.tns" <<'PY'
import json, sys, zlib
d = json.load(open(sys.argv[1]))
keep = ("menu.", "selectWorld.", "createWorld.", "options.", "gui.", "generator.", "gameMode.",
        "connect.", "multiplayer.downloadingTerrain", "deathScreen.", "container.", "block.minecraft.",
        "item.minecraft.", "key.", "controls.", "title.", "editGamerule.", "difficulty.", "recover_world.",
        "death.", "entity.", "commands.", "argument.", "arguments.", "command.", "parsing.",
        "clear.", "permissions.", "effect.minecraft.", "chat.", "merchant.", "gamerule.", "editGamerule.", "stat.", "stat_type.", "stats.", "advancements.")
out = {k: v for k, v in d.items() if k.startswith(keep)}
open(sys.argv[2], "wb").write(zlib.compress(json.dumps(out, separators=(",", ":")).encode(), 9))
print("lang:", len(out), "keys")
PY
# the paintings' variants (paintings.rs): id, asset, size, `#placeable` in order
python3 - "$RES" "$OUT/nspire-paintings.json.tns" <<'PY'
import json, os, sys
res, out = sys.argv[1], sys.argv[2]
d = os.path.join(res, "data/minecraft/painting_variant")
variants = []
for f in sorted(os.listdir(d)):
    if f.endswith(".json"):
        v = json.load(open(os.path.join(d, f)))
        variants.append({"id": "minecraft:" + f[:-5], "asset": v.get("asset_id", f[:-5]).replace("minecraft:", ""), "width": v.get("width", 1), "height": v.get("height", 1)})
tag = json.load(open(os.path.join(res, "data/minecraft/tags/painting_variant/placeable.json")))
doc = json.dumps({"variants": variants, "placeable": tag["values"]}, separators=(",", ":"))
open(out, "w").write(doc)
open(os.path.join(res, "nspire-paintings.json"), "w").write(doc)
print("paintings:", len(variants), "variants,", len(tag["values"]), "placeable")
PY
# the furnaces' recipes and fuels (storage.rs)
python3 "$H/tools/cooking_data.py" "$RES" "$OUT/nspire-cooking.json.tns"
cp "$OUT/nspire-cooking.json.tns" "$RES/nspire-cooking.json"
# the villagers' trades (trading.rs)
rm -rf "$RES/nspire-trades" "$OUT/nspire-trades"; mkdir -p "$OUT/nspire-trades"
$PC --trade-data "$RES" "$RES/nspire-trades"
for f in "$RES"/nspire-trades/*.json; do cp "$f" "$OUT/nspire-trades/$(basename "$f").tns"; done
# the advancements but the recipe ones (advance.rs): id -> JSON, one file
python3 - "$RES" "$OUT/nspire-advancements.json.tns" <<'PY'
import json, os, sys
res, out = sys.argv[1], sys.argv[2]
base = os.path.join(res, "data/minecraft/advancement")
m = {}
for dp, _, fs in os.walk(base):
    if "recipes" in os.path.relpath(dp, base).split(os.sep):
        continue
    for f in fs:
        if f.endswith(".json"):
            rel = os.path.relpath(os.path.join(dp, f), base)[:-5].replace(os.sep, "/")
            m["minecraft:" + rel] = json.load(open(os.path.join(dp, f)))
# the triggers the port fires (advance.rs); the others' conditions emptied
# (their criteria stay, counted, but never pass: the port has no such event)
fired = {"minecraft:inventory_changed", "minecraft:tick", "minecraft:location", "minecraft:player_killed_entity",
         "minecraft:entity_killed_player", "minecraft:placed_block", "minecraft:consume_item", "minecraft:enchanted_item",
         "minecraft:villager_trade", "minecraft:changed_dimension", "minecraft:impossible"}
for a in m.values():
    for c in a.get("criteria", {}).values():
        if c.get("trigger") not in fired:
            c["conditions"] = {"nspire": "never"}
# the item and block tags the criteria name, resolved
def tags(kind):
    d = os.path.join(res, "data/minecraft/tags", kind)
    def walk(name, seen):
        p = os.path.join(d, name.split(":", 1)[1] + ".json")
        if name in seen or not os.path.exists(p):
            return []
        seen.add(name)
        out = []
        for v in json.load(open(p))["values"]:
            v = v["id"] if isinstance(v, dict) else v
            out += walk(v[1:], seen) if v.startswith("#") else [v]
        return out
    return walk
text = json.dumps(m)
import re
named = set(re.findall(r'"#?(minecraft:[a-z0-9_/]+)"', text))
item_tags, block_tags = {}, {}
for n in named:
    for kind, into in (("item", item_tags), ("block", block_tags)):
        v = tags(kind)(n, set())
        if v:
            into[n] = v
m["__item_tags"] = item_tags
m["__block_tags"] = block_tags
doc = json.dumps(m, separators=(",", ":"))
open(out, "w").write(doc)
open(os.path.join(res, "nspire-advancements.json"), "w").write(doc)
print("advancements:", len(m) - 2, len(doc) // 1024, "KB,", len(item_tags), "item tags,", len(block_tags), "block tags")
PY
# vanilla's structures (structures.rs): bundles, state transforms, templates
WG=~/horizon-upstream/.local/horizon-client/26.3/worldgen
python3 "$H/tools/structures_data.py" "$WG" "$OUT" tns
python3 "$H/tools/structures_data.py" "$WG" "$RES" > /dev/null
# the state transforms packed (the calculator reads no 1.4 MB JSON)
$PC --structures-pack "$RES" "$RES/structures/structure-blocks.json" "$RES/structures/structure-blocks.pack" "$RES/structures/templates" "$OUT/structures/templates"
cp "$RES/structures/structure-blocks.pack" "$OUT/structures/structure-blocks.pack.tns"
rm -f "$OUT/structures/structure-blocks.json"
$PC --bundle "$OUT" "$H/out/hzport_data.tns" | tail -1
