//! The End's land, made as the player goes, chunk by chunk.
//!
//! Its terrain is Horizon's own generator's, exactly (`generate_proto` of
//! the `minecraft:the_end` dimension: the End islands' density and its
//! biomes): the End a seed has in vanilla. Its data is the worldgen bundle
//! cut to the End (`worldgen-end/`, tools/dim_trim.py; ~850 KB loaded).
//!
//! On it, what vanilla puts on the main island: the ten obsidian spikes of
//! the seed (`EndSpikeFeature`: their heights and radii, the guarded ones'
//! iron bar cages, the bedrock and the crystal on each top) and the exit
//! portal's podium (`EndPodiumFeature`, inactive until the dragon dies) at
//! 0 0 on the island's top there.
//!
//! A chunk made once is kept in the world's `DIM1/end.tns`, as the Nether's.
//! The End is always bright (`EndEffects.forceBrightLightmap`): no light
//! is made for it.
use crate::scene::Error;
use crate::store::{self, Store};
use horizon_core::paletted::PalettedContainer;
use horizon_render_core::chunk::{BIOME_STRATEGY, Chunk, Light, Section};
use horizon_world::registry::BlockRegistry;
use horizon_world::worldgen::generator::{GeneratorData, GeneratorWorker, OverworldGenerator};
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

/// The End's folder in a world's save (vanilla's name).
pub const DIR: &str = "DIM1";
/// The worldgen bundle cut to the End, in the data folder.
pub const WORLDGEN: &str = "worldgen-end";
/// The made chunks, in the End's folder.
pub const CHUNKS: &str = "end.tns";
/// The End's build height (`dimension_type/the_end`: 0..256).
const HEIGHT: i32 = 256;
/// The render chunk's section holding y 0 (the overworld layout, from -64).
const FIRST: usize = 4;
const SECTIONS: usize = 16;
/// `ServerLevel.END_SPAWN_POINT`: the obsidian platform the player arrives on.
pub const SPAWN: [i32; 3] = [100, 50, 0];

/// A chunk's blocks (y 0..256, `y << 8 | z << 4 | x`), a section a piece.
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

#[derive(Clone, Copy)]
struct Blocks {
    air: u16,
    end_stone: u16,
    obsidian: u16,
    bedrock: u16,
    /// iron bars by their sides (north, south, west, east as bits 0..3)
    bars: [u16; 16],
    /// the podium's wall torches, facing north, east, south, west
    torches: [u16; 4],
}

pub struct EndGen {
    worker: GeneratorWorker,
    _generator: OverworldGenerator,
    render_ids: Vec<u16>,
    store: Store,
    b: Blocks,
    spikes: Vec<horizon_world::worldgen::end_spike::EndSpike>,
    /// the podium's y (`getHeightmapPos` at 0 0), found when first needed
    podium_y: Option<i32>,
    /// the crystals of the spikes in chunks just made, for the game to place
    pub crystals: Vec<[f64; 3]>,
    pub names: std::collections::HashMap<u16, String>,
    seed: i64,
}

impl EndGen {
    pub fn open(root: &Path, dim: &Path, seed: i64, registry: &'static BlockRegistry) -> Result<Self, Error> {
        horizon_world::worldgen::generator::NSPIRE_CACHE_LIMIT.store(32, std::sync::atomic::Ordering::Relaxed);
        let data = GeneratorData::load_terrain(&root.join(WORLDGEN), registry)?;
        let names: Vec<String> = data.biome_names().iter().map(|n| n.to_string()).collect();
        let biomes = horizon_render_core::biome::Biomes::load(root)?;
        let render_ids: Vec<u16> = names.iter().map(|n| biomes.id(n)).collect();
        drop(biomes);
        let generator = OverworldGenerator::for_world(data, seed, "minecraft:normal", "minecraft:the_end", false)?;
        let worker = generator.worker();
        let _ = std::fs::create_dir_all(dim);
        let path = dim.join(CHUNKS);
        let store = if store::is_store(&path) { Store::open(&path)? } else { Store::create(&path, [0, 0], names.clone())? };
        let s = |n: &str| -> Result<u16, Error> { registry.default_state(&format!("minecraft:{n}")).map(|s| s.0 as u16).ok_or_else(|| format!("no {n}").into()) };
        let with = |base: &str, props: &[(&str, &str)]| -> Result<u16, Error> {
            let id = registry.default_state(&format!("minecraft:{base}")).ok_or_else(|| format!("no {base}"))?;
            let mut st = registry.state(id).cloned().ok_or("no state")?;
            for (k, v) in props {
                st.properties.insert((*k).into(), (*v).into());
            }
            registry.id(&st).map(|i| i.0 as u16).ok_or_else(|| format!("no {base} state").into())
        };
        let tf = |b: bool| if b { "true" } else { "false" };
        let mut bars = [0u16; 16];
        for (k, bar) in bars.iter_mut().enumerate() {
            *bar = with("iron_bars", &[("north", tf(k & 1 != 0)), ("south", tf(k & 2 != 0)), ("west", tf(k & 4 != 0)), ("east", tf(k & 8 != 0))])?;
        }
        let torches = [with("wall_torch", &[("facing", "north")])?, with("wall_torch", &[("facing", "east")])?, with("wall_torch", &[("facing", "south")])?, with("wall_torch", &[("facing", "west")])?];
        let b = Blocks { air: s("air")?, end_stone: s("end_stone")?, obsidian: s("obsidian")?, bedrock: s("bedrock")?, bars, torches };
        let names_by_id = render_ids.iter().zip(&names).map(|(&id, n)| (id, n.clone())).collect();
        Ok(Self {
            worker,
            _generator: generator,
            render_ids,
            store,
            b,
            spikes: horizon_world::worldgen::end_spike::spikes_for_seed(seed),
            podium_y: None,
            crystals: Vec::new(),
            names: names_by_id,
            seed,
        })
    }

    /// The spikes of the world (`EndSpikeFeature.getSpikesForLevel`).
    pub fn spikes(&self) -> &[horizon_world::worldgen::end_spike::EndSpike] {
        &self.spikes
    }

    /// Chunk `cx cz`: read when made before, else made and kept.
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
        // forceBrightLightmap: the light doesn't matter (brightness_table)
        crate::scene::set_lighting(&mut chunk, (0..n).map(|_| Light::Uniform(0)).collect());
        chunk.lit = true;
        Ok(chunk)
    }

    /// The sections always meshed: the islands' (y 32..112, the spikes').
    pub fn surface(&self) -> (i32, i32) {
        (2, 6)
    }

    fn read(&self, cx: i32, cz: i32) -> Result<Option<(Cells, Vec<u16>)>, Error> {
        let Some(mut r) = self.store.reader(cx, cz)? else { return Ok(None) };
        let mut cells = Cells::new(0);
        let mut quarts = vec![0u16; SECTIONS * 64];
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

    /// Horizon's terrain of chunk `cx cz` (cells, render biome ids).
    fn terrain(&mut self, cx: i32, cz: i32) -> Result<(Cells, Vec<u16>), Error> {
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
        for qy in 0..SECTIONS as i32 * 4 {
            for qz in 0..4 {
                for qx in 0..4 {
                    let id = proto.biome_id_at(qx * 4, qy * 4, qz * 4).0 as usize;
                    quarts[(qy * 16 + qz * 4 + qx) as usize] = self.render_ids.get(id).copied().unwrap_or(0);
                }
            }
        }
        Ok((cells, quarts))
    }

    /// The podium's y: above the terrain's top at 0 0 (the island's, as
    /// `EndDragonFight.spawnExitPortal` finds it with the heightmap).
    pub fn podium_y(&mut self) -> i32 {
        if let Some(y) = self.podium_y {
            return y;
        }
        let y = match self.terrain(0, 0) {
            Ok((cells, _)) => (0..HEIGHT).rev().find(|&y| cells[(y * 256) as usize] != self.b.air).map_or(64, |y| y + 1),
            Err(_) => 64,
        };
        self.podium_y = Some(y);
        y
    }

    /// Terrain, then the main island's spikes and podium.
    fn make(&mut self, cx: i32, cz: i32) -> Result<(Cells, Vec<u16>), Error> {
        let (mut cells, quarts) = self.terrain(cx, cz)?;
        let b = self.b;
        let (x0, z0) = (cx * 16, cz * 16);
        let mut put = |cells: &mut Cells, x: i32, y: i32, z: i32, v: u16| {
            let (lx, lz) = (x - x0, z - z0);
            if (0..16).contains(&lx) && (0..16).contains(&lz) && (0..HEIGHT).contains(&y) {
                cells[(y * 256 + lz * 16 + lx) as usize] = v;
            }
        };
        // EndSpikeFeature.placeSpike: the obsidian column (and air above 65
        // around it), the guarded ones' cage, the bedrock under the crystal
        let mut random = horizon_core::random::LegacyRandom::new(self.seed ^ ((i64::from(cx) << 32) | i64::from(cz as u32)));
        for spike in self.spikes.clone() {
            let r = spike.radius;
            let (sx, sz) = (spike.center_x, spike.center_z);
            if sx + r + 2 < x0 || sx - r - 2 > x0 + 15 || sz + r + 2 < z0 || sz - r - 2 > z0 + 15 {
                continue;
            }
            for z in sz - r..=sz + r {
                for x in sx - r..=sx + r {
                    let (dx, dz) = (f64::from(x - sx), f64::from(z - sz));
                    for y in 0..=spike.height + 10 {
                        if dx * dx + dz * dz <= f64::from(r * r + 1) && y < spike.height {
                            put(&mut cells, x, y, z, b.obsidian);
                        } else if y > 65 {
                            put(&mut cells, x, y, z, b.air);
                        }
                    }
                }
            }
            if spike.guarded {
                for dx in -2i32..=2 {
                    for dz in -2i32..=2 {
                        for dy in 0..=3 {
                            let (x_side, z_side, top) = (dx.abs() == 2, dz.abs() == 2, dy == 3);
                            if x_side || z_side || top {
                                let x_edge = dx == -2 || dx == 2 || top;
                                let z_edge = dz == -2 || dz == 2 || top;
                                let k = usize::from(x_edge && dz != -2) | usize::from(x_edge && dz != 2) << 1 | usize::from(z_edge && dx != -2) << 2 | usize::from(z_edge && dx != 2) << 3;
                                put(&mut cells, sx + dx, spike.height + dy, sz + dz, b.bars[k]);
                            }
                        }
                    }
                }
            }
            // the crystal (an entity: the game places it) over bedrock
            if sx >> 4 == cx && sz >> 4 == cz {
                use horizon_core::random::RandomSource;
                let _yaw = random.next_float() * 360.0;
                put(&mut cells, sx, spike.height, sz, b.bedrock);
                self.crystals.push([f64::from(sx) + 0.5, f64::from(spike.height + 1), f64::from(sz) + 0.5]);
            }
        }
        // EndPodiumFeature (inactive): bedrock bowl over end stone, the
        // pillar with its four torches
        if (-1..=0).contains(&cx) && (-1..=0).contains(&cz) {
            let oy = self.podium_y();
            let b = self.b;
            let mut put = |x: i32, y: i32, z: i32, v: u16| {
                let (lx, lz) = (x - x0, z - z0);
                if (0..16).contains(&lx) && (0..16).contains(&lz) && (0..HEIGHT).contains(&y) {
                    cells[(y * 256 + lz * 16 + lx) as usize] = v;
                }
            };
            for x in -4..=4 {
                for z in -4..=4 {
                    for y in oy - 1..=oy + 32 {
                        let (dx, dy, dz) = (f64::from(x), f64::from(y - oy), f64::from(z));
                        let d = dx * dx + dy * dy + dz * dz;
                        let inner = d < 2.5 * 2.5;
                        if !inner && d >= 3.5 * 3.5 {
                            continue;
                        }
                        let v = if y < oy {
                            if inner { b.bedrock } else { b.end_stone }
                        } else if y > oy || inner {
                            b.air
                        } else {
                            b.bedrock
                        };
                        put(x, y, z, v);
                    }
                }
            }
            for y in 0..4 {
                put(0, oy + y, 0, b.bedrock);
            }
            for (k, (dx, dz)) in [(0, -1), (1, 0), (0, 1), (-1, 0)].into_iter().enumerate() {
                put(dx, oy + 2, dz, b.torches[k]);
            }
        }
        Ok((cells, quarts))
    }
}
