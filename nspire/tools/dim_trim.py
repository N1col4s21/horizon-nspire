#!/usr/bin/env python3
"""The worldgen bundle cut to what one dimension needs: its biomes, its noise
settings, the densities / noises / rules / carvers / features they name
(transitively), its multi-noise preset (the Nether's), the normal world
preset with only that dimension. Usage: dim_trim.py SRC DST [nether|end]"""
import json, os, re, shutil, sys

src, dst = sys.argv[1], sys.argv[2]
DIM = sys.argv[3] if len(sys.argv) > 3 else 'nether'
DIM_ID = {'nether': 'minecraft:the_nether', 'end': 'minecraft:the_end'}[DIM]
DIM_BIOMES = {'nether': ('minecraft:nether_wastes', 'minecraft:soul_sand_valley', 'minecraft:crimson_forest', 'minecraft:warped_forest', 'minecraft:basalt_deltas'),
              'end': ('minecraft:the_end', 'minecraft:end_highlands', 'minecraft:end_midlands', 'minecraft:small_end_islands', 'minecraft:end_barrens')}[DIM]
os.makedirs(dst, exist_ok=True)
load = lambda f: json.load(open(os.path.join(src, f + '.json')))
def names(v):
    t = v if isinstance(v, str) else json.dumps(v)
    out = set(re.findall(r'"(#?[a-z0-9_.-]+:[a-z0-9_./-]+)"', t))
    # the strings inside (each value is a JSON document as text)
    if not isinstance(v, str):
        for x in (v.values() if isinstance(v, dict) else v if isinstance(v, list) else []):
            if isinstance(x, str):
                out |= names(x)
    return out

settings = load('settings')
presets = load('presets')
world_presets = load('world_presets')
biomes = load('biomes')
densities = load('densities')
noises = load('noises')
rules = load('rules')
carvers = load('carvers')
conditions = load('conditions')

NETHER_BIOMES = [b for b in biomes if b in DIM_BIOMES]
key = 'minecraft:' + DIM
keep = {
    'settings': {key: settings[key]},
    'presets': {key: presets[key]} if key in presets else {},
    'biomes': {b: biomes[b] for b in NETHER_BIOMES},
}
wp = json.loads(world_presets['minecraft:normal'])
dims = wp.get('dimensions', {})
for d in list(dims):
    if d != DIM_ID:
        del dims[d]
keep['world_presets'] = {'minecraft:normal': json.dumps(wp)}

# what the kept parts name, transitively, in the named tables
tables = {'densities': densities, 'noises': noises, 'rules': rules, 'carvers': carvers, 'conditions': conditions}
for t in tables:
    keep[t] = {}
todo = set()
for v in [keep['settings'], keep['biomes'], keep['presets'], keep['world_presets']]:
    todo |= names(v)
seen = set()
while todo:
    n = todo.pop()
    if n in seen:
        continue
    seen.add(n)
    for t, table in tables.items():
        if n in table and n not in keep[t]:
            keep[t][n] = table[n]
            todo |= names(table[n])

# decoration: the placed features the nether biomes list, their features, transitively
if os.path.exists(os.path.join(src, 'features.json')):
    features = load('features')
    placed = load('placed_features')
    providers = load('state_providers')
    kf, kp, ks = {}, {}, {}
    todo = set()
    for b in keep['biomes'].values():
        todo |= names(b)
    seen = set()
    while todo:
        n = todo.pop()
        if n in seen:
            continue
        seen.add(n)
        for table, out in ((placed, kp), (features, kf), (providers, ks)):
            if n in table and n not in out:
                out[n] = table[n]
                todo |= names(table[n])
    keep['features'], keep['placed_features'], keep['state_providers'] = kf, kp, ks

# every noise (9 KB; the generator asks for some, the badlands' clay bands, whatever the dimension)
keep['noises'] = noises
# biome tags: only the kept biomes (and tags) in each
tags = load('biome_tags')
kt = {}
for name, text in tags.items():
    v = json.loads(text)
    vals = [x for x in v.get('values', []) if (x['id'] if isinstance(x, dict) else x).lstrip('#') in keep['biomes'] or (x['id'] if isinstance(x, dict) else x).startswith('#')]
    v['values'] = vals
    kt[name] = json.dumps(v)
# tags naming tags that are empty stay valid; drop references to tags that don't exist
for name, text in kt.items():
    v = json.loads(text)
    v['values'] = [x for x in v['values'] if not (isinstance(x, str) and x.startswith('#')) or x[1:] in kt]
    kt[name] = json.dumps(v)
keep['biome_tags'] = kt

# block tags: those the kept data names ("#minecraft:..."), and those they
# name in turn (the whole set took ~800 KB loaded, nearly all overworld's)
btags = load('block_tags')
text = ''.join(v if isinstance(v, str) else json.dumps(v) for t in keep.values() for v in t.values())
todo = set(re.findall(r'#([a-z0-9_.-]+:[a-z0-9_./-]+)', text))
# the tags the generator asks for by name (horizon-client-render assets.rs)
todo |= {'minecraft:blocks_motion_in_heightmap', 'minecraft:blocks_motion_in_heightmap_no_leaves', 'minecraft:blocks_fluid_flow'}
# and every name the generator's code spells out (tools/nether_named_tags.txt,
# from grepping horizon-world): the block tags among them
_named = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'nether_named_tags.txt')
if os.path.exists(_named):
    todo |= {l.strip() for l in open(_named) if l.strip()}
kb = {}
while todo:
    n = todo.pop()
    if n in kb or n not in btags:
        continue
    kb[n] = btags[n]
    todo |= set(re.findall(r'#([a-z0-9_.-]+:[a-z0-9_./-]+)', btags[n]))
keep['block_tags'] = kb
for t, v in keep.items():
    json.dump(v, open(os.path.join(dst, t + '.json'), 'w'), separators=(',', ':'))
# the rest as it is (tags, block flags, the block behaviour)
for f in os.listdir(src):
    p = os.path.join(src, f)
    base = f[:-5] if f.endswith('.json') else f
    if base in keep:
        continue
    if os.path.isdir(p):
        shutil.copytree(p, os.path.join(dst, f), dirs_exist_ok=True)
    else:
        shutil.copy(p, os.path.join(dst, f))
for t, v in keep.items():
    print(t, len(v), os.path.getsize(os.path.join(dst, t + '.json')))
