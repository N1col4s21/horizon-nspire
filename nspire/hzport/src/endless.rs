//! Endless worlds: a lightweight generator that makes a chunk in a moment,
//! so that the land is made as the player walks, a chunk at a time, instead
//! of all at once when the world is created (`scene::prepare`, Horizon's own
//! generator: byte-exact vanilla terrain, but megabytes of tables and seconds
//! a chunk on the calculator).
//!
//! The terrain is layered noise, as NumBlocks (NumPlay's Minecraft for the
//! NumWorks) and old Minecraft make it, with today's blocks: continents and
//! oceans, hills, mountains with snowy peaks, beaches; biomes from a
//! temperature and a humidity noise (plains, forest, birch forest, desert,
//! taiga, snowy plains, ocean, beach, stony peaks); caves from a 3D noise
//! sampled on a coarse grid and interpolated; ores in veins; deepslate below
//! 0 and bedrock at the bottom; trees (oak, birch, spruce), cacti, grass,
//! flowers and dead bushes. Everything follows from the seed and the chunk's
//! coordinates alone, so a chunk left behind is simply made again.
//!
//! Its light is the sky's, spread a few sweeps through the chunk (as
//! NumBlocks lights its cache), not Horizon's light engine (megabytes of
//! scratch).
use horizon_core::paletted::PalettedContainer;
use horizon_render_core::chunk::{BIOME_STRATEGY, Chunk, Light, Section};
use std::sync::Arc;

/// Microseconds spent per stage of `chunk` (columns, caves, fill, ores,
/// plants, sections, light), for measuring.
pub static STAGES: [std::sync::atomic::AtomicU64; 7] = [const { std::sync::atomic::AtomicU64::new(0) }; 7];
fn stage(i: usize, t: &mut std::time::Instant) {
    STAGES[i].fetch_add(t.elapsed().as_micros() as u64, std::sync::atomic::Ordering::Relaxed);
    *t = std::time::Instant::now();
}

/// The sea's surface: water up to and including this y.
pub const SEA: i32 = 62;
const MIN_Y: i32 = -64;

/// Block states the generator places, by name, from the registry.
#[derive(Clone, Copy, Default)]
pub struct Blocks {
    pub air: u32,
    stone: u32,
    deepslate: u32,
    dirt: u32,
    grass: u32,
    snowy_grass: u32,
    sand: u32,
    sandstone: u32,
    gravel: u32,
    water: u32,
    snow: u32,
    snow_block: u32,
    ice: u32,
    bedrock: u32,
    coal: u32,
    iron: u32,
    copper: u32,
    gold: u32,
    redstone: u32,
    diamond: u32,
    lapis: u32,
    deep_coal: u32,
    deep_iron: u32,
    deep_gold: u32,
    deep_redstone: u32,
    deep_diamond: u32,
    deep_lapis: u32,
    oak_log: u32,
    oak_leaves: u32,
    birch_log: u32,
    birch_leaves: u32,
    spruce_log: u32,
    spruce_leaves: u32,
    cactus: u32,
    short_grass: u32,
    dandelion: u32,
    poppy: u32,
    dead_bush: u32,
    clay: u32,
}

/// The render side's biome ids of the generator's biomes.
#[derive(Clone, Copy, Default)]
pub struct BiomeIds {
    pub plains: u16,
    pub forest: u16,
    pub birch_forest: u16,
    pub desert: u16,
    pub taiga: u16,
    pub snowy_plains: u16,
    pub ocean: u16,
    pub beach: u16,
    pub stony_peaks: u16,
}
/// The generator's biomes by name, for `BiomeIds` (minecraft: ids).
pub const BIOME_NAMES: [&str; 9] = [
    "minecraft:plains",
    "minecraft:forest",
    "minecraft:birch_forest",
    "minecraft:desert",
    "minecraft:taiga",
    "minecraft:snowy_plains",
    "minecraft:ocean",
    "minecraft:beach",
    "minecraft:stony_peaks",
];

#[derive(Clone, Copy, PartialEq)]
enum Biome {
    Plains,
    Forest,
    BirchForest,
    Desert,
    Taiga,
    SnowyPlains,
    Ocean,
    Beach,
    StonyPeaks,
}

/// Improved Perlin noise (Ken Perlin's), its permutation shuffled from a seed.
struct Perlin {
    p: [u8; 512],
    ox: f32,
    oy: f32,
    oz: f32,
}
fn splitmix(s: &mut u64) -> u64 {
    *s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *s;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}
impl Perlin {
    fn new(seed: &mut u64) -> Self {
        let mut perm: [u8; 256] = std::array::from_fn(|i| i as u8);
        for i in (1..256).rev() {
            let j = (splitmix(seed) % (i as u64 + 1)) as usize;
            perm.swap(i, j);
        }
        let mut p = [0u8; 512];
        for i in 0..512 {
            p[i] = perm[i & 255];
        }
        let off = |s: &mut u64| (splitmix(s) % 25_600) as f32 / 100.0;
        Self { p, ox: off(seed), oy: off(seed), oz: off(seed) }
    }
    fn fade(t: f32) -> f32 {
        t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
    }
    fn lerp(t: f32, a: f32, b: f32) -> f32 {
        a + t * (b - a)
    }
    fn grad(h: u8, x: f32, y: f32, z: f32) -> f32 {
        match h & 15 {
            0 => x + y,
            1 => -x + y,
            2 => x - y,
            3 => -x - y,
            4 => x + z,
            5 => -x + z,
            6 => x - z,
            7 => -x - z,
            8 => y + z,
            9 => -y + z,
            10 => y - z,
            11 => -y - z,
            12 => y + x,
            13 => -y + z,
            14 => y - x,
            _ => -y - z,
        }
    }
    /// About -1..1.
    fn noise(&self, x: f32, y: f32, z: f32) -> f32 {
        let (x, y, z) = (x + self.ox, y + self.oy, z + self.oz);
        let (fx, fy, fz) = (x.floor(), y.floor(), z.floor());
        let (xi, yi, zi) = ((fx as i32 & 255) as usize, (fy as i32 & 255) as usize, (fz as i32 & 255) as usize);
        let (x, y, z) = (x - fx, y - fy, z - fz);
        let (u, v, w) = (Self::fade(x), Self::fade(y), Self::fade(z));
        let p = &self.p;
        let a = p[xi] as usize + yi;
        let (aa, ab) = (p[a] as usize + zi, p[a + 1] as usize + zi);
        let b = p[xi + 1] as usize + yi;
        let (ba, bb) = (p[b] as usize + zi, p[b + 1] as usize + zi);
        Self::lerp(
            w,
            Self::lerp(v, Self::lerp(u, Self::grad(p[aa], x, y, z), Self::grad(p[ba], x - 1.0, y, z)), Self::lerp(u, Self::grad(p[ab], x, y - 1.0, z), Self::grad(p[bb], x - 1.0, y - 1.0, z))),
            Self::lerp(
                v,
                Self::lerp(u, Self::grad(p[aa + 1], x, y, z - 1.0), Self::grad(p[ba + 1], x - 1.0, y, z - 1.0)),
                Self::lerp(u, Self::grad(p[ab + 1], x, y - 1.0, z - 1.0), Self::grad(p[bb + 1], x - 1.0, y - 1.0, z - 1.0)),
            ),
        )
    }
}

/// Octaves of Perlin noise, each half the size and half as strong.
struct Fbm {
    octaves: Vec<Perlin>,
}
impl Fbm {
    fn new(seed: &mut u64, n: usize) -> Self {
        Self { octaves: (0..n).map(|_| Perlin::new(seed)).collect() }
    }
    /// About -1..1 (`scale` blocks per unit of the first octave).
    fn get2(&self, x: f32, z: f32, scale: f32) -> f32 {
        let (mut sum, mut amp, mut f, mut norm) = (0.0, 1.0, 1.0 / scale, 0.0);
        for o in &self.octaves {
            sum += o.noise(x * f, 0.0, z * f) * amp;
            norm += amp;
            amp *= 0.5;
            f *= 2.0;
        }
        sum / norm
    }
    fn get3(&self, x: f32, y: f32, z: f32, scale: f32, yscale: f32) -> f32 {
        let (mut sum, mut amp, mut f, mut norm) = (0.0, 1.0, 1.0, 0.0);
        for o in &self.octaves {
            sum += o.noise(x * f / scale, y * f / yscale, z * f / scale) * amp;
            norm += amp;
            amp *= 0.5;
            f *= 2.0;
        }
        sum / norm
    }
}

/// The terrain's noises at a grid point (every 4 blocks), as `column` blends them.
#[derive(Clone, Copy)]
struct Grid {
    top: f32,
    land: f32,
    t: f32,
    w: f32,
}

pub struct Generator {
    seed: i64,
    /// grid points made so far (a chunk's are mostly its neighbours' too)
    grid: std::cell::RefCell<std::collections::HashMap<(i32, i32), Grid>>,
    continent: Fbm,
    hills: Fbm,
    peaks: Fbm,
    _skip: Fbm,
    temperature: Fbm,
    humidity: Fbm,
    caves: Fbm,
    blocks: Blocks,
    pub biomes: BiomeIds,
}

/// A column's terrain: its top block's y and biome.
#[derive(Clone, Copy)]
struct Column {
    top: i32,
    biome: Biome,
}

impl Generator {
    pub fn new(seed: i64, blocks: Blocks, biomes: BiomeIds) -> Self {
        let mut s = seed as u64 ^ 0x6A09_E667_F3BC_C909;
        Self {
            seed,
            grid: Default::default(),
            continent: Fbm::new(&mut s, 4),
            hills: Fbm::new(&mut s, 4),
            peaks: Fbm::new(&mut s, 3),
            // (an octave pair once used for small bumps: drawn still, so the
            // other noises keep their seeds)
            _skip: Fbm::new(&mut s, 2),
            temperature: Fbm::new(&mut s, 2),
            humidity: Fbm::new(&mut s, 2),
            caves: Fbm::new(&mut s, 2),
            blocks,
            biomes,
        }
    }

    /// The block states by name (`state(name)`, `with(id, key, value)`).
    pub fn blocks(state: &dyn Fn(&str) -> Option<u32>, with: &dyn Fn(u32, &str, &str) -> Option<u32>) -> Option<Blocks> {
        let s = |n: &str| state(&format!("minecraft:{n}"));
        // leaves that never decay (`persistent`): the trees here have no
        // distances worked out
        let leaves = |n: &str| s(n).and_then(|id| with(id, "persistent", "true").or(Some(id)));
        let grass = s("grass_block")?;
        Some(Blocks {
            air: s("air")?,
            stone: s("stone")?,
            deepslate: s("deepslate")?,
            dirt: s("dirt")?,
            grass,
            snowy_grass: with(grass, "snowy", "true").unwrap_or(grass),
            sand: s("sand")?,
            sandstone: s("sandstone")?,
            gravel: s("gravel")?,
            water: s("water")?,
            snow: s("snow")?,
            snow_block: s("snow_block")?,
            ice: s("ice")?,
            bedrock: s("bedrock")?,
            coal: s("coal_ore")?,
            iron: s("iron_ore")?,
            copper: s("copper_ore")?,
            gold: s("gold_ore")?,
            redstone: s("redstone_ore")?,
            diamond: s("diamond_ore")?,
            lapis: s("lapis_ore")?,
            deep_coal: s("deepslate_coal_ore")?,
            deep_iron: s("deepslate_iron_ore")?,
            deep_gold: s("deepslate_gold_ore")?,
            deep_redstone: s("deepslate_redstone_ore")?,
            deep_diamond: s("deepslate_diamond_ore")?,
            deep_lapis: s("deepslate_lapis_ore")?,
            oak_log: s("oak_log")?,
            oak_leaves: leaves("oak_leaves")?,
            birch_log: s("birch_log")?,
            birch_leaves: leaves("birch_leaves")?,
            spruce_log: s("spruce_log")?,
            spruce_leaves: leaves("spruce_leaves")?,
            cactus: s("cactus")?,
            short_grass: s("short_grass")?,
            dandelion: s("dandelion")?,
            poppy: s("poppy")?,
            dead_bush: s("dead_bush")?,
            clay: s("clay")?,
        })
    }

    /// The noises at grid point gx gz (block gx * 4, gz * 4).
    fn grid(&self, gx: i32, gz: i32) -> Grid {
        if let Some(g) = self.grid.borrow().get(&(gx, gz)) {
            return *g;
        }
        let (fx, fz) = ((gx * 4) as f32, (gz * 4) as f32);
        // continents and oceans (the octaves' sum is about -0.5..0.5)
        let c = self.continent.get2(fx, fz, 1100.0) * 2.2 - 0.08;
        let h = self.hills.get2(fx, fz, 140.0);
        // land rises from the coast; mountains only well inland
        let land = (c + 0.15).clamp(-1.0, 1.0);
        let mut top = SEA as f32 + 2.0 + land * 22.0 + h * (6.0 + land.max(0.0) * 16.0);
        // ranges of mountains along the noise's ridges, only well inland
        let ridge = 1.0 - self.peaks.get2(fx, fz, 260.0).abs() * 2.0;
        top += (ridge - 0.62).max(0.0) * (land - 0.15).max(0.0) * 520.0;
        let t = self.temperature.get2(fx, fz, 800.0) * 2.0;
        let w = self.humidity.get2(fx, fz, 650.0) * 2.0;
        let g = Grid { top, land, t, w };
        let mut cache = self.grid.borrow_mut();
        // (a few chunks' worth: the table stays small, never a big block)
        if cache.len() > 1024 {
            cache.clear();
        }
        cache.insert((gx, gz), g);
        g
    }

    /// A column's height and biome (a pure function of x z): the grid's
    /// noises blended between its four corners (as vanilla interpolates its
    /// density between cells).
    fn column(&self, x: i32, z: i32) -> Column {
        let (gx, gz) = (x.div_euclid(4), z.div_euclid(4));
        let (tx, tz) = (x.rem_euclid(4) as f32 / 4.0, z.rem_euclid(4) as f32 / 4.0);
        let (a, b, c, d) = (self.grid(gx, gz), self.grid(gx + 1, gz), self.grid(gx, gz + 1), self.grid(gx + 1, gz + 1));
        let mix = |f: &dyn Fn(&Grid) -> f32| {
            let top = f(&a) + (f(&b) - f(&a)) * tx;
            let bottom = f(&c) + (f(&d) - f(&c)) * tx;
            top + (bottom - top) * tz
        };
        let top = mix(&|g| g.top).round() as i32;
        let land = mix(&|g| g.land);
        let t = mix(&|g| g.t) - (top - SEA - 20).max(0) as f32 * 0.012;
        let w = mix(&|g| g.w);
        let biome = if top < SEA - 1 {
            Biome::Ocean
        } else if top <= SEA + 1 && land < 0.1 {
            Biome::Beach
        } else if top > 120 {
            Biome::StonyPeaks
        } else if t < -0.3 {
            if w > 0.05 { Biome::Taiga } else { Biome::SnowyPlains }
        } else if t > 0.3 && w < 0.0 {
            Biome::Desert
        } else if w > 0.15 {
            if t > 0.1 { Biome::BirchForest } else { Biome::Forest }
        } else if w > 0.0 && t < -0.1 {
            Biome::Taiga
        } else {
            Biome::Plains
        };
        Column { top, biome }
    }

    /// A map's colour for column x z (RGB565): its biome's, darker lower.
    pub fn map_colour(&self, x: i32, z: i32) -> u16 {
        let c = self.column(x, z);
        let (r, g, b) = match c.biome {
            Biome::Ocean => (40, 70, 200),
            Biome::Beach => (220, 210, 150),
            Biome::Desert => (230, 200, 120),
            Biome::Plains => (110, 180, 70),
            Biome::Forest => (50, 130, 40),
            Biome::BirchForest => (90, 160, 60),
            Biome::Taiga => (50, 100, 70),
            Biome::SnowyPlains => (235, 240, 245),
            Biome::StonyPeaks => (140, 140, 140),
        };
        let k = (0.6 + (c.top - SEA) as f32 / 120.0).clamp(0.35, 1.3);
        let f = |v: i32| ((v as f32 * k).min(255.0)) as u16;
        (f(r) >> 3) << 11 | (f(g) >> 2) << 5 | f(b) >> 3
    }

    fn biome_id(&self, b: Biome) -> u16 {
        let i = &self.biomes;
        match b {
            Biome::Plains => i.plains,
            Biome::Forest => i.forest,
            Biome::BirchForest => i.birch_forest,
            Biome::Desert => i.desert,
            Biome::Taiga => i.taiga,
            Biome::SnowyPlains => i.snowy_plains,
            Biome::Ocean => i.ocean,
            Biome::Beach => i.beach,
            Biome::StonyPeaks => i.stony_peaks,
        }
    }

    /// A random source for chunk `cx cz` and purpose `salt`.
    fn rng(&self, cx: i32, cz: i32, salt: u64) -> u64 {
        let mut s = (self.seed as u64) ^ (cx as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (cz as i64 as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ salt.wrapping_mul(0x1656_67B1_9E37_79F9);
        splitmix(&mut s);
        s
    }

    /// Where the player starts: the nearest dry column to 0 0, and its top.
    pub fn spawn(&self) -> [i32; 3] {
        for r in 0..64 {
            for (x, z) in [(r * 8, 0), (0, r * 8), (-r * 8, 0), (0, -r * 8), (r * 8, r * 8), (-r * 8, -r * 8)] {
                let c = self.column(x, z);
                if c.top > SEA && c.top < 90 && c.biome != Biome::Beach {
                    return [x, c.top + 1, z];
                }
            }
        }
        [0, 100, 0]
    }

    /// Chunk `cx cz`: its blocks, biomes and the sky's light.
    /// The sections (by y / 16) a chunk's surface is in: its lowest column
    /// top's to its highest's and a tree's height over it, and the sea's.
    pub fn surface(&self, cx: i32, cz: i32) -> (i32, i32) {
        let tops: Vec<i32> = (0..25).map(|i| self.column(cx * 16 + (i % 5) * 4 - (i % 5) / 4, cz * 16 + (i / 5) * 4 - (i / 5) / 4).top).collect();
        let lo = tops.iter().copied().min().unwrap_or(SEA).min(SEA);
        let hi = tops.iter().copied().max().unwrap_or(SEA).max(SEA) + 9;
        (lo.div_euclid(16), hi.div_euclid(16))
    }

    pub fn chunk(&self, cx: i32, cz: i32) -> Chunk {
        self.chunk_with(cx, cz, None, &mut crate::structures::Placed::default())
    }

    /// The generator's biome index (into `BIOME_NAMES`) and top block of column x z.
    pub fn column_info(&self, x: i32, z: i32) -> (i32, usize) {
        let c = self.column(x, z);
        (c.top, c.biome as usize)
    }

    /// Chunk `cx cz` with vanilla's structures in it (`structures`), what
    /// they left besides blocks into `placed`.
    pub fn chunk_with(&self, cx: i32, cz: i32, mut structures: Option<&mut crate::structures::Structures>, placed: &mut crate::structures::Placed) -> Chunk {
        let b = &self.blocks;
        let mut clock = std::time::Instant::now();
        let mut chunk = Chunk::empty(cx, cz);
        let n = chunk.sections.len();
        let h = n as i32 * 16;
        // the columns, with a border of one (the light's edges)
        let cols: Vec<Column> = (0..20 * 20).map(|i| self.column(cx * 16 + (i % 20) as i32 - 2, cz * 16 + (i / 20) as i32 - 2)).collect();
        let col = |x: i32, z: i32| cols[((z + 2) * 20 + x + 2) as usize];
        stage(0, &mut clock);
        // 2 bytes a block, up to the highest a tree reaches here: no big
        // block of memory for the empty sky
        // the structures reaching in, and how high they build
        let refs = match structures.as_deref_mut() {
            Some(s) => s.references(self, cx, cz),
            None => (Vec::new(), None),
        };
        let cap = (cols.iter().map(|c| c.top).max().unwrap_or(SEA).max(SEA) + 12).max(refs.1.unwrap_or(MIN_Y)).min(MIN_Y + h - 1);
        let rows = cap - MIN_Y + 1;
        let mut cells = vec![b.air as u16; (rows * 256) as usize];
        let at = |x: i32, y: i32, z: i32| (((y.min(cap) - MIN_Y) * 256) + z * 16 + x) as usize;
        let max_top = (0..256).map(|i| col(i & 15, i >> 4).top).max().unwrap_or(SEA).max(SEA);
        // the caves' noise on a 4 x 8 x 4 grid, interpolated (as 1.8 samples
        // its density)
        let (gy0, gy1) = ((MIN_Y + 8) / 8, (max_top + 8) / 8 + 1);
        let gh = (gy1 - gy0 + 1) as usize;
        let mut grid = vec![0f32; 5 * 5 * gh];
        for gz in 0..5 {
            for gx in 0..5 {
                for gy in 0..gh {
                    let (x, y, z) = ((cx * 16 + gx * 4) as f32, ((gy0 + gy as i32) * 8) as f32, (cz * 16 + gz * 4) as f32);
                    grid[(gz as usize * 5 + gx as usize) * gh + gy] = self.caves.get3(x, y, z, 48.0, 22.0);
                }
            }
        }
        stage(1, &mut clock);
        // in whole numbers from here (1/4096s): the calculator has no FPU,
        // and this is read for every block under the ground
        let igrid: Vec<i32> = grid.iter().map(|v| (v * 4096.0) as i32).collect();
        drop(grid);
        // a column's noise at each grid height (bilinear in x and z, 1/64 steps)
        let column_cave = |x: i32, z: i32, out: &mut Vec<i32>| {
            let (gx, gz) = ((x >> 2) as usize, (z >> 2) as usize);
            let (tx, tz) = (x & 3, z & 3);
            out.clear();
            for gy in 0..gh {
                let g = |ix: usize, iz: usize| igrid[((gz + iz) * 5 + gx + ix) * gh + gy];
                let a = g(0, 0) * (4 - tx) + g(1, 0) * tx;
                let b = g(0, 1) * (4 - tx) + g(1, 1) * tx;
                out.push(a * (4 - tz) + b * tz);
            }
        };
        // open where the noise passes 0.42 (in the same 1/64-scaled units)
        const CAVE: i32 = (0.42 * 4096.0 * 16.0) as i32;
        let mut cc: Vec<i32> = Vec::with_capacity(gh);
        let mut rng = self.rng(cx, cz, 1);
        let mut rand = |n: u32| (splitmix(&mut rng) % u64::from(n.max(1))) as i32;
        for z in 0..16 {
            for x in 0..16 {
                let c = col(x, z);
                column_cave(x, z, &mut cc);
                // the noise at y: between the grid heights below and above, by eighths
                let cave = |y: i32| -> i32 {
                    let k = y - gy0 * 8;
                    let gy = ((k >> 3) as usize).min(gh - 2);
                    let ty = k - gy as i32 * 8;
                    (cc[gy] * (8 - ty) + cc[gy + 1] * ty) >> 3
                };
                let top = c.top;
                let (surface, under, depth) = match c.biome {
                    Biome::Desert => (b.sand, b.sandstone, 4),
                    Biome::Beach => (b.sand, b.sand, 3),
                    Biome::Ocean => (if top < SEA - 6 { b.gravel } else { b.sand }, b.gravel, 3),
                    Biome::StonyPeaks => (if top > 140 { b.snow_block } else { b.stone }, b.stone, 1),
                    Biome::SnowyPlains => (b.snowy_grass, b.dirt, 3),
                    _ => (b.grass, b.dirt, 3),
                };
                let bedrock = MIN_Y + rand(4);
                for y in MIN_Y..=top {
                    let mut s = if y <= bedrock {
                        b.bedrock
                    } else if y == top {
                        surface
                    } else if y > top - depth {
                        under
                    } else if y < 0 || (y < 8 && rand(8) > y) {
                        b.deepslate
                    } else {
                        b.stone
                    };
                    // caves: not through the sea floor, nor up into the ground under water
                    if y > bedrock + 1 && s != b.bedrock && !(top < SEA + 1 && y > top - 5) && cave(y) > CAVE {
                        s = b.air;
                    }
                    cells[at(x, y, z)] = s as u16;
                }
                // the sea, frozen where it is cold
                for y in top + 1..=SEA {
                    cells[at(x, y, z)] = (if y == SEA && c.biome == Biome::SnowyPlains { b.ice } else { b.water }) as u16;
                }
                if c.biome == Biome::SnowyPlains && top >= SEA && u32::from(cells[at(x, top, z)]) != b.air {
                    cells[at(x, top + 1, z)] = b.snow as u16;
                }
            }
        }
        stage(2, &mut clock);
        self.ores(cx, cz, &mut cells, &at);
        stage(3, &mut clock);
        // the land made to meet the rigid pieces of villages and outposts
        // (`Beardifier`'s `beard_thin`: filled up under them, cut away over
        // them, blended in around them)
        if !refs.0.is_empty() {
            let pieces = crate::structures::Structures::beards(&refs.0, cx, cz);
            if !pieces.is_empty() {
                self.beard(cx, cz, &pieces, &mut cells, &at, cap, &col);
            }
        }
        // the structures (vanilla's steps come before the trees and plants)
        if let Some(s) = structures.as_deref_mut()
            && !refs.0.is_empty()
        {
            s.place(self, cx, cz, &refs.0, &mut cells, cap, placed);
            placed.top = refs.1;
        }
        // trees, cacti and plants: this chunk's and its neighbours' (a tree
        // reaches over its chunk's edge)
        for dz in -1..=1 {
            for dx in -1..=1 {
                self.plants(cx + dx, cz + dz, cx, cz, &mut cells, &at);
            }
        }
        stage(4, &mut clock);
        // into sections, with the biome of each column
        for s in 0..n {
            let y0 = MIN_Y + s as i32 * 16;
            let mut buf = [0u32; 4096];
            let mut any = false;
            for (i, v) in buf.iter_mut().enumerate() {
                let (x, y, z) = ((i & 15) as i32, (i >> 8) as i32, ((i >> 4) & 15) as i32);
                *v = if y0 + y > cap { b.air } else { u32::from(cells[at(x, y0 + y, z)]) };
                any |= *v != b.air;
            }
            let sec = Arc::make_mut(&mut chunk.sections[s]);
            if any {
                sec.blocks = Section::from_blocks(&buf);
            }
            let biomes: Vec<u32> = (0..64)
                .map(|i| {
                    let (qx, qz) = (i & 3, (i >> 2) & 3);
                    u32::from(self.biome_id(col(qx * 4 + 2, qz * 4 + 2).biome))
                })
                .collect();
            sec.biomes = PalettedContainer::from_values(BIOME_STRATEGY, &biomes);
        }
        stage(5, &mut clock);
        let lights = self.light(&cells, &cols, rows, h);
        crate::scene::set_lighting(&mut chunk, lights);
        chunk.lit = true;
        stage(6, &mut clock);
        chunk
    }

    /// Ore veins: per ore a number of tries, each a small blob in stone or deepslate.
    fn ores(&self, cx: i32, cz: i32, cells: &mut [u16], at: &dyn Fn(i32, i32, i32) -> usize) {
        let b = &self.blocks;
        let mut rng = self.rng(cx, cz, 2);
        let mut rand = |n: i32| (splitmix(&mut rng) % n.max(1) as u64) as i32;
        // (ore, its deepslate one, tries, lowest y, highest y, size)
        let kinds = [
            (b.coal, b.deep_coal, 18, 0, 128, 10),
            (b.iron, b.deep_iron, 12, -24, 72, 7),
            (b.copper, b.copper, 8, 0, 96, 8),
            (b.gold, b.deep_gold, 4, -64, 32, 6),
            (b.redstone, b.deep_redstone, 5, -64, 16, 6),
            (b.lapis, b.deep_lapis, 2, -32, 32, 5),
            (b.diamond, b.deep_diamond, 2, -64, 16, 4),
        ];
        for (ore, deep, tries, lo, hi, size) in kinds {
            for _ in 0..tries {
                let (mut x, mut y, mut z) = (rand(16), lo + rand(hi - lo), rand(16));
                for _ in 0..size {
                    if (0..16).contains(&x) && (0..16).contains(&z) && y > MIN_Y + 4 && at(x, y, z) < cells.len() && y <= (cells.len() / 256) as i32 + MIN_Y - 1 {
                        let i = at(x, y, z);
                        if u32::from(cells[i]) == b.stone {
                            cells[i] = ore as u16;
                        } else if u32::from(cells[i]) == b.deepslate {
                            cells[i] = deep as u16;
                        }
                    }
                    match rand(6) {
                        0 => x += 1,
                        1 => x -= 1,
                        2 => y += 1,
                        3 => y -= 1,
                        4 => z += 1,
                        _ => z -= 1,
                    }
                }
            }
        }
    }

    /// The trees and plants chunk `px pz` grows, written into chunk `cx cz`'s cells.
    fn plants(&self, px: i32, pz: i32, cx: i32, cz: i32, cells: &mut [u16], at: &dyn Fn(i32, i32, i32) -> usize) {
        let b = &self.blocks;
        let mut rng = self.rng(px, pz, 3);
        let mut rand = |n: i32| (splitmix(&mut rng) % n.max(1) as u64) as i32;
        // a block at world x y z, if it is in chunk cx cz and `cond` holds
        let mut put = |cells: &mut [u16], x: i32, y: i32, z: i32, s: u32, over_air_only: bool| {
            let (lx, lz) = (x - cx * 16, z - cz * 16);
            // (above the cells: the sky, nothing grows that high)
            if !(0..16).contains(&lx) || !(0..16).contains(&lz) || y < MIN_Y || y > (cells.len() / 256) as i32 + MIN_Y - 1 {
                return;
            }
            let i = at(lx, y, lz);
            if !over_air_only || u32::from(cells[i]) == b.air {
                cells[i] = s as u16;
            }
        };
        let centre = self.column(px * 16 + 8, pz * 16 + 8).biome;
        let (trees, plants) = match centre {
            Biome::Forest | Biome::BirchForest => (6, 6),
            Biome::Taiga => (5, 3),
            Biome::Plains => (if rand(3) == 0 { 1 } else { 0 }, 10),
            Biome::Desert => (0, 3),
            Biome::SnowyPlains => (if rand(2) == 0 { 1 } else { 0 }, 0),
            _ => (0, 0),
        };
        for _ in 0..trees {
            let (x, z) = (px * 16 + rand(16), pz * 16 + rand(16));
            let c = self.column(x, z);
            if c.top <= SEA || matches!(c.biome, Biome::Desert | Biome::Beach | Biome::Ocean | Biome::StonyPeaks) {
                continue;
            }
            let base = c.top + 1;
            if !self.ground_kept(x, c.top, z, cx, cz, cells, at) {
                continue;
            }
            let spruce = matches!(c.biome, Biome::Taiga | Biome::SnowyPlains);
            let birch = c.biome == Biome::BirchForest || (c.biome == Biome::Forest && rand(5) == 0);
            let (log, leaves) = if spruce {
                (b.spruce_log, b.spruce_leaves)
            } else if birch {
                (b.birch_log, b.birch_leaves)
            } else {
                (b.oak_log, b.oak_leaves)
            };
            let height = if spruce { 6 + rand(3) } else if birch { 5 + rand(2) } else { 4 + rand(3) };
            if spruce {
                // a cone of rings, narrowing to the top
                let mut r: i32 = 2;
                for y in (base + 2..=base + height).rev() {
                    let rr: i32 = if y >= base + height - 1 { 1 } else { r };
                    for dz in -rr..=rr {
                        for dx in -rr..=rr {
                            if dx.abs() + dz.abs() <= rr + 1 && !(dx == 0 && dz == 0 && y < base + height) {
                                put(cells, x + dx, y, z + dz, leaves, true);
                            }
                        }
                    }
                    r = if r == 2 { 1 } else { 2 };
                }
                put(cells, x, base + height + 1, z, leaves, true);
            } else {
                // two wide layers and two narrow ones (`TreeFeature`'s blob foliage)
                for y in base + height - 3..=base + height {
                    let k = y - (base + height);
                    let r: i32 = if k >= -1 { 1 } else { 2 };
                    for dz in -r..=r {
                        for dx in -r..=r {
                            let corner = dx.abs() == r && dz.abs() == r;
                            if corner && (k == 0 || rand(2) == 0) {
                                continue;
                            }
                            put(cells, x + dx, y, z + dz, leaves, true);
                        }
                    }
                }
            }
            for y in base..base + height {
                put(cells, x, y, z, log, false);
            }
            put(cells, x, base - 1, z, b.dirt, false);
        }
        for _ in 0..plants {
            let (x, z) = (px * 16 + rand(16), pz * 16 + rand(16));
            let c = self.column(x, z);
            if c.top <= SEA {
                continue;
            }
            let y = c.top + 1;
            if !self.ground_kept(x, c.top, z, cx, cz, cells, at) {
                continue;
            }
            match c.biome {
                Biome::Desert => {
                    if rand(3) == 0 {
                        for k in 0..1 + rand(3) {
                            put(cells, x, y + k, z, b.cactus, true);
                        }
                    } else {
                        put(cells, x, y, z, b.dead_bush, true);
                    }
                }
                Biome::Plains | Biome::Forest | Biome::BirchForest | Biome::Taiga => {
                    let s = match rand(12) {
                        0 => b.dandelion,
                        1 => b.poppy,
                        _ => b.short_grass,
                    };
                    put(cells, x, y, z, s, true);
                }
                _ => {}
            }
        }
    }

    /// The land of chunk `cx cz` raised or cut to the ground of `pieces`
    /// (footprint, ground y): flat under a piece, blended over `BEARD`
    /// blocks to the land's own height around it.
    #[allow(clippy::too_many_arguments)]
    fn beard(&self, cx: i32, cz: i32, pieces: &[([i32; 4], i32)], cells: &mut [u16], at: &dyn Fn(i32, i32, i32) -> usize, cap: i32, col: &dyn Fn(i32, i32) -> Column) {
        let b = &self.blocks;
        let reach = crate::structures::BEARD;
        for lz in 0..16 {
            for lx in 0..16 {
                let (x, z) = (cx * 16 + lx, cz * 16 + lz);
                let c = col(lx, lz);
                // the nearest piece: its ground, how far
                let mut best: Option<(i32, i32)> = None;
                for &([x0, z0, x1, z1], ground) in pieces {
                    let dx = (x0 - x).max(x - x1).max(0);
                    let dz = (z0 - z).max(z - z1).max(0);
                    let d = dx.max(dz);
                    if d <= reach && best.is_none_or(|(bd, _)| d < bd) {
                        best = Some((d, ground));
                    }
                }
                let Some((d, ground)) = best else { continue };
                let top = c.top;
                // smoothstep from the piece's ground to the land's height
                let t = d as f32 / (reach + 1) as f32;
                let k = t * t * (3.0 - 2.0 * t);
                let target = (ground as f32 + (top - ground) as f32 * k).round() as i32;
                let target = target.clamp(MIN_Y + 5, cap - 1);
                if target == top {
                    continue;
                }
                let (surface, under) = match c.biome {
                    Biome::Desert | Biome::Beach => (b.sand, b.sandstone),
                    Biome::SnowyPlains => (b.snowy_grass, b.dirt),
                    Biome::StonyPeaks => (b.stone, b.stone),
                    _ => (b.grass, b.dirt),
                };
                if target > top {
                    for y in top.max(MIN_Y)..target {
                        cells[at(lx, y, lz)] = under as u16;
                    }
                } else {
                    for y in target + 1..=top.min(cap) {
                        cells[at(lx, y, lz)] = b.air as u16;
                    }
                    // (the snow on it with it)
                    if top + 1 <= cap {
                        cells[at(lx, top + 1, lz)] = b.air as u16;
                    }
                }
                cells[at(lx, target, lz)] = surface as u16;
                // water over a raised floor is gone; over a cut one, the sea stays where it was
                for y in target + 1..=SEA.min(cap) {
                    if u32::from(cells[at(lx, y, lz)]) == b.water || u32::from(cells[at(lx, y, lz)]) == b.ice {
                        cells[at(lx, y, lz)] = b.air as u16;
                    }
                }
            }
        }
    }

    /// Whether column x z (if in chunk `cx cz`) still has the terrain's
    /// ground at `top` with air over it: no tree or plant on a structure.
    fn ground_kept(&self, x: i32, top: i32, z: i32, cx: i32, cz: i32, cells: &[u16], at: &dyn Fn(i32, i32, i32) -> usize) -> bool {
        let b = &self.blocks;
        let (lx, lz) = (x - cx * 16, z - cz * 16);
        if !(0..16).contains(&lx) || !(0..16).contains(&lz) {
            return true;
        }
        let rows = (cells.len() / 256) as i32;
        if top + 1 - MIN_Y >= rows {
            return true;
        }
        let ground = u32::from(cells[at(lx, top, lz)]);
        let over = u32::from(cells[at(lx, top + 1, lz)]);
        (over == b.air || over == b.snow) && (ground == b.grass || ground == b.snowy_grass || ground == b.sand || ground == b.dirt)
    }

    /// How much a block lets the light through: 15 none, 0 all of it.
    fn dampening(&self, s: u32) -> u8 {
        let b = &self.blocks;
        if s == b.air || s == b.short_grass || s == b.dandelion || s == b.poppy || s == b.dead_bush || s == b.snow || s == b.cactus {
            0
        } else if s == b.water || s == b.ice || s == b.oak_leaves || s == b.birch_leaves || s == b.spruce_leaves {
            1
        } else {
            15
        }
    }

    /// The sky's light (`sky << 4`, no block light): straight down the open
    /// columns, then spread sideways and down in sweeps (NumBlocks'
    /// `light_box`) between the lowest open column's top less 15 and the
    /// highest; every section above is lit full, every one below is dark.
    fn light(&self, cells: &[u16], cols: &[Column], rows: i32, h: i32) -> Vec<Light> {
        let n = (h / 16) as usize;
        let damp: Vec<u8> = cells.iter().map(|&s| self.dampening(u32::from(s))).collect();
        let h = rows;
        // the highest y that stops light, per column of the chunk
        let at = |x: i32, y: i32, z: i32| ((y * 256) + z * 16 + x) as usize;
        let mut tops = [0i32; 256];
        for i in 0..256 {
            let (x, z) = (i as i32 & 15, i as i32 >> 4);
            tops[i] = (0..h).rev().find(|&y| damp[at(x, y, z)] != 0).unwrap_or(-1);
        }
        let hi = *tops.iter().max().unwrap();
        let lo = (*tops.iter().min().unwrap() - 15).max(0);
        // the box lit: rows lo..=hi (local y)
        let rows = (hi - lo + 1).max(1) as usize;
        let mut sky = vec![0u8; rows * 256];
        let li = |x: i32, y: i32, z: i32| ((y - lo) as usize * 256) + (z * 16 + x) as usize;
        for i in 0..256 {
            let (x, z) = (i as i32 & 15, i as i32 >> 4);
            let mut level = 15i32;
            for y in (lo..=hi).rev() {
                level -= i32::from(damp[at(x, y, z)]);
                sky[li(x, y, z)] = level.max(0) as u8;
            }
        }
        // twice over, both ways (the neighbours' open columns light the
        // chunk's edges: their tops, without trees, near enough)
        for _ in 0..2 {
            for dir in [1i32, -1] {
                let ys: Vec<i32> = if dir > 0 { (lo..=hi).collect() } else { (lo..=hi).rev().collect() };
                for &y in &ys {
                    for zz in 0..16 {
                        let z = if dir > 0 { zz } else { 15 - zz };
                        for xx in 0..16 {
                            let x = if dir > 0 { xx } else { 15 - xx };
                            let d = damp[at(x, y, z)];
                            if d >= 15 {
                                continue;
                            }
                            let cur = sky[li(x, y, z)];
                            if cur >= 14 {
                                continue;
                            }
                            let mut best = 0u8;
                            for (dx, dy, dz) in [(1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1), (0, 1, 0), (0, -1, 0)] {
                                let (nx, ny, nz) = (x + dx, y + dy, z + dz);
                                let v = if ny > hi {
                                    15
                                } else if ny < lo {
                                    0
                                } else if !(0..16).contains(&nx) || !(0..16).contains(&nz) {
                                    // past the edge: the neighbour's column, open above its top
                                    let c = cols[((nz + 2) * 20 + nx + 2) as usize];
                                    if ny + MIN_Y > c.top.max(SEA) { 15 } else { 0 }
                                } else {
                                    sky[li(nx, ny, nz)]
                                };
                                best = best.max(v);
                            }
                            let lit = best.saturating_sub(d.max(1));
                            if lit > cur {
                                sky[li(x, y, z)] = lit;
                            }
                        }
                    }
                }
            }
        }
        // into the sections
        (0..n)
            .map(|s| {
                let (y0, y1) = (s as i32 * 16, s as i32 * 16 + 15);
                if y0 > hi {
                    return Light::Uniform(0xF0);
                }
                if y1 < lo {
                    return Light::Uniform(0);
                }
                let mut a = Box::new([0u8; 4096]);
                for (i, v) in a.iter_mut().enumerate() {
                    let (x, y, z) = ((i & 15) as i32, y0 + (i >> 8) as i32, ((i >> 4) & 15) as i32);
                    let l = if y > hi { 15 } else if y < lo { 0 } else { sky[li(x, y, z)] };
                    *v = l << 4;
                }
                Light::Full(a)
            })
            .collect()
    }
}

/// An endless world while it is played: its generator, the sections meshed
/// so far, how many chunks around the player are shown (`radius`; one more
/// ring is made, for the faces and light at the edge) and its biomes' names.
pub struct Endless {
    pub generator: Generator,
    pub meshed: std::collections::HashSet<[i32; 3]>,
    /// each made chunk's surface sections (`Generator::surface`): meshed
    /// whatever the player's height, so hills and the land below show
    pub surface: std::collections::HashMap<(i32, i32), (i32, i32)>,
    pub radius: i32,
    pub names: std::collections::HashMap<u16, String>,
    /// the Nether's generator, when this is the Nether (nether.rs)
    pub nether: Option<crate::nether::NetherGen>,
    /// the End's generator, when this is the End (end.rs)
    pub end: Option<crate::end::EndGen>,
    /// vanilla's structures (structures.rs), None when their data is missing
    pub structures: Option<crate::structures::Structures>,
    /// what the structures of chunks just made left, for `Interact`
    pub placed: Vec<((i32, i32), crate::structures::Placed)>,
    /// multiplayer: the chunks come from the server (net.rs), not the generator
    pub net: Option<crate::net::NetWorld>,
}
/// Sections meshed above and below the player's: the blocks around them,
/// not the whole column (caves far below are not drawn, nor kept).
pub const ABOVE_BELOW: i32 = 2;
