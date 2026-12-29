"""Per-state render info for the calculator renderer, from the user's own
26.3 client jar (textures, block-state and model files) and Horizon's
facts.json (the registry order of states).

    python3 -I pack_blockinfo.py CLIENT.jar FACTS.json OUT.bin

OUT.bin: b"HZBI", u32 count, then per state (registry order):
    u8 class (0 invisible, 1 solid, 2 water), u16 top RGB565, u16 side RGB565
all little-endian. Colours are the texture's average over opaque pixels,
with the biome tints of plains applied (grass, foliage, water).
"""
import json
import struct
import sys
import zipfile
import zlib

INVISIBLE = {"air", "cave_air", "void_air", "light", "barrier", "structure_void"}
# Thin or cross-shaped plants: not drawn as cubes (yet).
PLANT_WORDS = (
    "short_grass", "tall_grass", "fern", "dead_bush", "seagrass", "kelp", "vine",
    "sapling", "flower", "tulip", "dandelion", "poppy", "orchid", "allium", "azure_bluet",
    "oxeye_daisy", "cornflower", "lily_of_the_valley", "wither_rose", "sunflower", "lilac",
    "rose_bush", "peony", "sugar_cane", "sweet_berry_bush", "torch", "lily_pad", "bush",
    "eyeblossom", "leaf_litter", "firefly_bush", "petals", "wildflowers", "cactus_flower",
    "mushroom", "fungus", "roots", "sprouts", "glow_lichen", "hanging_moss", "pale_moss_carpet",
    "big_dripleaf", "small_dripleaf", "spore_blossom", "cave_vines", "pitcher", "torchflower",
    "bamboo_sapling", "pointed_dripstone", "rail", "redstone_wire", "button", "lever", "tripwire",
    "ladder", "cobweb", "coral", "sea_pickle", "frogspawn", "snow_layer_none",
)
PLAINS_GRASS = (0x91, 0xBD, 0x59)
FOLIAGE = (0x77, 0xAB, 0x2F)
TINTS = {
    "grass_block": PLAINS_GRASS,  # top only, see below
    "oak_leaves": FOLIAGE, "jungle_leaves": FOLIAGE, "acacia_leaves": FOLIAGE,
    "dark_oak_leaves": FOLIAGE, "mangrove_leaves": FOLIAGE,
    "birch_leaves": (0x80, 0xA7, 0x55), "spruce_leaves": (0x61, 0x99, 0x61),
    "water": (0x3F, 0x76, 0xE4), "bubble_column": (0x3F, 0x76, 0xE4),
}


def png_pixels(data):
    """RGBA pixels of a PNG (any bit depth / colour type MC uses)."""
    assert data[:8] == b"\x89PNG\r\n\x1a\n"
    pos, idat, plte, trns = 8, b"", None, None
    while pos < len(data):
        n = struct.unpack(">I", data[pos:pos + 4])[0]
        kind = data[pos + 4:pos + 8]
        body = data[pos + 8:pos + 8 + n]
        pos += 12 + n
        if kind == b"IHDR":
            w, h, depth, ctype, _, _, interlace = struct.unpack(">IIBBBBB", body)
        elif kind == b"PLTE":
            plte = body
        elif kind == b"tRNS":
            trns = body
        elif kind == b"IDAT":
            idat += body
    if interlace:
        return []
    channels = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[ctype]
    bpp = max(1, channels * depth // 8)
    stride = (w * channels * depth + 7) // 8
    raw = zlib.decompress(idat)
    rows, prev, i = [], bytearray(stride), 0
    for _ in range(h):
        f = raw[i]
        line = bytearray(raw[i + 1:i + 1 + stride])
        i += 1 + stride
        for x in range(stride):
            a = line[x - bpp] if x >= bpp else 0
            b = prev[x]
            c = prev[x - bpp] if x >= bpp else 0
            if f == 1:
                line[x] = (line[x] + a) & 255
            elif f == 2:
                line[x] = (line[x] + b) & 255
            elif f == 3:
                line[x] = (line[x] + (a + b) // 2) & 255
            elif f == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                line[x] = (line[x] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        rows.append(line)
        prev = line
    out = []
    maxv = (1 << depth) - 1
    for line in rows:
        if depth < 8:
            vals = []
            for byte in line:
                for s in range(8 - depth, -1, -depth):
                    vals.append((byte >> s) & maxv)
            vals = vals[: w * channels]
        elif depth == 16:
            vals = [line[k] for k in range(0, len(line), 2)]
        else:
            vals = list(line)
        for x in range(w):
            px = vals[x * channels:(x + 1) * channels]
            if ctype == 3:
                idx = px[0]
                r, g, b = plte[idx * 3:idx * 3 + 3]
                a = trns[idx] if trns and idx < len(trns) else 255
            elif ctype == 0:
                v = px[0] * 255 // maxv if depth < 8 else px[0]
                r = g = b = v
                a = 255
            elif ctype == 4:
                r = g = b = px[0]
                a = px[1]
            elif ctype == 2:
                r, g, b = px
                a = 255
            else:
                r, g, b, a = px
            out.append((r, g, b, a))
    return out


def average(jar, tex, cache):
    if tex in cache:
        return cache[tex]
    name = tex.split(":")[-1]
    path = f"assets/minecraft/textures/{name}.png"
    try:
        px = png_pixels(jar.read(path))
    except KeyError:
        cache[tex] = None
        return None
    solid = [p for p in px if p[3] > 128] or px
    if not solid:
        cache[tex] = None
        return None
    n = len(solid)
    avg = tuple(sum(p[k] for p in solid) // n for k in range(3))
    cache[tex] = avg
    return avg


def model_textures(jar, model, depth=0):
    """A model's texture variables, its parents' underneath."""
    if depth > 10 or not model:
        return {}
    name = model.split(":")[-1]
    try:
        m = json.loads(jar.read(f"assets/minecraft/models/{name}.json"))
    except KeyError:
        return {}
    tex = model_textures(jar, m.get("parent"), depth + 1)
    tex.update(m.get("textures", {}))
    return tex


def resolve(tex, key, depth=0):
    v = tex.get(key)
    while depth < 10:
        if isinstance(v, dict):  # newer models: {"sprite": "...", ...}
            v = v.get("sprite")
        if isinstance(v, str) and v.startswith("#"):
            v = tex.get(v[1:])
            depth += 1
            continue
        break
    return v if isinstance(v, str) else None


def block_model(jar, block):
    try:
        bs = json.loads(jar.read(f"assets/minecraft/blockstates/{block}.json"))
    except KeyError:
        return None
    if "variants" in bs:
        v = next(iter(bs["variants"].values()))
    else:
        v = bs["multipart"][0]["apply"]
    if isinstance(v, list):
        v = v[0]
    return v.get("model")


def tint(c, t):
    return tuple(c[k] * t[k] // 255 for k in range(3))


def rgb565(c):
    r, g, b = c
    return (r >> 3) << 11 | (g >> 2) << 5 | (b >> 3)


def main():
    jar = zipfile.ZipFile(sys.argv[1])
    facts = json.load(open(sys.argv[2]))
    out = bytearray(b"HZBI") + struct.pack("<I", len(facts["states"]))
    per_block, cache, missing = {}, {}, set()
    for row in facts["states"]:
        full, air, fluid = row[0], row[1], row[2]
        block = full.split(":")[-1]
        if block not in per_block:
            if air or block in INVISIBLE:
                info = (0, (0, 0, 0), (0, 0, 0))
            elif any(w in block for w in PLANT_WORDS) and not block.endswith("_block"):
                info = (0, (0, 0, 0), (0, 0, 0))
            else:
                tex = model_textures(jar, block_model(jar, block))
                top = next((resolve(tex, k) for k in ("top", "end", "up", "all", "texture", "particle") if resolve(tex, k)), None)
                side = next((resolve(tex, k) for k in ("side", "north", "all", "texture", "particle") if resolve(tex, k)), None)
                if block == "water":
                    top = side = "block/water_still"
                if block == "lava":
                    top = side = "block/lava_still"
                ct = average(jar, top, cache) if top else None
                cs = average(jar, side, cache) if side else None
                if ct is None and cs is None:
                    missing.add(block)
                    ct = cs = (255, 0, 255)
                ct, cs = ct or cs, cs or ct
                if block in TINTS:
                    ct = tint(ct, TINTS[block])
                    if block != "grass_block":
                        cs = tint(cs, TINTS[block])
                cls = 2 if block in ("water", "bubble_column") else 1
                info = (cls, ct, cs)
            per_block[block] = info
        cls, ct, cs = per_block[block]
        out += struct.pack("<BHH", cls, rgb565(ct), rgb565(cs))
    open(sys.argv[3], "wb").write(out)
    shown = sum(1 for v in per_block.values() if v[0])
    print(f"{len(facts['states'])} states, {len(per_block)} blocks ({shown} drawn), {len(out)} bytes")
    if missing:
        print("no texture found (magenta):", " ".join(sorted(missing))[:600])
    for b in ("stone", "grass_block", "dirt", "oak_leaves", "water", "sand", "oak_log", "deepslate"):
        print(f"  {b}: class {per_block[b][0]} top #{bytes(per_block[b][1]).hex()} side #{bytes(per_block[b][2]).hex()}")


main()
