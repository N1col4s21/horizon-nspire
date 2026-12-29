#!/usr/bin/env python3
"""The structures' data (structures.rs): structures_data.py WORLDGEN OUT [tns]

WORLDGEN is Horizon's prepared worldgen folder (its bundles, blocks/ and
structure/ templates). Into OUT/structures: the structure, structure set,
template pool, processor list, biome tag and block tag bundles, the state
transforms (structure-blocks.json) and the templates under templates/.
With `tns` every file gets the calculator's .tns ending.
"""
import os, shutil, sys

wg, out = sys.argv[1], os.path.join(sys.argv[2], "structures")
tns = ".tns" if len(sys.argv) > 3 and sys.argv[3] == "tns" else ""
shutil.rmtree(out, ignore_errors=True)
os.makedirs(out)
size = 0
import json, re
# the bundles minified (their values are pretty-printed JSON text)
bundles = {}
for name in ("structures", "structure_sets", "template_pools", "processor_lists", "biome_tags", "block_tags"):
    raw = json.load(open(os.path.join(wg, name + ".json")))
    bundles[name] = {k: json.dumps(json.loads(v), separators=(",", ":")) for k, v in raw.items()}
# the pools of structures the endless Overworld can't have go (their biomes
# aren't made there): the Nether's, the deep dark's, other biomes' variants
gone = re.compile(r"bastion|ancient_city|savanna|bamboo_jungle|cherry_grove|dappled|flower_forest|meadow|old_growth|pale_garden|snowy_taiga|sparse_jungle|swamp|windswept|wooded_badlands")
bundles["template_pools"] = {k: v for k, v in bundles["template_pools"].items() if not gone.search(k)}
# the block tags something names (processors' rules, pools), with those they include
text = bundles["processor_lists"].values().__iter__()
named = " ".join(list(bundles["processor_lists"].values()) + list(bundles["template_pools"].values()) + list(bundles["structures"].values()))
keep, todo = set(), [t for t in bundles["block_tags"] if t in named]
while todo:
    t = todo.pop()
    if t in keep or t not in bundles["block_tags"]:
        continue
    keep.add(t)
    for v in json.loads(bundles["block_tags"][t]).get("values", []):
        v = v["id"] if isinstance(v, dict) else v
        if v.startswith("#"):
            todo.append(v[1:])
bundles["block_tags"] = {k: v for k, v in bundles["block_tags"].items() if k in keep}
for name, b in bundles.items():
    path = os.path.join(out, name + ".json" + tns)
    open(path, "w").write(json.dumps(b, separators=(",", ":")))
    size += os.path.getsize(path)
print(f"structures: {len(bundles['template_pools'])} pools, {len(keep)} block tags")
shutil.copy(os.path.join(wg, "blocks/structure-blocks.json"), os.path.join(out, "structure-blocks.json"))
count = 0
src = os.path.join(wg, "structure")
for dp, _, fs in os.walk(src):
    for f in fs:
        if not f.endswith(".nbt"):
            continue
        rel = os.path.relpath(os.path.join(dp, f), src)
        dst = os.path.join(out, "templates", rel + tns)
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        shutil.copy(os.path.join(dp, f), dst)
        size += os.path.getsize(dst)
        count += 1
print(f"structures: {count} templates, {size / 1e6:.1f} MB")
