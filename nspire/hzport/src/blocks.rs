//! Breaking and placing blocks. Horizon's mesher made every section when
//! the world loaded; its tables don't stay in the calculator's memory, so
//! for an edit the PC has already run Horizon's mesher once per block state
//! on a lone block (`make`, into `nspire-blocks.pack`). An edit then takes
//! out of the section meshes only the quads of the changed block and its six
//! neighbours and puts those blocks' Horizon quads back, faces against an
//! opaque full neighbour left out. Every other block keeps the mesh Horizon
//! made for it.
use crate::scene::{Error, OPAQUE, SectionMesh, V, layer_byte};
use horizon_render_core::world::World;
use horizon_world::registry::BlockStateId;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub const BLOCKS_PACK: &str = "nspire-blocks.pack";
const MAGIC: &[u8; 8] = b"HZBLK008";
const HEAD: usize = 56;
/// quad lists compressed together
const GROUP: usize = 64;
/// flags per state
pub const OCCLUDES: u8 = 1;
pub const TARGET: u8 = 2;
pub const FLUID: u8 = 4;
/// cull directions: -x +x -y +y -z +z, 6 = never culled
const DIRS: [[i32; 3]; 6] = [[-1, 0, 0], [1, 0, 0], [0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1]];

/// One quad of a lone block's Horizon mesh.
#[derive(Clone, Copy)]
struct Quad {
    /// block-relative, 1/1024 block; uv as `V`'s
    p: [[i16; 3]; 4],
    uv: [[u16; 2]; 4],
    layer: u16,
    /// Horizon's vertex colour before light (tint, shade)
    rgb: [u8; 3],
    cull: u8,
    translucent: bool,
    /// the biome tint Horizon multiplied in: 0 none, 1 grass, 2 foliage, 3 water, 4 dry foliage
    tint: u8,
}

/// A biome's tints as Horizon's `BiomeInfo` has them: grass (before its
/// modifier: 0 none, 1 dark forest, 2 swamp), foliage, dry foliage, water.
#[derive(Clone, Copy, Debug)]
pub struct Colours {
    pub grass: u32,
    pub modifier: u8,
    pub foliage: u32,
    pub dry: u32,
    pub water: u32,
}
/// The world's biomes' tints by the render side's id, and plains' id
/// (scene.rs `Scene::tints`).
#[derive(Clone, Default)]
pub struct Tints {
    pub of: HashMap<u16, Colours>,
    pub plains: Option<u16>,
}
const QUAD_BYTES: usize = 4 * 10 + 2 + 3 + 1 + 1;

impl Quad {
    fn write(&self, out: &mut Vec<u8>) {
        for i in 0..4 {
            self.p[i].iter().for_each(|v| out.extend(v.to_le_bytes()));
            self.uv[i].iter().for_each(|v| out.extend(v.to_le_bytes()));
        }
        out.extend(self.layer.to_le_bytes());
        out.extend(self.rgb);
        out.push(self.cull | self.tint << 4);
        out.push(self.translucent as u8);
    }
    fn read(b: &[u8]) -> Self {
        let i16_ = |o: usize| i16::from_le_bytes([b[o], b[o + 1]]);
        let u16_ = |o: usize| u16::from_le_bytes([b[o], b[o + 1]]);
        let mut q = Quad { p: [[0; 3]; 4], uv: [[0; 2]; 4], layer: 0, rgb: [0; 3], cull: 6, translucent: false, tint: 0 };
        for i in 0..4 {
            let o = i * 10;
            q.p[i] = [i16_(o), i16_(o + 2), i16_(o + 4)];
            q.uv[i] = [u16_(o + 6), u16_(o + 8)];
        }
        q.layer = u16_(40);
        q.rgb = [b[42], b[43], b[44]];
        q.cull = b[45] & 15;
        q.tint = b[45] >> 4;
        q.translucent = b[46] != 0;
        q
    }
}

/// The lone-block meshes and per-state facts the calculator edits with.
pub struct BlockModels {
    file: std::fs::File,
    /// per state: its quad list (u32::MAX: none)
    list_of: Vec<u32>,
    pub flags: Vec<u8>,
    /// per state: hardness x 10 (255: unbreakable)
    pub hardness: Vec<u8>,
    /// per group of lists: offset in the file
    offsets: Vec<u32>,
    cache: HashMap<u32, Vec<Quad>>,
    /// the last group read, inflated
    group: Option<(usize, Vec<u8>)>,
    /// plains' grass, foliage, water and dry foliage: the tints the lone blocks were meshed with
    plains: [u32; 4],
    /// the world's biomes' tints (scene.rs `Scene::tints`)
    pub tints: Tints,
    /// `Biome.BIOME_INFO_NOISE`: a swamp's two grass colours
    info_noise: horizon_core::noise::SimplexNoise,
    /// the atlas layers of `block/destroy_stage_0..9` (u16::MAX: missing)
    pub destroy: [u16; 10],
    /// where the per-state outline shapes start in the file
    shapes_at: u32,
    /// outline shapes read so far, by state
    shapes: HashMap<u32, std::rc::Rc<Shape>>,
    /// blast resistance (`getExplosionResistance`): the distinct values, and which a state has
    resistances: Vec<f32>,
    resistance_of: Vec<u8>,
    /// the particle sprites' names (`getParticleMaterial`), and where each
    /// state's index into them (u16, u16::MAX: none) is in the file
    particle_names: Vec<String>,
    particle_at: u64,
    /// the light tables and what a face's light reads (`lighting.rs`)
    pub lighting: crate::lighting::Lighting,
    /// the state a face beside a chunk not made yet is culled against (the
    /// Nether: netherrack; None: air, the face shows)
    pub outside: Option<u32>,
    /// the blocks changed since the game last took them (`Interact`'s tick)
    pub changed: Vec<[i32; 3]>,
}

/// A state's outline shape (`BlockState.getShape`), block space: boxes
/// (min x, y, z, max x, y, z) and the edges the selection box draws.
pub struct Shape {
    pub boxes: Vec<[f64; 6]>,
    pub edges: Vec<[f64; 6]>,
}

impl BlockModels {
    pub fn load(root: &Path) -> Result<Self, Error> {
        let mut file = std::fs::File::open(root.join(BLOCKS_PACK))?;
        let mut head = [0u8; HEAD];
        file.read_exact(&mut head)?;
        if &head[..8] != MAGIC {
            return Err("not a Horizon blocks pack".into());
        }
        let states = u32::from_le_bytes(head[8..12].try_into().unwrap()) as usize;
        let mut table = vec![0u8; states * 6 + 4];
        file.read_exact(&mut table)?;
        let list_of = (0..states).map(|i| u32::from_le_bytes(table[i * 4..i * 4 + 4].try_into().unwrap())).collect();
        let flags = table[states * 4..states * 5].to_vec();
        let hardness = table[states * 5..states * 6].to_vec();
        let groups = u32::from_le_bytes(table[states * 6..].try_into().unwrap()) as usize;
        let mut at = vec![0u8; groups * 4];
        file.read_exact(&mut at)?;
        let offsets = at.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect();
        let plains = [0, 1, 2, 3].map(|i| u32::from_le_bytes(head[16 + i * 4..20 + i * 4].try_into().unwrap()));
        let destroy = std::array::from_fn(|i| u16::from_le_bytes([head[32 + i * 2], head[33 + i * 2]]));
        let shapes_at = u32::from_le_bytes(head[52..56].try_into().unwrap());
        // the blast resistances and the particle sprites, at the offsets the file ends with
        let mut b8 = [0u8; 8];
        file.seek(SeekFrom::End(-8))?;
        file.read_exact(&mut b8)?;
        let (resist_at, names_at) = (u32::from_le_bytes(b8[..4].try_into().unwrap()), u32::from_le_bytes(b8[4..].try_into().unwrap()));
        let mut b4 = [0u8; 4];
        file.seek(SeekFrom::Start(u64::from(resist_at)))?;
        let mut b2 = [0u8; 2];
        file.read_exact(&mut b2)?;
        let mut values = vec![0u8; usize::from(u16::from_le_bytes(b2)) * 4];
        file.read_exact(&mut values)?;
        let resistances = values.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
        let mut resistance_of = vec![0u8; states];
        file.read_exact(&mut resistance_of)?;
        file.seek(SeekFrom::Start(u64::from(names_at)))?;
        file.read_exact(&mut b2)?;
        let mut particle_names = Vec::with_capacity(usize::from(u16::from_le_bytes(b2)));
        for _ in 0..particle_names.capacity() {
            file.read_exact(&mut b2)?;
            let mut name = vec![0u8; usize::from(u16::from_le_bytes(b2))];
            file.read_exact(&mut name)?;
            particle_names.push(String::from_utf8(name).map_err(|_| "bad sprite name")?);
        }
        let particle_at = u64::from(names_at) + 2 + particle_names.iter().map(|n| 2 + n.len() as u64).sum::<u64>();
        let _ = b4;
        Ok(Self {
            file,
            list_of,
            flags,
            hardness,
            offsets,
            cache: HashMap::new(),
            group: None,
            plains,
            tints: Tints::default(),
            info_noise: horizon_core::noise::SimplexNoise::with_skipped_offsets(&mut horizon_core::random::LegacyRandom::new(2345), true),
            destroy,
            shapes_at,
            shapes: HashMap::new(),
            resistances,
            resistance_of,
            particle_names,
            particle_at,
            lighting: crate::lighting::Lighting::load(root)?,
            outside: None,
            changed: Vec::new(),
        })
    }

    /// `BlockStateModelSet.getParticleMaterial`: the sprite a state's
    /// crumbs show (the model's `particle` texture, else its first face).
    pub fn particle_sprite(&mut self, state: u32) -> Option<&str> {
        let mut b2 = [0u8; 2];
        self.file.seek(SeekFrom::Start(self.particle_at + u64::from(state) * 2)).ok()?;
        self.file.read_exact(&mut b2).ok()?;
        self.particle_names.get(usize::from(u16::from_le_bytes(b2))).map(String::as_str)
    }

    /// The biome tint a state's crumbs take (`TerrainParticle`: the block's
    /// colour at tint index 0, never a grass block's): 0 none, 1 grass,
    /// 2 foliage, 3 water, as its quads have it.
    pub fn particle_tint(&mut self, state: u32) -> u8 {
        self.quads(state).iter().map(|q| q.tint).find(|&t| t > 0).unwrap_or(0)
    }
    /// The colour of tint `kind` (as `particle_tint`) at block `b`, as
    /// Horizon's mesher tints it (`Tints::get` at the blend radius `prepare`
    /// meshes with, 0): the biome `BiomeManager.getBiome` picks there (the
    /// zoom of `prepare`'s mesher), plains where no chunk is held; a grass
    /// colour as `Biomes::grass` makes it. White for none.
    pub fn tint_at(&self, world: &World, b: [i32; 3], kind: u8) -> u32 {
        let q = horizon_core::biome::BiomeZoom::new(0).quart_at_block(horizon_core::position::BlockPos::new(b[0], b[1], b[2]));
        let biome = world.chunks.get(&(q[0] >> 2, q[2] >> 2)).map(|c| c.biome((q[0] & 3) * 4, q[1] * 4, (q[2] & 3) * 4)).or(self.tints.plains);
        let Some(c) = biome.and_then(|id| self.tints.of.get(&id)) else {
            return self.plains.get(usize::from(kind).wrapping_sub(1)).copied().unwrap_or(0xFF_FFFF);
        };
        match kind {
            1 => match c.modifier {
                1 => ((c.grass & 0xFE_FEFE) + 0x28_340A) >> 1,
                2 if f64::from(self.info_noise.get2(f64::from(b[0]) * 0.0225, f64::from(b[2]) * 0.0225)) < -0.1 => 0x4C_763C,
                2 => 0x6A_7039,
                _ => c.grass,
            },
            2 => c.foliage,
            3 => c.water,
            4 => c.dry,
            _ => 0xFF_FFFF,
        }
    }

    /// `ExplosionDamageCalculator.getBlockExplosionResistance`: the block's
    /// blast resistance, a fluid's (100) where higher.
    pub fn resistance(&self, state: u32) -> f32 {
        let r = self.resistance_of.get(state as usize).and_then(|&i| self.resistances.get(usize::from(i))).copied().unwrap_or(0.0);
        if self.flags(state) & FLUID != 0 { r.max(100.0) } else { r }
    }

    /// A block drawn as an entity (`TntRenderer`, `renderSingleBlock`):
    /// `state`'s lone-block quads about `centre` (blocks), scaled by `scale`
    /// from the block's middle, lit by `light`; `white`: half washed white
    /// first (`OverlayTexture` white, the fuse's flash).
    pub fn entity_mesh(&mut self, state: u32, centre: [f64; 3], scale: f32, light: u8, white: bool) -> SectionMesh {
        let origin = centre.map(|v| v.floor() as i32);
        let k = brightness()[usize::from((light >> 4).max(light & 15))];
        let (mut solid, mut translucent) = (Vec::new(), Vec::new());
        for q in self.quads(state).to_vec() {
            let rgb = q.rgb.map(|c| {
                let c = if white { (u32::from(c) + 255) / 2 } else { u32::from(c) };
                (c * k / 255) as u8
            });
            let out = if q.translucent { &mut translucent } else { &mut solid };
            for v in 0..4 {
                let p = [0, 1, 2].map(|a| {
                    let at = centre[a] + (f64::from(q.p[v][a]) / 1024.0 - 0.5) * f64::from(scale);
                    ((at - f64::from(origin[a])) * 1024.0).round() as i16
                });
                out.push(V { p, u: q.uv[v][0], v: q.uv[v][1], rgb, lb: layer_byte(q.layer, v) });
            }
        }
        SectionMesh { origin, solid, translucent, groups: [0; 7], edited: false }
    }

    /// A block's quads through `t` (block model coordinates, 0 to 1, to the
    /// world less `camera`), lit as `entity_mesh` lights them: what mobs wear
    /// and carry (`block_model_vertices` on a mob's part transform).
    pub fn matrix_mesh(&mut self, state: u32, t: glam::Mat4, camera: [f64; 3], light: u8, white: bool) -> SectionMesh {
        let k = brightness()[usize::from((light >> 4).max(light & 15))];
        let centre = t.transform_point3(glam::Vec3::splat(0.5));
        let origin = [0, 1, 2].map(|a| (camera[a] + f64::from(centre[a])).floor() as i32);
        let (mut solid, mut translucent) = (Vec::new(), Vec::new());
        for q in self.quads(state).to_vec() {
            let rgb = q.rgb.map(|c| {
                let c = if white { (u32::from(c) + 255) / 2 } else { u32::from(c) };
                (c * k / 255) as u8
            });
            let out = if q.translucent { &mut translucent } else { &mut solid };
            for v in 0..4 {
                let at = t.transform_point3(glam::Vec3::from_array(q.p[v].map(|c| f32::from(c) / 1024.0)));
                let p = [0, 1, 2].map(|a| ((camera[a] + f64::from(at[a]) - f64::from(origin[a])) * 1024.0).round().clamp(-32768.0, 32767.0) as i16);
                out.push(V { p, u: q.uv[v][0], v: q.uv[v][1], rgb, lb: layer_byte(q.layer, v) });
            }
        }
        SectionMesh { origin, solid, translucent, groups: [0; 7], edited: false }
    }

    /// The crack on `state` at `block` in destroy stage `layer`: the block's
    /// faces (all of them, as `BlockModelFeatureRenderer` visits every cull
    /// group) with Horizon's decal UVs (`breaking::decal_uv`,
    /// `SheetedDecalTextureGenerator`), the stage sprite repeating every block.
    pub fn crack_mesh(&mut self, state: u32, block: [i32; 3], layer: u16) -> SectionMesh {
        use horizon_assets::model::Direction;
        let mut solid = Vec::new();
        for q in self.quads(state).to_vec() {
            let e1 = [0, 1, 2].map(|a| f32::from(q.p[1][a] - q.p[0][a]));
            let e2 = [0, 1, 2].map(|a| f32::from(q.p[2][a] - q.p[0][a]));
            let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
            let axis = (0..3).max_by(|&a, &b| n[a].abs().total_cmp(&n[b].abs())).unwrap();
            let facing = match (axis, n[axis] > 0.0) {
                (0, false) => Direction::West,
                (0, true) => Direction::East,
                (1, false) => Direction::Down,
                (1, true) => Direction::Up,
                (_, false) => Direction::North,
                (_, true) => Direction::South,
            };
            for v in 0..4 {
                let pos = q.p[v].map(|c| f32::from(c) / 1024.0);
                let [du, dv] = horizon_render_core::breaking::decal_uv(pos, facing);
                // 1/256 texel, 16 texels a block, kept positive (the sprite repeats)
                let fix = |t: f32| ((t * 4096.0) as i32 + 32768).clamp(0, 65535) as u16;
                solid.push(V { p: q.p[v], u: fix(du), v: fix(dv), rgb: [255; 3], lb: layer_byte(layer, v) });
            }
        }
        SectionMesh { origin: block, solid, translucent: Vec::new(), groups: [0; 7], edited: false }
    }

    /// The outline shape of `state`, read from the pack the first time.
    pub fn shape(&mut self, state: u32) -> std::rc::Rc<Shape> {
        if let Some(s) = self.shapes.get(&state) {
            return s.clone();
        }
        if self.shapes.len() > 512 {
            self.shapes.clear();
        }
        let mut read = || -> std::io::Result<Shape> {
            let mut b4 = [0u8; 4];
            self.file.seek(SeekFrom::Start(u64::from(self.shapes_at) + u64::from(state) * 4))?;
            self.file.read_exact(&mut b4)?;
            self.file.seek(SeekFrom::Start(u64::from(u32::from_le_bytes(b4))))?;
            let sixes = |b: &[u8]| -> Vec<[f64; 6]> {
                b.chunks_exact(12).map(|b| std::array::from_fn(|i| f64::from(i16::from_le_bytes([b[i * 2], b[i * 2 + 1]])) / 1024.0)).collect()
            };
            let mut n = [0u8; 1];
            self.file.read_exact(&mut n)?;
            let mut b = vec![0u8; usize::from(n[0]) * 12];
            self.file.read_exact(&mut b)?;
            let boxes = sixes(&b);
            let mut n2 = [0u8; 2];
            self.file.read_exact(&mut n2)?;
            let mut b = vec![0u8; usize::from(u16::from_le_bytes(n2)) * 12];
            self.file.read_exact(&mut b)?;
            Ok(Shape { boxes, edges: sixes(&b) })
        };
        let shape = std::rc::Rc::new(read().unwrap_or(Shape { boxes: Vec::new(), edges: Vec::new() }));
        self.shapes.insert(state, shape.clone());
        shape
    }

    pub fn flags(&self, state: u32) -> u8 {
        self.flags.get(state as usize).copied().unwrap_or(0)
    }

    /// A state's lone-block quads as text: corners in sixteenths, UVs in texels (tests).
    pub fn quads_text(&mut self, state: u32) -> Vec<String> {
        self.quads(state)
            .iter()
            .map(|q| {
                let p: Vec<String> = q.p.iter().zip(&q.uv).map(|(p, uv)| format!("({:.1} {:.1} {:.1} uv {:.1} {:.1})", f32::from(p[0]) / 64.0, f32::from(p[1]) / 64.0, f32::from(p[2]) / 64.0, f32::from(uv[0]) / 128.0, f32::from(uv[1]) / 128.0)).collect();
                format!("layer {} cull {} {}", q.layer, q.cull, p.join(" "))
            })
            .collect()
    }
    /// How many quads a state's lone-block mesh has (tests).
    pub fn quads_of(&mut self, state: u32) -> usize {
        self.quads(state).len()
    }
    fn quads(&mut self, state: u32) -> &[Quad] {
        let list = self.list_of.get(state as usize).copied().unwrap_or(u32::MAX);
        if list == u32::MAX {
            return &[];
        }
        if !self.cache.contains_key(&list) {
            if self.cache.len() > 256 {
                self.cache.clear();
            }
            let (g, i) = (list as usize / GROUP, list as usize % GROUP);
            if self.group.as_ref().is_none_or(|(at, _)| *at != g) {
                self.group = None;
                let mut n = [0u8; 4];
                if let Some(&at) = self.offsets.get(g)
                    && self.file.seek(SeekFrom::Start(u64::from(at))).is_ok()
                    && self.file.read_exact(&mut n).is_ok()
                {
                    let mut z = vec![0u8; u32::from_le_bytes(n) as usize];
                    if self.file.read_exact(&mut z).is_ok()
                        && let Ok(b) = miniz_oxide::inflate::decompress_to_vec_zlib(&z)
                    {
                        self.group = Some((g, b));
                    }
                }
            }
            let mut quads = Vec::new();
            if let Some((_, b)) = &self.group {
                let u32_ = |o: usize| b.get(o..o + 4).map_or(0, |s| u32::from_le_bytes(s.try_into().unwrap()) as usize);
                let count = u32_(0);
                let data = 4 + count * 4;
                let start = data + u32_(4 + i * 4);
                if let Some(n) = b.get(start..start + 2) {
                    let n = u16::from_le_bytes([n[0], n[1]]) as usize;
                    if let Some(q) = b.get(start + 2..start + 2 + n * QUAD_BYTES) {
                        quads = q.chunks_exact(QUAD_BYTES).map(Quad::read).collect();
                    }
                }
            }
            self.cache.insert(list, quads);
        }
        &self.cache[&list]
    }

    /// Sets the block at `pos` and remeshes it and its neighbours in `meshes`.
    pub fn set_block(&mut self, world: &mut World, meshes: &mut Vec<SectionMesh>, pos: [i32; 3], state: u32) -> Result<(), Error> {
        world.set(pos[0], pos[1], pos[2], BlockStateId(state))?;
        self.remesh(world, meshes, &[pos]);
        Ok(())
    }

    /// The blocks at `changed` (already written to `world`) relit and
    /// remeshed with the blocks around them.
    pub fn remesh(&mut self, world: &mut World, meshes: &mut Vec<SectionMesh>, changed: &[[i32; 3]]) {
        self.mend(world, meshes, changed, &[], false);
    }

    /// `remesh`, the light of `extra` made again too (`Lighting::relight`;
    /// `force` for light read from a file made before the edits).
    pub fn mend(&mut self, world: &mut World, meshes: &mut Vec<SectionMesh>, changed: &[[i32; 3]], extra: &[[i32; 3]], force: bool) {
        // the light first (vanilla runs the light engine before a section
        // is compiled): the cells whose light changed
        let lit = self.lighting.relight(world, extra, force);
        self.changed.extend_from_slice(changed);
        let world = &*world;
        // A face's corner light reads the cells around the one it looks into
        // (`BlockModelLighter`): a changed light reaches the faces of the
        // blocks next to it, a changed block the faces up to two blocks off
        // (whether the light around the corner comes through it). Vanilla
        // compiles the whole section again; here only those blocks.
        let mut touched: HashSet<[i32; 3]> = HashSet::new();
        // within the chunk's sections (a relit cell over the top has none)
        let mut add = |b: [i32; 3]| {
            if let Some(c) = world.chunks.get(&(b[0] >> 4, b[2] >> 4))
                && b[1] >= c.min_y()
                && b[1] < c.min_y() + c.sections.len() as i32 * 16
            {
                touched.insert(b);
            }
        };
        for &p in changed {
            for o in block_reach() {
                add([p[0] + o[0], p[1] + o[1], p[2] + o[2]]);
            }
        }
        for &p in &lit {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    for dx in -1..=1 {
                        add([p[0] + dx, p[1] + dy, p[2] + dz]);
                    }
                }
            }
        }
        self.emit(world, meshes, touched);
    }

    /// Whole sections meshed anew (an endless world's new land): every block
    /// with a face to show, each once, not buried ones; their old meshes go.
    pub fn mesh_sections(&mut self, world: &World, meshes: &mut Vec<SectionMesh>, origins: &[[i32; 3]]) {
        let mut blocks = Vec::new();
        for o in origins {
            meshes.retain(|m| m.origin != *o);
            for i in 0..4096i32 {
                let b = [o[0] + (i & 15), o[1] + (i >> 8), o[2] + ((i >> 4) & 15)];
                let state = world.block(b[0], b[1], b[2]).0;
                if self.quads(state).is_empty() {
                    continue;
                }
                let buried = self.flags(state) & OCCLUDES != 0
                    && DIRS.iter().all(|d| self.flags(world.block(b[0] + d[0], b[1] + d[1], b[2] + d[2]).0) & OCCLUDES != 0);
                if !buried {
                    blocks.push(b);
                }
            }
        }
        self.emit(world, meshes, blocks);
    }

    /// The faces of `touched` made again, section by section.
    fn emit(&mut self, world: &World, meshes: &mut Vec<SectionMesh>, touched: impl IntoIterator<Item = [i32; 3]>) {
        // the touched blocks, by section
        let mut by_section: HashMap<[i32; 3], Vec<[i32; 3]>> = HashMap::new();
        for b in touched {
            let origin = [b[0].div_euclid(16) * 16, b[1].div_euclid(16) * 16, b[2].div_euclid(16) * 16];
            by_section.entry(origin).or_default().push(b);
        }
        let mut by_section: Vec<([i32; 3], Vec<[i32; 3]>)> = by_section.into_iter().collect();
        by_section.sort_unstable_by_key(|s| s.0);
        let table = brightness();
        let mut regroup = Vec::new();
        for (origin, mut blocks) in by_section {
            blocks.sort_unstable();
            let mut i = match meshes.iter().position(|m| m.origin == origin) {
                Some(i) => i,
                None => {
                    meshes.push(SectionMesh::new(origin, Vec::new(), Vec::new()));
                    meshes.len() - 1
                }
            };
            let mut owned = [0u64; 64];
            for b in &blocks {
                let at = ((b[1] - origin[1]) << 8 | (b[2] - origin[2]) << 4 | (b[0] - origin[0])) as usize;
                owned[at >> 6] |= 1 << (at & 63);
            }
            // a busy section is in several pieces (`scene::PIECE`): the
            // edited blocks' quads out of each, the new ones into the first
            for (k, mesh) in meshes.iter_mut().enumerate().filter(|(_, m)| m.origin == origin) {
                regroup.push(k);
                remove_owned(&mut mesh.solid, &owned);
                remove_owned(&mut mesh.translucent, &owned);
                // quads taken out of the middle: the groups are made again below
                mesh.groups = [0; 7];
                // what it connects may have changed: the occlusion graph hears of it
                mesh.edited = true;
            }
            // the fluids among them: Horizon's `FluidRenderer` (their surfaces
            // follow the levels around, which a lone block can't know)
            {
                let (cx, cz) = (origin[0] >> 4, origin[2] >> 4);
                let region: [[Option<&horizon_render_core::chunk::Chunk>; 3]; 3] =
                    std::array::from_fn(|dz| std::array::from_fn(|dx| world.chunks.get(&(cx + dx as i32 - 1, cz + dz as i32 - 1)).map(|c| &**c)));
                if let Some(c) = region[1][1] {
                    let sy = (origin[1] - c.min_y()) >> 4;
                    let local: Vec<[i32; 3]> = blocks.iter().map(|b| [b[0] - origin[0], b[1] - origin[1], b[2] - origin[2]]).collect();
                    let water = |p: [i32; 3]| self.tint_at(world, [origin[0] + p[0], origin[1] + p[1], origin[2] + p[2]], 3);
                    let fluids = horizon_render_core::mesher::nspire_fluids(&self.lighting.mesh, &region, sy, &local, &water);
                    crate::scene::convert(&fluids.solid, &table, &mut meshes[i].solid);
                    crate::scene::convert(&fluids.translucent, &table, &mut meshes[i].translucent);
                }
            }
            for b in &blocks {
                let state = world.block(b[0], b[1], b[2]).0;
                let quads: Vec<Quad> = self.quads(state).to_vec();
                if quads.is_empty() {
                    continue;
                }
                let light = &self.lighting;
                let own = light.info(state);
                for q in quads {
                    // a lone block's water or lava: made above
                    if horizon_render_core::mesher::nspire_fluid_layer(&light.mesh, q.layer) {
                        continue;
                    }
                    if q.cull < 6 {
                        let d = DIRS[q.cull as usize];
                        let (nx, nz) = (b[0] + d[0], b[2] + d[2]);
                        // a chunk not made yet: as `outside` (the Nether's rock), so
                        // the edge of the land made shows no wall of faces
                        let ns = match self.outside {
                            Some(o) if !world.loaded(nx, nz) => o,
                            _ => world.block(nx, b[1] + d[1], nz).0,
                        };
                        if self.flags(ns) & OCCLUDES != 0 || (ns == state && q.translucent) {
                            continue;
                        }
                    }
                    // the biome's tint in place of plains' (Horizon's factor, swapped)
                    let mut rgb = q.rgb;
                    if let Some(&from) = self.plains.get(usize::from(q.tint).wrapping_sub(1)) {
                        let to = self.tint_at(world, *b, q.tint);
                        for (ch, shift) in rgb.iter_mut().zip([16, 8, 0]) {
                            let (n, d) = (to >> shift & 255, (from >> shift & 255).max(1));
                            *ch = (*ch as u32 * n / d).min(255) as u8;
                        }
                    }
                    // Horizon's mesher: smooth light and ambient occlusion
                    // per corner, else flat light (`ModelBlockRenderer`)
                    let positions = q.p.map(|v| v.map(|c| f32::from(c) / 1024.0));
                    let face = crate::lighting::facing(&q.p);
                    let (gray, coords) = if own.ao {
                        let (brightness, coords) = light.ambient_occlusion(world, &own, *b, &positions, face);
                        (brightness.map(crate::lighting::gray), coords)
                    } else {
                        let cull = (q.cull < 6).then(|| CULL_FACE[q.cull as usize]);
                        let at = crate::lighting::flat_position(*b, &positions, face, cull, own.full);
                        ([255; 4], [light.coords(world, &own, at); 4])
                    };
                    let mut base = [(b[0] - origin[0]) * 1024, (b[1] - origin[1]) * 1024, (b[2] - origin[2]) * 1024];
                    if let (Some(at), Some(lone)) = (own.offset(b[0], b[2]), own.offset(8, 8)) {
                        for a in 0..3 {
                            base[a] += ((at[a] - lone[a]) * 1024.0).round() as i32;
                        }
                    }
                    // a full piece: the next quads in a new one (`scene::PIECE`)
                    if meshes[i].solid.len() + meshes[i].translucent.len() + 4 > crate::scene::PIECE {
                        meshes.push(SectionMesh::new(origin, Vec::new(), Vec::new()));
                        i = meshes.len() - 1;
                        regroup.push(i);
                    }
                    let out = if q.translucent { &mut meshes[i].translucent } else { &mut meshes[i].solid };
                    for v in 0..4 {
                        let k = table[crate::lighting::level(coords[v])];
                        out.push(V {
                            p: [0, 1, 2].map(|a| (base[a] + q.p[v][a] as i32) as i16),
                            u: q.uv[v][0],
                            v: q.uv[v][1],
                            rgb: rgb.map(|c| (c as u32 * gray[v] / 255 * k / 255) as u8),
                            lb: layer_byte(q.layer, v),
                        });
                    }
                }
            }
        }
        for i in regroup {
            meshes[i].regroup();
        }
    }
}

/// The blocks a changed block can change the faces of (relative): the 3x3x3
/// around it, and two away along an axis (one to the side or not).
fn block_reach() -> impl Iterator<Item = [i32; 3]> {
    let cube = (0..27).map(|i| [i % 3 - 1, i / 3 % 3 - 1, i / 9 - 1]);
    let far = (0..6).flat_map(|f| {
        let (axis, sign) = (f / 2, if f % 2 == 0 { -2 } else { 2 });
        (0..5).map(move |k| {
            let mut o = [0; 3];
            o[axis] = sign;
            if k > 0 {
                let side = [(axis + 1) % 3, (axis + 2) % 3][(k - 1) / 2];
                o[side] = if k % 2 == 0 { 1 } else { -1 };
            }
            o
        })
    });
    cube.chain(far)
}

/// `DIRS`' order as `Direction`s (lighting.rs's face numbers).
const CULL_FACE: [usize; 6] = [crate::lighting::WEST, crate::lighting::EAST, crate::lighting::DOWN, crate::lighting::UP, crate::lighting::NORTH, crate::lighting::SOUTH];

/// Takes out the quads whose block (section-local, a bit per block in
/// `owned`) is one of the ones remeshed: the block a quad's centre lies in,
/// just behind its face.
fn remove_owned(quads: &mut Vec<V>, owned: &[u64; 64]) {
    let mut keep = Vec::with_capacity(quads.len());
    for q in quads.chunks_exact(4) {
        let c: [i32; 3] = [0, 1, 2].map(|a| q.iter().map(|v| v.p[a] as i32).sum::<i32>() / 4);
        let e1: [i64; 3] = [0, 1, 2].map(|a| (q[1].p[a] - q[0].p[a]) as i64);
        let e2: [i64; 3] = [0, 1, 2].map(|a| (q[2].p[a] - q[0].p[a]) as i64);
        let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
        // step a little against the face's outward normal, along its main axis
        let axis = (0..3).max_by_key(|&a| n[a].abs()).unwrap();
        let mut inside = c;
        inside[axis] -= n[axis].signum() as i32 * 8;
        let o = inside.map(|v| v.div_euclid(1024));
        let mine = o.iter().all(|v| (0..16).contains(v)) && {
            let at = (o[1] << 8 | o[2] << 4 | o[0]) as usize;
            owned[at >> 6] >> (at & 63) & 1 != 0
        };
        if !mine {
            keep.extend_from_slice(q);
        }
    }
    *quads = keep;
}

/// scene.rs's brightness curve (the Nether's there)
fn brightness() -> [u32; 16] {
    crate::scene::brightness_table()
}

/// The block the eye looks at within `reach`, the cell in front of the face
/// it is hit on (where a placed block goes) and the hit point:
/// `BlockGetter.clip` with `ClipContext.Block.OUTLINE` and `Fluid.NONE`. The
/// cells along the ray in order, each block's outline shape
/// (`getShape`'s boxes) clipped; the first block hit is the target.
pub fn target(world: &World, models: &mut BlockModels, eye: [f64; 3], dir: [f64; 3], reach: f64) -> Option<([i32; 3], [i32; 3], [f64; 3])> {
    let mut cell = eye.map(|v| v.floor() as i32);
    let step = dir.map(|d| if d > 0.0 { 1 } else { -1 });
    let next = |i: usize, c: i32| if dir[i] > 0.0 { c as f64 + 1.0 } else { c as f64 };
    let mut t_max = [0, 1, 2].map(|i| if dir[i] == 0.0 { f64::INFINITY } else { (next(i, cell[i]) - eye[i]) / dir[i] });
    let t_delta = dir.map(|d| if d == 0.0 { f64::INFINITY } else { 1.0 / d.abs() });
    loop {
        let state = world.block(cell[0], cell[1], cell[2]).0;
        let flags = models.flags(state);
        if flags & TARGET != 0 {
            let full = [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]];
            let shape = (flags & OCCLUDES == 0).then(|| models.shape(state));
            let boxes: &[[f64; 6]] = shape.as_ref().map_or(&full, |s| &s.boxes);
            // AABB.clip of each box: the nearest entry within reach
            let mut best: Option<(f64, usize)> = None;
            for b in boxes {
                let (mut enter, mut leave, mut axis) = (f64::NEG_INFINITY, f64::INFINITY, 0);
                let mut miss = false;
                for i in 0..3 {
                    let (lo, hi) = (cell[i] as f64 + b[i], cell[i] as f64 + b[i + 3]);
                    if dir[i] == 0.0 {
                        miss |= eye[i] < lo || eye[i] > hi;
                        continue;
                    }
                    let (t0, t1) = ((lo - eye[i]) / dir[i], (hi - eye[i]) / dir[i]);
                    let (t0, t1) = if t0 < t1 { (t0, t1) } else { (t1, t0) };
                    if t0 > enter {
                        enter = t0;
                        axis = i;
                    }
                    leave = leave.min(t1);
                }
                if !miss && enter >= 0.0 && enter <= leave && enter <= reach && best.is_none_or(|(t, _)| enter < t) {
                    best = Some((enter, axis));
                }
            }
            if let Some((t, axis)) = best {
                let mut before = cell;
                before[axis] -= step[axis];
                return Some((cell, before, [0, 1, 2].map(|i| eye[i] + dir[i] * t)));
            }
        }
        let i = (0..3).min_by(|&a, &b| t_max[a].total_cmp(&t_max[b])).unwrap();
        if t_max[i] > reach {
            return None;
        }
        cell[i] += step[i];
        t_max[i] += t_delta[i];
    }
}
/// A world's block edits since it was generated (`edits.tns`): position,
/// state; applied over the generated chunks when the world loads.
#[derive(Default)]
pub struct Edits(pub HashMap<[i32; 3], u32>);
pub const EDITS_FILE: &str = "edits.tns";
impl Edits {
    pub fn load(dir: &Path) -> Self {
        let mut map = HashMap::new();
        if let Ok(b) = std::fs::read(dir.join(EDITS_FILE)) {
            for e in b.chunks_exact(16) {
                let w = |i: usize| i32::from_le_bytes(e[i * 4..i * 4 + 4].try_into().unwrap());
                map.insert([w(0), w(1), w(2)], w(3) as u32);
            }
        }
        Self(map)
    }
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let mut b = Vec::with_capacity(self.0.len() * 16);
        for (p, s) in &self.0 {
            p.iter().for_each(|v| b.extend(v.to_le_bytes()));
            b.extend(s.to_le_bytes());
        }
        std::fs::write(dir.join(EDITS_FILE), b)
    }
}

/// PC side: Horizon's mesher over every block state alone, into the pack.
/// With `light_out`, the light tables and each state's lighting facts
/// (`lighting.rs`) into that file too.
pub fn make(paths: &crate::scene::Paths, out: &Path, light_out: Option<&Path>) -> Result<(), Error> {
    use horizon_render_core::{
        assets::{Assets, RenderAssets},
        biome::Biomes,
        blocks::BlockFacts,
        chunk::{BIOME_STRATEGY, Chunk},
        light::LightTables,
        mesher::{MeshTables, Mesher, TerrainVertex},
    };
    use horizon_core::{biome::BiomeZoom, paletted::PalettedContainer};
    use std::sync::Arc;
    let assets = Assets::load(&paths.root)?;
    let mut pack = horizon_core::pack::Reader::from_read(std::fs::File::open(&paths.pack)?);
    let render = RenderAssets::nspire_unpack(&mut pack)?;
    // each state's particle sprite (`getParticleMaterial`): the model's
    // `particle` texture, else its first face's sprite
    let layer_name: HashMap<u32, String> = render.sprite_layers.iter().map(|(n, &l)| (l, n.trim_start_matches("minecraft:").to_string())).collect();
    let mut particle_names: Vec<String> = Vec::new();
    let mut particle_of: Vec<u16> = Vec::new();
    for id in 0..assets.registry.len() as u32 {
        let state = BlockStateId(id);
        let layer = render.model_catalog.particle(state).or_else(|| {
            let models = render.model_catalog.collect(state, horizon_core::position::BlockPos::new(0, 0, 0)).ok()?;
            models.iter().flat_map(|(_, m)| m.faces.iter()).next().map(|f| f.layer)
        });
        let index = layer.and_then(|l| layer_name.get(&l)).map_or(u16::MAX, |name| {
            let i = particle_names.iter().position(|n| n == name).unwrap_or_else(|| {
                particle_names.push(name.clone());
                particle_names.len() - 1
            });
            i as u16
        });
        particle_of.push(index);
    }
    let light = LightTables::nspire_unpack(&mut pack)?;
    let tables = MeshTables::nspire_unpack(&mut pack)?;
    if let Some(light_out) = light_out {
        // what `BlockModelLighter` reads of each state (the mesher's `Info`),
        // smooth light where the mesher uses it: no light emission and the
        // first model's `ambientocclusion`
        let infos: Vec<crate::lighting::Info> = (0..assets.registry.len() as u32)
            .map(|id| {
                let state = BlockStateId(id);
                let ao = render.model_catalog.collect(state, horizon_core::position::BlockPos::new(0, 0, 0)).ok().and_then(|m| m.first().map(|(_, b)| b.ambient_occlusion)).unwrap_or(false);
                tables.facts(state).map_or(crate::lighting::Info::AIR, |f| crate::lighting::Info {
                    solid: f.solid_render,
                    full: f.full_collision,
                    permeable: f.light_permeable,
                    emissive: f.emissive,
                    ao: f.emission == 0 && ao,
                    emission: f.emission,
                    shade: f.shade,
                    // the offset's limits, from the offsets it gives: the
                    // sideways one clamped at them, the down one their -1 end
                    offset: tables.offset(state, 0, 0).map(|_| {
                        let t = &tables;
                        let all: Vec<[f64; 3]> = (0..32).flat_map(|z| (0..32).filter_map(move |x| t.offset(state, x, z))).collect();
                        let h = all.iter().map(|o| o[0].abs().max(o[2].abs())).fold(0.0, f64::max);
                        let v = -all.iter().map(|o| o[1]).fold(0.0, f64::min);
                        (h as f32, v as f32)
                    }),
                })
            })
            .collect();
        let rows = crate::lighting::Lighting::write(&light, &tables, &infos, light_out)?;
        println!("light pack: {rows} distinct lighting rows, {:.2} MB", std::fs::metadata(light_out)?.len() as f64 / 1e6);
    }
    drop(light);
    let biomes = Biomes::load(&paths.root)?;
    let facts = BlockFacts::load(&paths.root, assets.registry)?;
    let plains = u32::from(biomes.id("minecraft:plains"));
    // meshed in plains; again in desert (other grass and foliage) and swamp
    // (other water) to see which quads take the biome's tint
    let desert = u32::from(biomes.id("minecraft:desert"));
    let swamp = u32::from(biomes.id("minecraft:swamp"));
    let colours = |id: u32| {
        let b = biomes.get(id as u16);
        [biomes.grass(id as u16, 8.0, 8.0) & 0xFF_FFFF, b.foliage & 0xFF_FFFF, b.water & 0xFF_FFFF, b.dry_foliage & 0xFF_FFFF]
    };
    let (plains_c, desert_c, swamp_c) = (colours(plains), colours(desert), colours(swamp));
    let mut mesher = Mesher {
        nether_shading: false,
        shader_pack_lighting: false,
        assets: &assets,
        render: &render,
        tables: &tables,
        biomes: &biomes,
        visibility: tables.visibility.clone(),
        zoom: BiomeZoom::new(0),
        blend_radius: 0,
        smooth_lighting: true,
        cutout_leaves: true,
    };
    let mut chunk = Chunk::empty(0, 0);
    let sy = ((64 - chunk.min_y()) / 16) as usize;
    Arc::make_mut(&mut chunk.sections[sy]).biomes = PalettedContainer::from_values(BIOME_STRATEGY, &[plains; 64]);
    let states = assets.registry.len();
    // Every state is meshed (an open door, a wall torch, a stair corner);
    // the lists are stored compressed, so all of them fit.
    let name_of = |id: u32| assets.registry.state(BlockStateId(id)).map_or(String::new(), |s| s.name.as_str().to_string());
    let default_of = |id: u32| assets.registry.default_state(&name_of(id)).map_or(id, |s| s.0);
    let meshed = |_: u32| true;
    let hardness_of: Vec<f32> = facts.states.iter().map(|s| s.hardness).collect();
    let resistance_of: Vec<f32> = facts.states.iter().map(|s| s.explosion_resistance as f32).collect();
    // each state's outline shape (`getShape`: what the crosshair picks and
    // the selection box draws), as boxes and their edges, block space
    let shapes_of: Vec<(Vec<[f64; 6]>, Vec<[f64; 6]>)> = facts.states.iter().map(|s| (s.outline.to_vec(), s.outline_edges.to_vec())).collect();
    drop(facts);
    // the crack overlay's sprites, `block/destroy_stage_0..9`
    let destroy: Vec<u16> = (0..10)
        .map(|i| {
            let name = format!("block/destroy_stage_{i}");
            let layer = render.sprite_layers.get(&format!("minecraft:{name}")).or_else(|| render.sprite_layers.get(&name));
            layer.map_or(u16::MAX, |&l| l as u16)
        })
        .collect();
    let (mut list_of, mut flags, mut hard) = (Vec::new(), Vec::new(), Vec::new());
    let mut lists: Vec<Vec<u8>> = Vec::new();
    let mut seen: HashMap<Vec<u8>, u32> = HashMap::new();
    for id in 0..states as u32 {
        let name = assets.registry.state(BlockStateId(id)).map_or("", |s| s.name.as_str()).to_string();
        let hardness = hardness_of.get(id as usize).copied().unwrap_or(0.0);
        hard.push(if hardness < 0.0 { 255 } else { (hardness * 10.0).round().min(254.0) as u8 });
        if name.ends_with(":air") || name.ends_with("_air") {
            list_of.push(u32::MAX);
            flags.push(0);
            continue;
        }
        if !meshed(id) {
            // filled in from the default state below
            list_of.push(u32::MAX - 1);
            flags.push(0);
            continue;
        }
        chunk.set(8, 72, 8, id);
        let mut meshes = Vec::new();
        for biome in [plains, desert, swamp] {
            Arc::make_mut(&mut chunk.sections[sy]).biomes = PalettedContainer::from_values(BIOME_STRATEGY, &[biome; 64]);
            let region = [[None, None, None], [None, Some(&chunk), None], [None, None, None]];
            meshes.push(mesher.mesh(&region, sy as i32));
        }
        Arc::make_mut(&mut chunk.sections[sy]).biomes = PalettedContainer::from_values(BIOME_STRATEGY, &[plains; 64]);
        chunk.set(8, 72, 8, 0);
        let mesh = &meshes[0];
        let colour_of = |m: &horizon_render_core::mesher::SectionMesh, translucent: bool, i: usize| {
            let v = if translucent { &m.translucent } else { &m.solid };
            v.get(i * 4).map(|t| t.color & 0xFF_FFFF)
        };
        // a tinted quad's colour changes with the biome: which tint (grass,
        // foliage, water, dry foliage) by whose change from plains to desert
        // and to swamp it follows best, channel by channel
        let tint_of = |translucent: bool, i: usize| -> u8 {
            let Some(c0) = colour_of(mesh, translucent, i) else { return 0 };
            let (c1, c2) = (colour_of(&meshes[1], translucent, i), colour_of(&meshes[2], translucent, i));
            if c1.is_none_or(|c| c == c0) && c2.is_none_or(|c| c == c0) {
                return 0;
            }
            let ch = |c: u32, s: u32| f64::from(c >> s & 255);
            let mut best = (f64::MAX, 0u8);
            for kind in 1..=4u8 {
                let k = usize::from(kind) - 1;
                let mut err = 0.0;
                for (c, t) in [(c1, &desert_c), (c2, &swamp_c)] {
                    let Some(c) = c else { continue };
                    // vertex colours have red in the low byte, tints in the high
                    for (vs, ts) in [(0, 16), (8, 8), (16, 0)] {
                        let predicted = ch(c0, vs) * ch(t[k], ts) / ch(plains_c[k], ts).max(1.0);
                        err += (ch(c, vs) - predicted).abs();
                    }
                }
                if err < best.0 {
                    best = (err, kind);
                }
            }
            best.1
        };
        let mut quads = Vec::new();
        let mut add = |vs: &[TerrainVertex], translucent: bool| {
            for (qi, q) in vs.chunks_exact(4).enumerate() {
                let p = [0, 1, 2, 3].map(|i| q[i].pos.map(|x| ((x * 1024.0) as i32 - 8192) as i16));
                // the side it lies flat on, if any
                let mut cull = 6u8;
                for a in 0..3 {
                    for (side, at) in [(0u8, 0i16), (1, 1024)] {
                        if p.iter().all(|v| v[a] == at) {
                            cull = a as u8 * 2 + side;
                        }
                    }
                }
                let c = q[0].color;
                quads.push(Quad {
                    p,
                    uv: [0, 1, 2, 3].map(|i| {
                        let [u, v] = q[i].uv_raw();
                        [(u >> 3).min(u16::MAX), (v >> 3).min(u16::MAX)]
                    }),
                    layer: q[0].layer,
                    rgb: [c as u8, (c >> 8) as u8, (c >> 16) as u8],
                    cull,
                    translucent,
                    tint: tint_of(translucent, qi),
                });
            }
        };
        add(&mesh.solid, false);
        add(&mesh.translucent, true);
        let fluid = name.ends_with(":water") || name.ends_with(":lava") || name.ends_with("bubble_column");
        // a full opaque cube: a whole opaque square on each of the six sides
        let full = (0..6u8).all(|d| {
            quads.iter().any(|q| {
                q.cull == d && !q.translucent && q.layer & OPAQUE != 0 && {
                    let a = d as usize / 2;
                    let others: Vec<usize> = (0..3).filter(|&x| x != a).collect();
                    others.iter().all(|&o| {
                        let lo = q.p.iter().map(|v| v[o]).min().unwrap();
                        let hi = q.p.iter().map(|v| v[o]).max().unwrap();
                        lo == 0 && hi == 1024
                    })
                }
            })
        });
        // targetable: what has faces, and what is drawn as an entity but has
        // an outline (heads, chests, signs, banners, beds: `getShape`)
        let outlined = shapes_of.get(id as usize).is_some_and(|s| !s.0.is_empty()) && name != "minecraft:air";
        flags.push(if full { OCCLUDES } else { 0 } | if fluid { FLUID } else if quads.is_empty() && !outlined { 0 } else { TARGET });
        if quads.is_empty() {
            list_of.push(u32::MAX);
            continue;
        }
        let mut bytes = (quads.len() as u16).to_le_bytes().to_vec();
        quads.iter().for_each(|q| q.write(&mut bytes));
        let n = lists.len() as u32;
        let id = *seen.entry(bytes.clone()).or_insert_with(|| {
            lists.push(bytes);
            n
        });
        list_of.push(id);
    }
    for id in 0..states {
        if list_of[id] == u32::MAX - 1 {
            let d = default_of(id as u32) as usize;
            list_of[id] = list_of[d];
            flags[id] = flags[d];
        }
    }
    // header, tables, then the lists
    let mut w = Vec::new();
    w.extend(MAGIC);
    w.extend((states as u32).to_le_bytes());
    w.extend((lists.len() as u32).to_le_bytes());
    plains_c.iter().for_each(|c| w.extend(c.to_le_bytes()));
    destroy.iter().for_each(|l| w.extend(l.to_le_bytes()));
    // where the shapes are, filled in at the end
    w.extend(0u32.to_le_bytes());
    assert_eq!(w.len(), HEAD);
    list_of.iter().for_each(|v| w.extend(v.to_le_bytes()));
    w.extend(&flags);
    w.extend(&hard);
    // the lists zlib-compressed in groups of GROUP (read a group at a time,
    // on demand): [count, offsets of each list in the group, the lists]
    let groups: Vec<Vec<u8>> = lists
        .chunks(GROUP)
        .map(|g| {
            let mut blob = (g.len() as u32).to_le_bytes().to_vec();
            let mut at = 0u32;
            for l in g {
                blob.extend(at.to_le_bytes());
                at += l.len() as u32;
            }
            g.iter().for_each(|l| blob.extend(l));
            miniz_oxide::deflate::compress_to_vec_zlib(&blob, 9)
        })
        .collect();
    let mut at = (w.len() + 4 + groups.len() * 4) as u32;
    w.extend((groups.len() as u32).to_le_bytes());
    for g in &groups {
        w.extend(at.to_le_bytes());
        at += 4 + g.len() as u32;
    }
    for g in &groups {
        w.extend((g.len() as u32).to_le_bytes());
        w.extend(g);
    }
    // the shapes: an offset per state, then each distinct shape once:
    // u8 boxes, boxes x 6 i16; u16 edges, edges x 6 i16 (1/1024 block)
    let shapes_at = w.len() as u32;
    w[HEAD - 4..HEAD].copy_from_slice(&shapes_at.to_le_bytes());
    let fix = |v: f64| (v * 1024.0).round().clamp(-32768.0, 32767.0) as i16;
    let mut records: Vec<Vec<u8>> = Vec::new();
    let mut record_of: HashMap<Vec<u8>, u32> = HashMap::new();
    let mut index = Vec::with_capacity(states);
    for (boxes, edges) in &shapes_of {
        let mut r = vec![boxes.len().min(255) as u8];
        boxes.iter().take(255).for_each(|b| b.iter().for_each(|&v| r.extend(fix(v).to_le_bytes())));
        r.extend((edges.len() as u16).to_le_bytes());
        edges.iter().for_each(|e| e.iter().for_each(|&v| r.extend(fix(v).to_le_bytes())));
        let n = records.len() as u32;
        index.push(*record_of.entry(r.clone()).or_insert_with(|| {
            records.push(r);
            n
        }));
    }
    let mut at = shapes_at + states as u32 * 4;
    let mut record_at = Vec::with_capacity(records.len());
    for r in &records {
        record_at.push(at);
        at += r.len() as u32;
    }
    index.iter().for_each(|&i| w.extend(record_at[i as usize].to_le_bytes()));
    records.iter().for_each(|r| w.extend(r));
    // blast resistance: u16 distinct values, them (f32), a u8 index a state;
    // the file ends with where they start
    let resist_at = w.len() as u32;
    let mut values: Vec<u32> = Vec::new();
    let mut which = Vec::with_capacity(states);
    for id in 0..states {
        let v = resistance_of.get(id).copied().unwrap_or(0.0).to_bits();
        let i = values.iter().position(|&x| x == v).unwrap_or_else(|| {
            values.push(v);
            values.len() - 1
        });
        which.push(u8::try_from(i).map_err(|_| "more than 256 blast resistances")?);
    }
    w.extend((values.len() as u16).to_le_bytes());
    values.iter().for_each(|v| w.extend(v.to_le_bytes()));
    w.extend(&which);
    // particle sprites: u16 names, each u16 length + bytes, then a u16 a state
    let names_at = w.len() as u32;
    w.extend((particle_names.len() as u16).to_le_bytes());
    for n in &particle_names {
        w.extend((n.len() as u16).to_le_bytes());
        w.extend(n.as_bytes());
    }
    particle_of.iter().for_each(|i| w.extend(i.to_le_bytes()));
    w.extend(resist_at.to_le_bytes());
    w.extend(names_at.to_le_bytes());
    println!("blocks pack: {} particle sprites", particle_names.len());
    std::fs::write(out, &w)?;
    println!("blocks pack: {} distinct blast resistances", values.len());
    println!("blocks pack: {} distinct shapes; destroy stage layers {destroy:?}", records.len());
    println!(
        "blocks pack: {states} states, {} distinct lists, {} full cubes, {:.2} MB",
        lists.len(),
        flags.iter().filter(|f| **f & OCCLUDES != 0).count(),
        w.len() as f64 / 1e6
    );
    Ok(())
}
