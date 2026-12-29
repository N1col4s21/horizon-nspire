//! The Nether's land, made as the player goes, chunk by chunk.
//!
//! Its terrain is Horizon's own generator's, exactly (`generate_proto` of
//! the `minecraft:the_nether` dimension: the noise, the biomes, the surface
//! rules, the carvers): the Nether a seed has in vanilla, at the same
//! coordinates. Its data is the worldgen bundle cut to the Nether
//! (`worldgen-nether/`, 1.3 MB loaded where the whole bundle took 3.1).
//!
//! Its decoration is the port's own: vanilla's Nether features (glowstone
//! clusters, the ores and blobs, fire patches, lava springs, huge fungi,
//! vines, roots, basalt pillars and columns, deltas) at their vanilla counts
//! and heights, but not placed by vanilla's random sequence. Horizon's
//! decoration needs ~7.5 MB of tables and 3x3 proto chunks of ~190 KB each:
//! more than the calculator has.
//!
//! A chunk made once is kept in the world's `DIM-1/nether.tns` (its blocks
//! and biomes, zlib'd), so going back costs a read, not a second of
//! generating. Its light is made in play by Horizon's light engine
//! (`Lighting::light_chunk`), without sky light.
use crate::scene::Error;
use crate::store::{self, Store};
use horizon_core::paletted::PalettedContainer;
use horizon_render_core::chunk::{BIOME_STRATEGY, Chunk, Light, Section};
use horizon_world::registry::BlockRegistry;
use horizon_world::worldgen::generator::{GeneratorData, GeneratorWorker, OverworldGenerator};
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

/// The Nether's folder in a world's save (vanilla's name).
pub const DIR: &str = "DIM-1";
/// The worldgen bundle cut to the Nether, in the data folder.
pub const WORLDGEN: &str = "worldgen-nether";
/// The made chunks, in the Nether's folder.
pub const CHUNKS: &str = "nether.tns";
/// The Nether's build height (`dimension_type/the_nether`: 0..256).
const HEIGHT: i32 = 256;
/// The render chunk's section holding y 0 (the overworld layout, from -64).
const FIRST: usize = 4;
const SECTIONS: usize = 16;
/// Vanilla's Nether lava sea (`sea_level` 32: lava up to and including 31).
pub const LAVA_SEA: i32 = 31;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Biome {
    Wastes,
    SoulSandValley,
    Crimson,
    Warped,
    Deltas,
}
impl Biome {
    fn of(name: &str) -> Self {
        match name {
            "minecraft:soul_sand_valley" => Self::SoulSandValley,
            "minecraft:crimson_forest" => Self::Crimson,
            "minecraft:warped_forest" => Self::Warped,
            "minecraft:basalt_deltas" => Self::Deltas,
            _ => Self::Wastes,
        }
    }
}

/// The states the decoration places.
#[derive(Clone, Copy, Default)]
struct Blocks {
    air: u16,
    netherrack: u16,
    lava: u16,
    glowstone: u16,
    fire: u16,
    soul_fire: u16,
    soul_sand: u16,
    soul_soil: u16,
    magma: u16,
    gravel: u16,
    blackstone: u16,
    basalt: u16,
    gold_ore: u16,
    quartz_ore: u16,
    debris: u16,
    brown_mushroom: u16,
    red_mushroom: u16,
    crimson_stem: u16,
    warped_stem: u16,
    nether_wart_block: u16,
    warped_wart_block: u16,
    shroomlight: u16,
    weeping_vines: u16,
    weeping_vines_plant: u16,
    twisting_vines: u16,
    twisting_vines_plant: u16,
    crimson_roots: u16,
    warped_roots: u16,
    crimson_fungus: u16,
    warped_fungus: u16,
    sprouts: u16,
    crimson_nylium: u16,
    warped_nylium: u16,
    bedrock: u16,
}

/// A chunk's Nether blocks (y 0..256, `y << 8 | z << 4 | x`), a section
/// (8 KB) a piece: the calculator's heap has room for 128 KB, not in one.
pub struct Cells(Vec<Vec<u16>>);
impl Cells {
    fn new(v: u16) -> Self {
        Cells((0..SECTIONS).map(|_| vec![v; 4096]).collect())
    }
}
impl std::ops::Index<usize> for Cells {
    type Output = u16;
    fn index(&self, i: usize) -> &u16 {
        &self.0[i >> 12][i & 4095]
    }
}
impl std::ops::IndexMut<usize> for Cells {
    fn index_mut(&mut self, i: usize) -> &mut u16 {
        &mut self.0[i >> 12][i & 4095]
    }
}

fn splitmix(s: &mut u64) -> u64 {
    *s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *s;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

pub struct NetherGen {
    worker: GeneratorWorker,
    _generator: OverworldGenerator,
    /// the generator's biome ids to the render side's, and to their kinds
    render_ids: Vec<u16>,
    kinds: Vec<Biome>,
    store: Store,
    b: Blocks,
    seed: i64,
    /// the render ids' names (the mobs' spawning, the fishing)
    pub names: std::collections::HashMap<u16, String>,
}

impl NetherGen {
    /// The generator for `seed`, from `root`'s Nether bundle, keeping its
    /// chunks in `dim` (the world's `DIM-1`).
    pub fn open(root: &Path, dim: &Path, seed: i64, registry: &'static BlockRegistry) -> Result<Self, Error> {
        // the generator's biome and carver caches kept small (they grew
        // ~18 KB a chunk made, until the calculator ran out)
        horizon_world::worldgen::generator::NSPIRE_CACHE_LIMIT.store(32, std::sync::atomic::Ordering::Relaxed);
        let data = GeneratorData::load_terrain(&root.join(WORLDGEN), registry)?;
        let names: Vec<String> = data.biome_names().iter().map(|n| n.to_string()).collect();
        let biomes = horizon_render_core::biome::Biomes::load(root)?;
        let render_ids: Vec<u16> = names.iter().map(|n| biomes.id(n)).collect();
        drop(biomes);
        let kinds = names.iter().map(|n| Biome::of(n)).collect();
        let generator = OverworldGenerator::for_world(data, seed, "minecraft:normal", "minecraft:the_nether", false)?;
        let worker = generator.worker();
        let _ = std::fs::create_dir_all(dim);
        let path = dim.join(CHUNKS);
        let store = if store::is_store(&path) { Store::open(&path)? } else { Store::create(&path, [0, 0], names.clone())? };
        let s = |n: &str| -> Result<u16, Error> { registry.default_state(&format!("minecraft:{n}")).map(|s| s.0 as u16).ok_or_else(|| format!("no {n}").into()) };
        let persistent = |n: &str| -> Result<u16, Error> { s(n) };
        let b = Blocks {
            air: s("air")?,
            netherrack: s("netherrack")?,
            lava: s("lava")?,
            glowstone: s("glowstone")?,
            fire: s("fire")?,
            soul_fire: s("soul_fire")?,
            soul_sand: s("soul_sand")?,
            soul_soil: s("soul_soil")?,
            magma: s("magma_block")?,
            gravel: s("gravel")?,
            blackstone: s("blackstone")?,
            basalt: s("basalt")?,
            gold_ore: s("nether_gold_ore")?,
            quartz_ore: s("nether_quartz_ore")?,
            debris: s("ancient_debris")?,
            brown_mushroom: s("brown_mushroom")?,
            red_mushroom: s("red_mushroom")?,
            crimson_stem: s("crimson_stem")?,
            warped_stem: s("warped_stem")?,
            nether_wart_block: persistent("nether_wart_block")?,
            warped_wart_block: persistent("warped_wart_block")?,
            shroomlight: s("shroomlight")?,
            weeping_vines: s("weeping_vines")?,
            weeping_vines_plant: s("weeping_vines_plant")?,
            twisting_vines: s("twisting_vines")?,
            twisting_vines_plant: s("twisting_vines_plant")?,
            crimson_roots: s("crimson_roots")?,
            warped_roots: s("warped_roots")?,
            crimson_fungus: s("crimson_fungus")?,
            warped_fungus: s("warped_fungus")?,
            sprouts: s("nether_sprouts")?,
            crimson_nylium: s("crimson_nylium")?,
            warped_nylium: s("warped_nylium")?,
            bedrock: s("bedrock")?,
        };
        let names_by_id = render_ids.iter().zip(&names).map(|(&id, n)| (id, n.clone())).collect();
        Ok(Self { worker, _generator: generator, render_ids, kinds, store, b, seed, names: names_by_id })
    }

    /// Chunk `cx cz`: read when it was made before, else made (terrain and
    /// decoration) and kept. Unlit (`lit`, light 0): `Lighting::light_chunk`
    /// lights it once it is in the world.
    pub fn chunk(&mut self, cx: i32, cz: i32) -> Result<Chunk, Error> {
        let (cells, quarts) = match self.read(cx, cz)? {
            Some(c) => c,
            None => {
                let c = self.make(cx, cz)?;
                self.write(cx, cz, &c.0, &c.1)?;

                c
            }
        };
        let mut chunk = Chunk::empty(cx, cz);
        let n = chunk.sections.len();
        for s in 0..n {
            let ns = (s as i32 - FIRST as i32).clamp(0, SECTIONS as i32 - 1) as usize;
            let inside = s >= FIRST && s < FIRST + SECTIONS;
            let sec = Arc::make_mut(&mut chunk.sections[s]);
            if inside {
                let mut buf = [0u32; 4096];
                let mut any = false;
                for (i, v) in buf.iter_mut().enumerate() {
                    *v = u32::from(cells[ns * 4096 + i]);
                    any |= *v != u32::from(self.b.air);
                }
                if any {
                    sec.blocks = Section::from_blocks(&buf);
                }
            }
            let biomes: Vec<u32> = (0..64).map(|i| u32::from(quarts[ns * 64 + i])).collect();
            sec.biomes = PalettedContainer::from_values(BIOME_STRATEGY, &biomes);
        }
        crate::scene::set_lighting(&mut chunk, (0..n).map(|_| Light::Uniform(0)).collect());
        chunk.lit = true;
        Ok(chunk)
    }

    /// The sections (by y / 16) always meshed: none (the Nether is a cave;
    /// only those near the player are).
    pub fn surface(&self) -> (i32, i32) {
        (1, 0)
    }

    /// A made chunk's blocks (y 0..256, `y << 8 | z << 4 | x`) and quart
    /// biomes (render ids, `qy << 4 | qz << 2 | qx`).
    fn read(&self, cx: i32, cz: i32) -> Result<Option<(Cells, Vec<u16>)>, Error> {
        let Some(mut r) = self.store.reader(cx, cz)? else { return Ok(None) };
        let mut cells = Cells::new(0);
        let mut quarts = vec![0u16; SECTIONS * 64];
        // runs of (count, value), u16 each, over the cells then the quarts
        let total = (HEIGHT * 256) as usize + quarts.len();
        let (mut i, mut pair) = (0usize, [0u8; 4]);
        while i < total {
            r.read_exact(&mut pair)?;
            let (n, v) = (usize::from(u16::from_le_bytes([pair[0], pair[1]])), u16::from_le_bytes([pair[2], pair[3]]));
            for k in i..(i + n).min(total) {
                if k < (HEIGHT * 256) as usize {
                    cells[k] = v;
                } else {
                    quarts[k - (HEIGHT * 256) as usize] = v;
                }
            }
            i += n.max(1);
        }
        Ok(Some((cells, quarts)))
    }
    fn write(&mut self, cx: i32, cz: i32, cells: &Cells, quarts: &[u16]) -> Result<(), Error> {
        self.store.put_stored(cx, cz, |w| {
            let mut buf = Vec::with_capacity(1024);
            let all = (0..(HEIGHT * 256) as usize).map(|k| cells[k]).chain(quarts.iter().copied());
            let (mut run, mut value) = (0u16, None::<u16>);
            let mut flush = |buf: &mut Vec<u8>, run: u16, v: u16, w: &mut dyn FnMut(&[u8])| {
                buf.extend(run.to_le_bytes());
                buf.extend(v.to_le_bytes());
                if buf.len() >= 1020 {
                    w(buf);
                    buf.clear();
                }
            };
            for v in all {
                match value {
                    Some(p) if p == v && run < u16::MAX => run += 1,
                    Some(p) => {
                        flush(&mut buf, run, p, w);
                        value = Some(v);
                        run = 1;
                    }
                    None => {
                        value = Some(v);
                        run = 1;
                    }
                }
            }
            if let Some(p) = value {
                flush(&mut buf, run, p, w);
            }
            w(&buf);
            Ok(())
        })
    }

    /// Horizon's terrain, then the decoration.
    fn make(&mut self, cx: i32, cz: i32) -> Result<(Cells, Vec<u16>), Error> {
        let proto = self.worker.generate_proto(horizon_core::position::ChunkPos::new(cx, cz))?;
        let mut cells = Cells::new(self.b.air);
        for y in 0..HEIGHT {
            for z in 0..16 {
                for x in 0..16 {
                    cells[(y * 256 + z * 16 + x) as usize] = proto.block(x, y, z).0 as u16;
                }
            }
        }
        let mut quarts = vec![0u16; SECTIONS * 64];
        let mut kinds = vec![Biome::Wastes; SECTIONS * 64];
        for qy in 0..SECTIONS as i32 * 4 {
            for qz in 0..4 {
                for qx in 0..4 {
                    let id = proto.biome_id_at(qx * 4, qy * 4, qz * 4).0 as usize;
                    let i = (qy * 16 + qz * 4 + qx) as usize;
                    quarts[i] = self.render_ids.get(id).copied().unwrap_or(0);
                    kinds[i] = self.kinds.get(id).copied().unwrap_or(Biome::Wastes);
                }
            }
        }
        drop(proto);
        self.decorate(cx, cz, &mut cells, &kinds);
        Ok((cells, quarts))
    }

    /// The decoration of vanilla's Nether biomes (their `features` lists:
    /// counts, heights and sizes as there).
    fn decorate(&self, cx: i32, cz: i32, cells: &mut Cells, kinds: &[Biome]) {
        let b = self.b;
        let mut s = (self.seed as u64) ^ (cx as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (cz as i64 as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ 0x4E45_5448;
        splitmix(&mut s);
        let mut rng = move |n: i32| (splitmix(&mut s) % n.max(1) as u64) as i32;
        let at = |x: i32, y: i32, z: i32| (y * 256 + z * 16 + x) as usize;
        let inside = |x: i32, y: i32, z: i32| (0..16).contains(&x) && (0..16).contains(&z) && (1..HEIGHT - 1).contains(&y);
        let biome = |x: i32, y: i32, z: i32| kinds[((y.clamp(0, HEIGHT - 1) >> 2) * 16 + ((z & 15) >> 2) * 4 + ((x & 15) >> 2)) as usize];
        let centre = biome(8, 64, 8);
        let stone = |v: u16| v == b.netherrack || v == b.blackstone || v == b.basalt;
        let floors = |cells: &Cells, x: i32, z: i32| -> Vec<i32> { (1..127).filter(|&y| cells[at(x, y, z)] == b.air && stone_or_soil(cells[at(x, y - 1, z)], &b)).collect() };

        // ores and blobs: an ellipsoid-ish vein of `size` in the base stone
        let mut ore = |cells: &mut Cells, rng: &mut dyn FnMut(i32) -> i32, tries: i32, size: i32, lo: i32, hi: i32, state: u16, any_stone: bool| {
            for _ in 0..tries {
                let (mut x, mut y, mut z) = (rng(16), lo + rng((hi - lo).max(1)), rng(16));
                for _ in 0..size {
                    if inside(x, y, z) {
                        let i = at(x, y, z);
                        if cells[i] == b.netherrack || (any_stone && stone(cells[i])) {
                            cells[i] = state;
                        }
                    }
                    match rng(6) {
                        0 => x += 1,
                        1 => x -= 1,
                        2 => y += 1,
                        3 => y -= 1,
                        4 => z += 1,
                        _ => z -= 1,
                    }
                }
            }
        };
        ore(cells, &mut rng, 2, 33, 5, 41, b.gravel, false);
        ore(cells, &mut rng, 2, 33, 5, 31, b.blackstone, false);
        let deltas = centre == Biome::Deltas;
        ore(cells, &mut rng, if deltas { 20 } else { 10 }, 10, 10, 117, b.gold_ore, false);
        ore(cells, &mut rng, if deltas { 32 } else { 16 }, 14, 10, 117, b.quartz_ore, false);
        ore(cells, &mut rng, 4, 33, 27, 36, b.magma, false);
        ore(cells, &mut rng, 1, 3, 8, 24, b.debris, true);
        ore(cells, &mut rng, 1, 2, 8, 119, b.debris, true);
        if centre == Biome::SoulSandValley {
            ore(cells, &mut rng, 12, 12, 0, 31, b.soul_sand, false);
        }
        if deltas {
            // basalt and blackstone blobs (`basalt_blobs` 75, `blackstone_blobs` 25)
            ore(cells, &mut rng, 75, 12, 0, 127, b.basalt, false);
            ore(cells, &mut rng, 25, 12, 0, 127, b.blackstone, false);
        }

        // springs: lava in the rock, closed (16) and open on one side (8)
        for (tries, holes) in [(16, 0), (8, 1)] {
            for _ in 0..tries {
                let (x, y, z) = (1 + rng(14), 10 + rng(108), 1 + rng(14));
                if cells[at(x, y, z)] != b.netherrack {
                    continue;
                }
                let around = [(1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1), (0, -1, 0)];
                let rock = around.iter().filter(|d| stone(cells[at(x + d.0, y + d.1, z + d.2)])).count();
                let air = around.iter().filter(|d| cells[at(x + d.0, y + d.1, z + d.2)] == b.air).count();
                if rock == 5 - holes && air == holes {
                    cells[at(x, y, z)] = b.lava;
                }
            }
        }

        // glowstone (`glowstone_extra` biased 0..9, `glowstone` 10): from a
        // spot under the ceiling, clusters hanging down (GlowstoneFeature)
        let extra = rng(10) + 1;
        let clusters = rng(extra) + 10;
        for _ in 0..clusters {
            let (x0, z0) = (rng(16), rng(16));
            let y0 = 4 + rng(120);
            if !inside(x0, y0, z0) || cells[at(x0, y0, z0)] != b.air || !stone(cells[at(x0, y0 + 1, z0)]) {
                continue;
            }
            cells[at(x0, y0, z0)] = b.glowstone;
            for _ in 0..1500 {
                let (x, y, z) = (x0 + rng(8) - rng(8), y0 - rng(12), z0 + rng(8) - rng(8));
                if !inside(x, y, z) || cells[at(x, y, z)] != b.air {
                    continue;
                }
                let n = [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)]
                    .iter()
                    .filter(|d| inside(x + d.0, y + d.1, z + d.2) && cells[at(x + d.0, y + d.1, z + d.2)] == b.glowstone)
                    .count();
                if n == 1 {
                    cells[at(x, y, z)] = b.glowstone;
                }
            }
        }

        // fire patches: on netherrack (`patch_fire`), soul fire on soul soil
        // and sand (`patch_soul_fire`)
        for _ in 0..rng(6) {
            let (x0, z0) = (rng(16), rng(16));
            let f = floors(cells, x0, z0);
            if f.is_empty() {
                continue;
            }
            let y0 = f[rng(f.len() as i32) as usize];
            for _ in 0..24 {
                let (x, y, z) = (x0 + rng(8) - rng(8), y0 + rng(4) - rng(4), z0 + rng(8) - rng(8));
                if !inside(x, y, z) || cells[at(x, y, z)] != b.air {
                    continue;
                }
                let under = cells[at(x, y - 1, z)];
                if under == b.netherrack {
                    cells[at(x, y, z)] = b.fire;
                } else if under == b.soul_soil || under == b.soul_sand {
                    cells[at(x, y, z)] = b.soul_fire;
                }
            }
        }
        // mushrooms (`brown_mushroom_nether`, `red_mushroom_nether`: one chunk in two)
        for m in [b.brown_mushroom, b.red_mushroom] {
            if rng(2) == 0 {
                for _ in 0..8 {
                    let (x, z) = (rng(16), rng(16));
                    let f = floors(cells, x, z);
                    if let Some(&y) = f.get(rng(f.len().max(1) as i32) as usize)
                        && cells[at(x, y - 1, z)] == b.netherrack
                    {
                        cells[at(x, y, z)] = m;
                    }
                }
            }
        }

        // the forests: huge fungi (8 a chunk on every layer), vines, plants
        if matches!(centre, Biome::Crimson | Biome::Warped) {
            let crimson = centre == Biome::Crimson;
            let (stem, wart, nylium) = if crimson { (b.crimson_stem, b.nether_wart_block, b.crimson_nylium) } else { (b.warped_stem, b.warped_wart_block, b.warped_nylium) };
            for _ in 0..8 {
                let (x, z) = (2 + rng(12), 2 + rng(12));
                for y in floors(cells, x, z) {
                    if cells[at(x, y - 1, z)] != nylium || rng(3) != 0 {
                        continue;
                    }
                    huge_fungus(cells, &mut rng, &b, x, y, z, stem, wart, crimson);
                }
            }
            // roots, fungi, sprouts on the nylium (`*_forest_vegetation`)
            for _ in 0..48 {
                let (x, z) = (rng(16), rng(16));
                for y in floors(cells, x, z) {
                    if cells[at(x, y - 1, z)] == nylium && rng(4) == 0 {
                        cells[at(x, y, z)] = match rng(10) {
                            0 => if crimson { b.crimson_fungus } else { b.warped_fungus },
                            1 if !crimson => b.sprouts,
                            _ => if crimson { b.crimson_roots } else { b.warped_roots },
                        };
                    }
                }
            }
            // weeping vines down from the ceiling (crimson), twisting up (warped): 10
            for _ in 0..10 {
                let (x, z) = (rng(16), rng(16));
                let y = 10 + rng(110);
                if crimson {
                    if inside(x, y, z) && cells[at(x, y, z)] == b.air && stone_or_wart(cells[at(x, y + 1, z)], &b) {
                        let len = 1 + rng(8);
                        let mut k = 0;
                        while k < len && inside(x, y - k, z) && cells[at(x, y - k, z)] == b.air {
                            k += 1;
                        }
                        for i in 0..k {
                            cells[at(x, y - i, z)] = if i + 1 == k { b.weeping_vines } else { b.weeping_vines_plant };
                        }
                    }
                } else {
                    let f = floors(cells, x, z);
                    if let Some(&y) = f.get(rng(f.len().max(1) as i32) as usize) {
                        let len = 1 + rng(8);
                        let mut k = 0;
                        while k < len && inside(x, y + k, z) && cells[at(x, y + k, z)] == b.air {
                            k += 1;
                        }
                        for i in 0..k {
                            cells[at(x, y + i, z)] = if i + 1 == k { b.twisting_vines } else { b.twisting_vines_plant };
                        }
                    }
                }
            }
        }

        // soul sand valley: basalt pillars from floor to ceiling (`basalt_pillar` 10)
        if centre == Biome::SoulSandValley {
            for _ in 0..10 {
                let (x, z) = (rng(16), rng(16));
                let f = floors(cells, x, z);
                let Some(&y0) = f.get(rng(f.len().max(1) as i32) as usize) else { continue };
                let mut y = y0;
                while inside(x, y, z) && cells[at(x, y, z)] == b.air && y < y0 + 30 {
                    cells[at(x, y, z)] = b.basalt;
                    y += 1;
                }
            }
        }
        // basalt deltas: columns (`small_basalt_columns` 4, `large_basalt_columns` 2)
        // and the deltas, lava rimmed with magma (`delta` 40)
        if deltas {
            for (count, reach, tall) in [(4, 1, 4), (2, 3, 10)] {
                for _ in 0..count {
                    let (x0, z0) = (rng(16), rng(16));
                    let f = floors(cells, x0, z0);
                    let Some(&y0) = f.get(rng(f.len().max(1) as i32) as usize) else { continue };
                    for dz in -reach..=reach {
                        for dx in -reach..=reach {
                            let h = 1 + rng(tall);
                            for k in 0..h {
                                let (x, y, z) = (x0 + dx, y0 + k, z0 + dz);
                                if inside(x, y, z) && cells[at(x, y, z)] == b.air {
                                    cells[at(x, y, z)] = b.basalt;
                                }
                            }
                        }
                    }
                }
            }
            for _ in 0..40 {
                let (x0, z0) = (rng(16), rng(16));
                let f = floors(cells, x0, z0);
                let Some(&y) = f.get(rng(f.len().max(1) as i32) as usize) else { continue };
                let r = 1 + rng(3);
                for dz in -r..=r {
                    for dx in -r..=r {
                        let (x, z) = (x0 + dx, z0 + dz);
                        if !inside(x, y - 1, z) || !stone(cells[at(x, y - 1, z)]) || cells[at(x, y, z)] != b.air {
                            continue;
                        }
                        let rim = dx.abs() == r || dz.abs() == r;
                        cells[at(x, y - 1, z)] = if rim { b.magma } else { b.lava };
                    }
                }
            }
        }
        let _ = b.bedrock;
    }
}

/// A Nether biome's `fog_color` (its `minecraft:visual/fog_color`).
pub fn fog_colour(biome_name: &str) -> u32 {
    match biome_name {
        "minecraft:soul_sand_valley" => 0x1B4745,
        "minecraft:crimson_forest" => 0x330303,
        "minecraft:warped_forest" => 0x1A051A,
        "minecraft:basalt_deltas" => 0x685F70,
        _ => 0x330808,
    }
}

fn stone_or_soil(v: u16, b: &Blocks) -> bool {
    v == b.netherrack || v == b.blackstone || v == b.basalt || v == b.soul_sand || v == b.soul_soil || v == b.crimson_nylium || v == b.warped_nylium || v == b.gravel || v == b.magma
}
fn stone_or_wart(v: u16, b: &Blocks) -> bool {
    v == b.netherrack || v == b.nether_wart_block || v == b.crimson_nylium || v == b.blackstone || v == b.basalt
}

/// `HugeFungusFeature`: a stem 4..13 tall (one in twelve twice that), a hat
/// of wart blocks with shroomlights, vines hanging from a crimson one.
#[allow(clippy::too_many_arguments)]
fn huge_fungus(cells: &mut Cells, rng: &mut dyn FnMut(i32) -> i32, b: &Blocks, x: i32, y: i32, z: i32, stem: u16, wart: u16, crimson: bool) {
    let at = |x: i32, y: i32, z: i32| (y * 256 + z * 16 + x) as usize;
    let inside = |x: i32, y: i32, z: i32| (0..16).contains(&x) && (0..16).contains(&z) && (1..HEIGHT - 1).contains(&y);
    let mut height = 4 + rng(10);
    if rng(12) == 0 {
        height *= 2;
    }
    if !(0..height + 3).all(|k| inside(x, y + k, z) && cells[at(x, y + k, z)] == b.air) {
        return;
    }
    for k in 0..height {
        cells[at(x, y + k, z)] = stem;
    }
    let hat = (height / 3).clamp(2, 4);
    let top = y + height;
    for k in 0..hat + 1 {
        let yy = top - k;
        let r = if k == 0 { 1 } else { 2 };
        for dz in -r..=r {
            for dx in -r..=r {
                let (xx, zz) = (x + dx, z + dz);
                if !inside(xx, yy, zz) || cells[at(xx, yy, zz)] != b.air {
                    continue;
                }
                let edge = dx.abs() == r || dz.abs() == r;
                if k > 0 && !edge {
                    continue;
                }
                if rng(10) == 0 {
                    cells[at(xx, yy, zz)] = b.shroomlight;
                } else if rng(10) != 0 || k == 0 {
                    cells[at(xx, yy, zz)] = wart;
                    // a crimson hat's weeping vines
                    if crimson && k == hat && rng(6) == 0 {
                        let mut v = yy - 1;
                        let len = 1 + rng(4);
                        let mut n = 0;
                        while n < len && inside(xx, v, zz) && cells[at(xx, v, zz)] == b.air {
                            cells[at(xx, v, zz)] = if n + 1 == len { b.weeping_vines } else { b.weeping_vines_plant };
                            v -= 1;
                            n += 1;
                        }
                    }
                }
            }
        }
    }
    let _ = top;
}
