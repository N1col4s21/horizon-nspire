#!/usr/bin/env python3
"""The furnaces' data for the calculator (cooking.rs): cooking_data.py RES OUT.json

- recipes: smelting, smoking, blasting and campfire cooking from
  data/minecraft/recipe, each ingredient expanded (item tags too):
  [type, [items], result, count, cooking time, experience]
- fuels: each item with `minecraft:cooking_fuel` (items.json), its burn time
  and speed evaluated from data/minecraft/context_*_provider for a normal and
  a fast (smoker, blast furnace) furnace: item -> [burn, burn_fast, speed, speed_fast]
"""
import json, os, sys

res, out = sys.argv[1], sys.argv[2]
data = os.path.join(res, "data/minecraft")


def tag(name, seen=None):
    seen = seen or set()
    path = os.path.join(data, "tags/item", name.split(":", 1)[1] + ".json")
    if name in seen or not os.path.exists(path):
        return []
    seen.add(name)
    items = []
    for v in json.load(open(path))["values"]:
        v = v["id"] if isinstance(v, dict) else v
        items += tag(v[1:], seen) if v.startswith("#") else [v]
    return items


def ingredient(ing):
    if isinstance(ing, list):
        return [i for x in ing for i in ingredient(x)]
    if isinstance(ing, dict):
        if "tag" in ing:
            return tag(ing["tag"] if ":" in ing["tag"] else "minecraft:" + ing["tag"])
        return [ing["item"]]
    if ing.startswith("#"):
        return tag(ing[1:])
    return [ing]


recipes = []
cooking = {"minecraft:smelting", "minecraft:smoking", "minecraft:blasting", "minecraft:campfire_cooking"}
default_time = {"minecraft:smelting": 200, "minecraft:smoking": 100, "minecraft:blasting": 100, "minecraft:campfire_cooking": 100}
files = sorted(os.path.join(dp, f) for dp, _, fs in os.walk(os.path.join(data, "recipe")) for f in fs if f.endswith(".json"))
for path in files:
    r = json.load(open(path))
    if r.get("type") not in cooking:
        continue
    result = r["result"]
    rid, count = (result, 1) if isinstance(result, str) else (result.get("id") or result.get("item"), result.get("count", 1))
    recipes.append([r["type"], ingredient(r["ingredient"]), rid, count, r.get("cookingtime", default_time[r["type"]]), r.get("experience", 0.0)])

unknown = set()


def provider(kind, ref, fast):
    """A context int/float provider: a number, an id of a file, or a node."""
    if isinstance(ref, (int, float)):
        return ref
    if isinstance(ref, str):
        ns, path = ref.split(":", 1) if ":" in ref else ("minecraft", ref)
        for k in (kind, "context_int_provider", "context_float_provider"):
            p = os.path.join(res, "data", ns, k, path + ".json")
            if os.path.exists(p):
                return provider(k, json.load(open(p)), fast)
        unknown.add(ref)
        return 0
    t = ref.get("type", "")
    if t == "minecraft:constant":
        return ref["value"]
    if t == "minecraft:div":
        a, b = provider(kind, ref["left"], fast), provider(kind, ref["right"], fast)
        return a // b if isinstance(a, int) and isinstance(b, int) and b else (a / b if b else 0)
    if t == "minecraft:mul":
        return provider(kind, ref["left"], fast) * provider(kind, ref["right"], fast)
    if t == "minecraft:conditional":
        on = fast if ref["condition"] == "minecraft:block/fast_cooking" else False
        return provider(kind, ref["on_true" if on else "on_false"], fast)
    unknown.add(t)
    return 0


items = json.load(open(os.path.join(res, "items.json")))
fuels = {}
for name, comps in items.items():
    fuel = comps.get("minecraft:cooking_fuel")
    if not fuel:
        continue
    burn = fuel.get("burn_time", 0)
    speed = fuel.get("speed_multiplier", 1.0)
    fuels[name] = [int(provider("context_int_provider", burn, False)), int(provider("context_int_provider", burn, True)),
                   float(provider("context_float_provider", speed, False)), float(provider("context_float_provider", speed, True))]
json.dump({"recipes": recipes, "fuels": fuels}, open(out, "w"), separators=(",", ":"))
print(f"cooking: {len(recipes)} recipes, {len(fuels)} fuels (coal {fuels.get('minecraft:coal')}, lava {fuels.get('minecraft:lava_bucket')}){' unknown: ' + str(sorted(unknown)) if unknown else ''}")
