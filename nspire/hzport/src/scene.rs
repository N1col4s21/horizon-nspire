//! Builds the world with Horizon: its generator makes the chunks, its light
//! engine lights them and its mesher turns every section into textured quads
//! (TerrainVertex). Those are converted once into the rasterizer's compact
//! fixed-point vertices, as the PC client uploads them to the GPU.
//!
//! On the calculator the generator and the render tables don't fit in memory
//! together: the world is generated first and the generator freed before the
//! tables (built on the PC, see horizon-nspire/make-calc-data.sh) are loaded.
//! So a world's whole area is made once, when it is first opened (`prepare`:
//! generated, decorated, lit and meshed onto flash), and played from there:
//! the chunks around the player come and go as they walk (`Streamer`), with
//! no generator or mesher in memory while playing.
use crate::atlas::Atlas;
use crate::store::{self, Store};
use horizon_core::{biome::BiomeZoom, paletted::PalettedContainer, position::ChunkPos};
use horizon_render_core::{
    assets::{Assets, RenderAssets},
    biome::Biomes,
    blocks::BlockFacts,
    chunk::{BIOME_STRATEGY, Chunk, Section},
    light::{LightTables, apply_lighting, light_chunk},
    mesher::{MeshTables, Mesher, OPAQUE_LAYER, TerrainVertex},
};
use horizon_world::{
    block_render::FaceVisibility,
    worldgen::generator::{GeneratorData, OverworldGenerator},
};
use std::path::PathBuf;
use std::sync::Arc;

pub type Error = Box<dyn std::error::Error>;

pub struct Paths {
    /// facts.json, block-tags.json, horizon-resources.json, biomes, colormaps
    pub root: PathBuf,
    /// the terrain worldgen bundle
    pub worldgen: PathBuf,
    /// tables built on the PC by Horizon's loaders
    pub pack: PathBuf,
    /// Horizon's sprite layers at 16px
    pub atlas: PathBuf,
    /// the generated chunks, kept between starts (written on the first)
    pub world: PathBuf,
}

/// A vertex as the rasterizer reads it: 14 bytes. Vertices come in fours, a
/// quad; the quad's sprite layer is split over its first two (`layer_byte`,
/// `layer_of`) instead of repeated in all four (a dense world holds 60,000
/// quads: half a megabyte).
#[derive(Clone, Copy, Default)]
pub struct V {
    /// section-relative position, 1/1024 block
    pub p: [i16; 3],
    /// texel coordinates in the sprite, 1/256 texel (16 texels per sprite)
    pub u: u16,
    pub v: u16,
    /// Horizon's vertex colour (tint, shade, ambient occlusion) times its light
    pub rgb: [u8; 3],
    /// the quad's layer: its low byte in vertex 0, high byte in vertex 1
    pub lb: u8,
}
pub const OPAQUE: u16 = OPAQUE_LAYER;
/// Vertex `i`'s share of the quad's sprite layer (with `OPAQUE` when no
/// texel under the quad needs the alpha test).
pub fn layer_byte(layer: u16, i: usize) -> u8 {
    match i % 4 {
        0 => layer as u8,
        1 => (layer >> 8) as u8,
        _ => 0,
    }
}
/// The sprite layer of the quad `q` (its four vertices).
pub fn layer_of(q: &[V]) -> u16 {
    u16::from(q[0].lb) | u16::from(q[1].lb) << 8
}

pub struct SectionMesh {
    /// block coordinates of the section's corner
    pub origin: [i32; 3],
    /// quads, four vertices each
    pub solid: Vec<V>,
    pub translucent: Vec<V>,
    /// `solid` grouped by which way its quads face (`regroup`): where each
    /// group ends, in quads, for: any other way, -x, +x, -y, +y, -z, +z.
    /// Quads past the last end (added since) count as any way. A group
    /// facing away from the camera is skipped whole: those faces are culled
    /// as back faces anyway.
    pub groups: [u32; 7],
    /// Blocks in it changed since the occlusion graph last heard of it
    /// (`Scene::look_from` then counts it as seeing through every face).
    pub edited: bool,
}

/// The occlusion graph's key of the section at `origin` (block corner):
/// chunk x, section index from the bottom, chunk z.
pub fn section_key(origin: [i32; 3]) -> (i32, i32, i32) {
    (origin[0] >> 4, (origin[1] - MIN_Y) >> 4, origin[2] >> 4)
}
/// The overworld's lowest block and its height in sections.
pub const MIN_Y: i32 = -64;
pub const SECTIONS: i32 = 24;

impl SectionMesh {
    pub fn new(origin: [i32; 3], solid: Vec<V>, translucent: Vec<V>) -> Self {
        let mut m = Self { origin, solid, translucent, groups: [0; 7], edited: false };
        m.regroup();
        m
    }

    /// Sorts `solid` into its facing groups (order within a group kept).
    pub fn regroup(&mut self) {
        let class = |q: &[V]| -> usize {
            let e1: [i64; 3] = [0, 1, 2].map(|a| (q[1].p[a] - q[0].p[a]) as i64);
            let e2: [i64; 3] = [0, 1, 2].map(|a| (q[2].p[a] - q[0].p[a]) as i64);
            let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
            // only quads flat on one axis (all four corners on its plane)
            let flat = |a: usize| q.iter().all(|v| v.p[a] == q[0].p[a]);
            match (0..3).find(|&a| n[(a + 1) % 3] == 0 && n[(a + 2) % 3] == 0 && n[a] != 0 && flat(a)) {
                // Horizon's front faces wind counter-clockwise seen from outside
                Some(a) => 1 + a * 2 + usize::from(n[a] > 0),
                None => 0,
            }
        };
        let quads = self.solid.len() / 4;
        let mut by: [Vec<u32>; 7] = Default::default();
        for i in 0..quads {
            by[class(&self.solid[i * 4..i * 4 + 4])].push(i as u32);
        }
        let mut out = Vec::with_capacity(self.solid.len());
        for (k, list) in by.iter().enumerate() {
            for &i in list {
                out.extend_from_slice(&self.solid[i as usize * 4..i as usize * 4 + 4]);
            }
            self.groups[k] = (out.len() / 4) as u32;
        }
        self.solid = out;
    }
}

pub struct Scene {
    pub atlas: Atlas,
    pub meshes: Vec<SectionMesh>,
    /// The generated, lit chunks, for the player's World.
    pub chunks: Vec<Chunk>,
    pub assets: Arc<Assets>,
    /// a spot above the ground at the centre, block coordinates
    pub spawn: [i32; 3],
    /// the chunk the window is centred on
    pub centre: [i32; 2],
    /// each biome of the world: its tints (for edits)
    pub tints: crate::blocks::Tints,
    /// the rest of the area, chunk by chunk as the player walks (None in an endless world)
    pub stream: Option<Streamer>,
    /// Vanilla's cave culling (`SectionOcclusionGraph`, Horizon's port):
    /// which sections the camera can see into through open faces, from each
    /// section's VisGraph.
    pub occlusion: horizon_render_core::occlusion::Occlusion,
    /// the chunk being read in, a step a frame (`Streamer::begin`)
    pub loading: Option<Loading>,
    /// an endless world's generator and what is meshed (None: a world of a
    /// fixed area, read from its stores, `stream`)
    pub endless: Option<crate::endless::Endless>,
}

/// A reader that keeps count of the time spent in it (the inflating).
struct Timed {
    r: Box<dyn std::io::Read>,
    spent: std::time::Duration,
}
impl std::io::Read for Timed {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let t = std::time::Instant::now();
        let n = self.r.read(buf);
        self.spent += t.elapsed();
        n
    }
}

/// A chunk coming in from flash a step at a time, as NumBlocks makes its
/// chunks one a frame: each step one section's blocks, then one section's
/// light, then one section's mesh, then its VisGraphs and it is done.
/// Nothing of it is in the world until then.
pub struct Loading {
    pub at: (i32, i32),
    chunk: Chunk,
    /// the chunk record (packed sections) while its blocks are read
    packed: Vec<u8>,
    cursor: store::SectionCursor,
    buf: Box<[u32; 4096]>,
    /// the mesh record, opened once the blocks are in
    reader: Option<Timed>,
    lights: Vec<horizon_render_core::chunk::Light>,
    /// the meshes still to read (None: the light first)
    left: Option<u16>,
    meshes: Vec<SectionMesh>,
    /// ms: blocks, light, meshes (of which inflating the mesh record, below)
    pub ms: [u32; 3],
    started: std::time::Instant,
}
/// A chunk's light, a section each (the endless worlds' generator's).
pub fn set_lighting(chunk: &mut Chunk, lights: Vec<horizon_render_core::chunk::Light>) {
    apply_lighting(chunk, lights);
}

/// A chunk read in whole: it, its sections' meshes and VisGraphs.
pub type Loaded = (Chunk, Vec<SectionMesh>, Vec<u64>);

/// Most vertices in one piece of a section's mesh (a busy section is in
/// several, all with its origin): 28 KB, which a heap cut up by play still has.
pub const PIECE: usize = 2048;

/// Byte `plane` of a vertex as `mesh_record` writes it (planes 0-5 the
/// position, 6-9 the texel, 10-12 the colour, 13 the layer).
fn set_plane(v: &mut V, plane: usize, b: u8) {
    fn half(x: &mut u16, high: bool, b: u8) {
        *x = if high { (*x & 0x00FF) | u16::from(b) << 8 } else { (*x & 0xFF00) | u16::from(b) };
    }
    match plane {
        0..=5 => {
            let mut x = v.p[plane / 2] as u16;
            half(&mut x, plane % 2 == 1, b);
            v.p[plane / 2] = x as i16;
        }
        6 | 7 => half(&mut v.u, plane == 7, b),
        8 | 9 => half(&mut v.v, plane == 9, b),
        10..=12 => v.rgb[plane - 10] = b,
        _ => v.lb = b,
    }
}

impl Loading {
    /// The time inflating the mesh record took, ms.
    pub fn inflate_ms(&self) -> u32 {
        self.reader.as_ref().map_or(0, |r| r.spent.as_millis() as u32)
    }
    /// How long since `begin`, ms.
    pub fn age_ms(&self) -> u32 {
        self.started.elapsed().as_millis() as u32
    }
    /// One step; the chunk once it is all read.
    pub fn step(&mut self, stream: &Streamer) -> Result<Option<Loaded>, Error> {
        use horizon_render_core::chunk::Light;
        use std::io::Read;
        let short = |_| -> Error { "short mesh record".into() };
        let t = std::time::Instant::now();
        // the blocks, a section a step
        if self.reader.is_none() {
            let n = self.chunk.sections.len();
            if self.cursor.advance(&self.packed)? {
                let s = self.cursor.next - 1;
                if s < n && self.cursor.palette != [0] {
                    for (b, &id) in self.buf.iter_mut().zip(self.cursor.ids.iter()) {
                        *b = u32::from(id);
                    }
                    Arc::make_mut(&mut self.chunk.sections[s]).blocks = Section::from_blocks(&self.buf);
                }
            } else {
                let biomes = self.cursor.biomes(&self.packed)?;
                for (s, cells) in biomes.chunks_exact(128).enumerate().take(n) {
                    let values: Vec<u32> = cells.chunks_exact(2).map(|c| u32::from(stream.map.get(u16::from_le_bytes([c[0], c[1]]) as usize).copied().unwrap_or(0))).collect();
                    Arc::make_mut(&mut self.chunk.sections[s]).biomes = PalettedContainer::from_values(BIOME_STRATEGY, &values);
                }
                self.packed = Vec::new();
                let (x, z) = self.at;
                let r = stream.meshes.reader(x, z)?.ok_or("a chunk's mesh is missing")?;
                self.reader = Some(Timed { r, spent: std::time::Duration::ZERO });
            }
            self.ms[0] += t.elapsed().as_millis() as u32;
            return Ok(None);
        }
        let r = self.reader.as_mut().unwrap();
        // the light, a section a step
        let Some(left) = self.left else {
            if self.lights.len() < self.chunk.sections.len() {
                let mut byte = [0u8; 1];
                r.read_exact(&mut byte).map_err(short)?;
                match byte[0] {
                    0 => {
                        r.read_exact(&mut byte).map_err(short)?;
                        self.lights.push(Light::Uniform(byte[0]));
                    }
                    _ => {
                        let mut a = Box::new([0u8; 4096]);
                        r.read_exact(&mut a[..]).map_err(short)?;
                        self.lights.push(Light::Full(a));
                    }
                }
            } else {
                apply_lighting(&mut self.chunk, std::mem::take(&mut self.lights));
                // lit as `prepare` lit it: the relighter takes it from here (`lighting.rs`)
                self.chunk.lit = true;
                let mut two = [0u8; 2];
                r.read_exact(&mut two).map_err(short)?;
                self.left = Some(u16::from_le_bytes(two));
            }
            self.ms[1] += t.elapsed().as_millis() as u32;
            return Ok(None);
        };
        // the meshes, a section a step
        if left > 0 {
            let mut head = [0u8; 9];
            r.read_exact(&mut head).map_err(short)?;
            let sy = i32::from(head[0]);
            let (solid, translucent) = (u32::from_le_bytes(head[1..5].try_into().unwrap()) as usize, u32::from_le_bytes(head[5..9].try_into().unwrap()) as usize);
            let n = solid + translucent;
            // the vertices straight into pieces of at most PIECE (a busy
            // section has 40,000: 600 KB in one block, which a heap cut up
            // by play may not have); the planes a few KB at a time
            let pieces = |count: usize| -> Vec<Vec<V>> { (0..count.div_ceil(PIECE)).map(|i| vec![V::default(); (count - i * PIECE).min(PIECE)]).collect() };
            let (mut sp, mut tp) = (pieces(solid), pieces(translucent));
            let mut buf = [0u8; 2048];
            for plane in 0..14 {
                let mut k = 0;
                while k < n {
                    let m = (n - k).min(buf.len());
                    r.read_exact(&mut buf[..m]).map_err(short)?;
                    for (j, &b) in buf[..m].iter().enumerate() {
                        let at = k + j;
                        let v = if at < solid { &mut sp[at / PIECE][at % PIECE] } else { &mut tp[(at - solid) / PIECE][(at - solid) % PIECE] };
                        set_plane(v, plane, b);
                    }
                    k += m;
                }
            }
            let c = &self.chunk;
            let origin = [c.x * 16, c.min_y() + sy * 16, c.z * 16];
            let (mut sp, mut tp) = (sp.into_iter(), tp.into_iter());
            loop {
                let (s, t) = (sp.next(), tp.next());
                if s.is_none() && t.is_none() {
                    break;
                }
                self.meshes.push(SectionMesh::new(origin, s.unwrap_or_default(), t.unwrap_or_default()));
            }
            self.left = Some(left - 1);
            self.ms[2] += t.elapsed().as_millis() as u32;
            return Ok(None);
        }
        // the VisGraphs, and done
        let mut vis = vec![horizon_render_core::mesher::ALL_VISIBLE; self.chunk.sections.len()];
        let mut two = [0u8; 2];
        if r.read_exact(&mut two).is_ok() {
            let n = usize::from(u16::from_le_bytes(two));
            let mut eight = [0u8; 8];
            for v in vis.iter_mut().take(n) {
                r.read_exact(&mut eight).map_err(short)?;
                *v = u64::from_le_bytes(eight);
            }
        }
        self.ms[2] += t.elapsed().as_millis() as u32;
        let chunk = std::mem::replace(&mut self.chunk, Chunk::empty(0, 0));
        Ok(Some((chunk, std::mem::take(&mut self.meshes), vis)))
    }
}

impl Scene {
    /// The world's biomes' names by the render side's id.
    pub fn biome_names(&self) -> std::collections::HashMap<u16, String> {
        match (&self.stream, &self.endless) {
            (Some(s), _) => s.biome_names(),
            (None, Some(e)) => e.names.clone(),
            _ => Default::default(),
        }
    }
    /// The sections of a chunk that came in, into the occlusion graph.
    pub fn sees_through(&mut self, x: i32, z: i32, vis: &[u64]) {
        for (y, &v) in vis.iter().enumerate() {
            self.occlusion.set((x, y as i32, z), v);
        }
    }
    /// The search from the eye (blocks) for this frame: edited sections
    /// first count as open everywhere (only more is drawn, never less).
    pub fn look_from(&mut self, eye: [f64; 3], view_blocks: i32) {
        for m in &mut self.meshes {
            if std::mem::take(&mut m.edited) {
                self.occlusion.set(section_key(m.origin), horizon_render_core::mesher::ALL_VISIBLE);
            }
        }
        let radius = (view_blocks + 15) / 16 + 1;
        self.occlusion.update(glam::DVec3::new(eye[0], eye[1], eye[2]), radius);
    }
}

/// The Nether's lightmap is drawn (`set_nether_light`).
static NETHER_LIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The lightmap of the Nether (true) or the overworld, for meshes and mobs from now on.
pub fn set_nether_light(on: bool) {
    NETHER_LIGHT.store(on, std::sync::atomic::Ordering::Relaxed);
}
static END_LIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The End's lightmap: always bright (`EndEffects.forceBrightLightmap`).
pub fn set_end_light(on: bool) {
    END_LIGHT.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Vanilla's lightmap at noon, roughly: `LightTexture`'s brightness curve
/// over the brighter of sky and block light, 0..=255. In the Nether,
/// `LightTexture.updateLightTexture` as it runs there: no sky, the block
/// light's warm colour, `constantAmbientLight`'s lift towards
/// (0.99, 1.12, 1.0) by a quarter, the default Brightness (0.5) mix with
/// `notGamma`, the 4% towards 0.75; grey as the mean of the three.
pub(crate) fn brightness_table() -> [u32; 16] {
    if END_LIGHT.load(std::sync::atomic::Ordering::Relaxed) {
        // forceBrightLightmap: every light level at full brightness
        return [255; 16];
    }
    if NETHER_LIGHT.load(std::sync::atomic::Ordering::Relaxed) {
        let mut t = [0u32; 16];
        for (l, out) in t.iter_mut().enumerate() {
            let f = l as f32 / 15.0;
            let curve = f / (4.0 - 3.0 * f);
            // getBrightness: lerp(ambientLight 0.1, curve, 1)
            let b = curve + 0.1 * (1.0 - curve);
            // the block light's colour (flicker at its middle, 1.0)
            let rgb = [b, b * ((b * 0.6 + 0.4) * 0.6 + 0.4), b * (b * b * 0.6 + 0.4)];
            let lift = [0.99f32, 1.12, 1.0];
            let mut sum = 0.0;
            for k in 0..3 {
                let mut c = rgb[k] + (lift[k] - rgb[k]) * 0.25;
                c = c.clamp(0.0, 1.0);
                let not_gamma = 1.0 - (1.0 - c).powi(4);
                c += (not_gamma - c) * 0.5;
                c += (0.75 - c) * 0.04;
                sum += c.clamp(0.0, 1.0);
            }
            *out = (sum / 3.0 * 255.0) as u32;
        }
        return t;
    }
    let mut t = [0u32; 16];
    for (l, b) in t.iter_mut().enumerate() {
        let f = l as f32 / 15.0;
        let curve = f / (4.0 - 3.0 * f);
        *b = ((0.1 + 0.9 * curve) * 255.0) as u32;
    }
    t
}

pub(crate) fn convert(vertices: &[TerrainVertex], light: &[u32; 16], out: &mut Vec<V>) {
    for (i, t) in vertices.iter().enumerate() {
        let sky = (t.light & 0xFF) as usize >> 4;
        let block = (t.light >> 8) as usize >> 4;
        let k = light[sky.max(block).min(15)];
        let c = t.color;
        let scale = |ch: u32| ((ch & 0xFF) * k / 255) as u8;
        let [u, v] = t.uv_raw();
        out.push(V {
            p: t.pos.map(|x| (x * 1024.0) as i16),
            // UV_STEPS (32768) per sprite, 16 texels per sprite: 1/2048 per texel
            u: (u >> 3).min(u16::MAX),
            v: (v >> 3).min(u16::MAX),
            rgb: [scale(c), scale(c >> 8), scale(c >> 16)],
            // a quad's vertices share one layer (Horizon's mesher gives every vertex of it the same)
            lb: layer_byte(vertices[i & !3].layer, i),
        });
    }
}

/// The world file before the chunk store (`store.rs`): "HZWORLD2", u32
/// radius, i32 centre chunk x z, i32 spawn target column x z, the
/// generator's biome names (u32 count, u16 length + bytes each), then per
/// chunk (z rows of x) i32 x, z and per section a u8 (1 = has blocks), 4096
/// u16 block states when it has, 64 u16 generator biome ids (4x4x4 cells);
/// "END!" closes it. Its chunks were all decorated.
const WORLD_MAGIC: &[u8; 8] = b"HZWORLD2";

/// An older world's file made into a chunk store in its place: each chunk as
/// a decorated proto chunk record (its heightmaps are made again from the
/// blocks when it is loaded). Nothing changes when `path` isn't one.
fn convert_legacy(path: &std::path::Path) -> Result<(), Error> {
    use std::io::Read;
    let Ok(file) = std::fs::File::open(path) else { return Ok(()) };
    let mut r = std::io::BufReader::with_capacity(32 << 10, file);
    let mut magic = [0u8; 8];
    if r.read_exact(&mut magic).is_err() || &magic != WORLD_MAGIC {
        return Ok(());
    }
    let mut b4 = [0u8; 4];
    let mut i32_ = |r: &mut std::io::BufReader<std::fs::File>| -> std::io::Result<i32> {
        r.read_exact(&mut b4)?;
        Ok(i32::from_le_bytes(b4))
    };
    let radius = i32_(&mut r)?;
    let _centre = [i32_(&mut r)?, i32_(&mut r)?];
    let target = [i32_(&mut r)?, i32_(&mut r)?];
    let mut names = Vec::new();
    for _ in 0..i32_(&mut r)? {
        let mut n = [0u8; 2];
        r.read_exact(&mut n)?;
        let mut name = vec![0; u16::from_le_bytes(n) as usize];
        r.read_exact(&mut name)?;
        names.push(String::from_utf8(name).map_err(|_| "bad biome name")?);
    }
    let tmp = path.with_file_name("chunks.new.tns");
    let mut store = Store::create(&tmp, target, names)?;
    let empty = Chunk::empty(0, 0);
    let (min_y, sections) = (empty.min_y(), empty.sections.len());
    let side = radius * 2 + 1;
    for _ in 0..side * side {
        let (x, z) = (i32_(&mut r)?, i32_(&mut r)?);
        // ProtoChunk::nspire_save's layout
        let mut raw = Vec::with_capacity(16 + sections * (8192 + 128) + 13);
        for v in [x, z, min_y, sections as i32 * 16] {
            raw.extend(v.to_le_bytes());
        }
        let mut cells = Vec::with_capacity(sections * 128);
        let mut row = vec![0u8; 8192];
        let mut cell = [0u8; 128];
        for _ in 0..sections {
            let mut flag = [0u8];
            r.read_exact(&mut flag)?;
            if flag[0] == 1 {
                r.read_exact(&mut row)?;
                raw.extend(&row);
            } else {
                // all air (state 0)
                raw.extend(std::iter::repeat_n(0u8, 8192));
            }
            r.read_exact(&mut cell)?;
            cells.extend(cell);
        }
        raw.extend(cells);
        // no heightmaps (u16::MAX each), stage FEATURES: decorated
        for _ in 0..6 {
            raw.extend(u16::MAX.to_le_bytes());
        }
        raw.push(horizon_world::worldgen::terrain::PreLightChunkStage::Features as u8);
        store.put(x, z, &raw)?;
    }
    drop(r);
    drop(store);
    store::replace(&tmp, path)?;
    Ok(())
}

/// The chunks of the (2r+1)² window around `centre`, z rows of x.
fn window(centre: [i32; 2], radius: i32) -> Vec<(i32, i32)> {
    (centre[1] - radius..=centre[1] + radius).flat_map(|z| (centre[0] - radius..=centre[0] + radius).map(move |x| (x, z))).collect()
}

/// zlib's level for the chunk records: past 6 they shrink by 1.7% for four
/// times the time (a twelfth of making a world, at 10).
const CHUNK_LEVEL: u8 = 6;

/// The chunks held while playing: the (2r+1)² around the player's.
pub const WINDOW: i32 = 1;
/// The area's meshes and light, beside the chunk store.
pub const MESHES_FILE: &str = "meshes.tns";
/// The mesh store's record of the area's biomes: the render side's id of
/// each generator biome, and each one's grass, foliage and water tint.
const META: (i32, i32) = (i32::MIN, i32::MIN);

/// A world's area: `size` chunks a side around the spawn's chunk, all of it
/// made when the world is first opened (`prepare`); the player walks inside
/// it while its chunks come and go from flash (`Streamer`). Not vanilla's
/// endless world: the calculator can't generate as fast as one walks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    /// its lowest chunk x z
    pub min: [i32; 2],
    pub size: i32,
}
impl Area {
    pub fn around(target: [i32; 2], size: i32) -> Self {
        let size = size.max(1);
        Self { min: [target[0].div_euclid(16) - size / 2, target[1].div_euclid(16) - size / 2], size }
    }
    pub fn contains(&self, x: i32, z: i32) -> bool {
        (self.min[0]..self.min[0] + self.size).contains(&x) && (self.min[1]..self.min[1] + self.size).contains(&z)
    }
    /// Its chunks with `border` more around, z rows of x.
    fn chunks(&self, border: i32) -> Vec<(i32, i32)> {
        let [x0, z0] = self.min;
        let n = self.size + border;
        (z0 - border..z0 + n).flat_map(|z| (x0 - border..x0 + n).map(move |x| (x, z))).collect()
    }
    /// Its chunks in strips `width` wide, each z rows of x: a pass that
    /// needs every chunk's neighbours holds few of them at a time.
    fn strips(&self, width: i32) -> Vec<(i32, i32)> {
        let [x0, z0] = self.min;
        let mut out = Vec::with_capacity((self.size * self.size) as usize);
        for sx in (0..self.size).step_by(width as usize) {
            for z in z0..z0 + self.size {
                for x in x0 + sx..x0 + (sx + width).min(self.size) {
                    out.push((x, z));
                }
            }
        }
        out
    }
    /// The blocks it spans: min x, min z, max x, max z (exclusive).
    pub fn bounds(&self) -> [f64; 4] {
        let [x0, z0] = self.min.map(|v| f64::from(v * 16));
        let n = f64::from(self.size * 16);
        [x0, z0, x0 + n, z0 + n]
    }
}

fn bar(log: &mut dyn FnMut(&str), done: &mut usize, n: usize, total: usize) {
    *done += n;
    log(&format!("making the world {}/{}", (*done).min(total), total));
}

/// A chunk from the store, its biomes as the render side's ids (`map`: by
/// the generator's), unlit.
fn read_chunk(store: &Store, x: i32, z: i32, map: &[u16]) -> Result<Chunk, Error> {
    // straight from the packed record, a section at a time
    let packed = store.get_bytes(x, z)?.ok_or("a chunk of the world is missing")?;
    let mut chunk = Chunk::empty(x, z);
    let n = chunk.sections.len();
    let mut buf = Box::new([0u32; 4096]);
    let biomes = store::packed_sections(&packed, |s, palette, ids| {
        if s < n && palette != [0] {
            for (b, &id) in buf.iter_mut().zip(ids.iter()) {
                *b = u32::from(id);
            }
            Arc::make_mut(&mut chunk.sections[s]).blocks = Section::from_blocks(&buf);
        }
    })?;
    for (s, cells) in biomes.chunks_exact(128).enumerate().take(n) {
        let values: Vec<u32> = cells.chunks_exact(2).map(|c| u32::from(map.get(u16::from_le_bytes([c[0], c[1]]) as usize).copied().unwrap_or(0))).collect();
        Arc::make_mut(&mut chunk.sections[s]).biomes = PalettedContainer::from_values(BIOME_STRATEGY, &values);
    }
    Ok(chunk)
}

/// A meshed chunk as the mesh store keeps it: per section its light (u8 0
/// and the one value, or u8 1 and 4096 bytes), then u16 the meshed
/// sections, each u8 its index, u32 solid and u32 translucent vertex counts
/// and the vertices (`V`, 14 bytes) in planes: every vertex's first byte,
/// then every one's second, and so on, which zlib packs far tighter.
///
/// Handed to `out` a piece at a time (the store compresses them as they
/// come): never the whole record in one block.
fn mesh_record(chunk: &Chunk, meshes: &[SectionMesh], vis: &[u64], out: &mut dyn FnMut(&[u8])) {
    use horizon_render_core::chunk::Light;
    for s in &chunk.sections {
        match &s.light {
            Light::Uniform(v) => out(&[0, *v]),
            Light::Full(a) => {
                out(&[1]);
                out(&a[..]);
            }
        }
    }
    out(&(meshes.len() as u16).to_le_bytes());
    let mut plane_bytes = Vec::new();
    for m in meshes {
        let mut head = [0u8; 9];
        head[0] = ((m.origin[1] - chunk.min_y()) / 16) as u8;
        head[1..5].copy_from_slice(&(m.solid.len() as u32).to_le_bytes());
        head[5..9].copy_from_slice(&(m.translucent.len() as u32).to_le_bytes());
        out(&head);
        let bytes = |v: &V| -> [u8; 14] {
            let [x, y, z] = v.p.map(i16::to_le_bytes);
            let (u, w) = (v.u.to_le_bytes(), v.v.to_le_bytes());
            [x[0], x[1], y[0], y[1], z[0], z[1], u[0], u[1], w[0], w[1], v.rgb[0], v.rgb[1], v.rgb[2], v.lb]
        };
        for plane in 0..14 {
            plane_bytes.clear();
            plane_bytes.extend(m.solid.iter().chain(&m.translucent).map(|v| bytes(v)[plane]));
            out(&plane_bytes);
        }
    }
    // each section's VisGraph (which faces its open blocks connect), for the
    // occlusion graph; worlds meshed before have none (open everywhere)
    out(&(vis.len() as u16).to_le_bytes());
    for v in vis {
        out(&v.to_le_bytes());
    }
}

/// `mesh_record` undone, read a piece at a time from `r`: the light into
/// `chunk`, its meshes out. The largest block it needs is one section's.
fn read_mesh_record(r: &mut dyn std::io::Read, chunk: &mut Chunk) -> Result<(Vec<SectionMesh>, Vec<u64>), Error> {
    use horizon_render_core::chunk::Light;
    let short = |_| -> Error { "short mesh record".into() };
    let mut byte = [0u8; 1];
    let mut lights = Vec::with_capacity(chunk.sections.len());
    for _ in 0..chunk.sections.len() {
        r.read_exact(&mut byte).map_err(short)?;
        match byte[0] {
            0 => {
                r.read_exact(&mut byte).map_err(short)?;
                lights.push(Light::Uniform(byte[0]));
            }
            _ => {
                let mut a = Box::new([0u8; 4096]);
                r.read_exact(&mut a[..]).map_err(short)?;
                lights.push(Light::Full(a));
            }
        }
    }
    apply_lighting(chunk, lights);
    // lit as `prepare` lit it: the relighter takes it from here (`lighting.rs`)
    chunk.lit = true;
    let mut two = [0u8; 2];
    r.read_exact(&mut two).map_err(short)?;
    let n = u16::from_le_bytes(two);
    let mut out = Vec::with_capacity(n as usize);
    let mut planes = Vec::new();
    for _ in 0..n {
        let mut head = [0u8; 9];
        r.read_exact(&mut head).map_err(short)?;
        let sy = i32::from(head[0]);
        let (solid, translucent) = (u32::from_le_bytes(head[1..5].try_into().unwrap()) as usize, u32::from_le_bytes(head[5..9].try_into().unwrap()) as usize);
        let n = solid + translucent;
        planes.clear();
        planes.resize(n * 14, 0);
        r.read_exact(&mut planes).map_err(short)?;
        let mut all = (0..n).map(|k| {
            let v = |plane: usize| planes[plane * n + k];
            let i = |plane: usize| i16::from_le_bytes([v(plane), v(plane + 1)]);
            V {
                p: [i(0), i(2), i(4)],
                u: u16::from_le_bytes([v(6), v(7)]),
                v: u16::from_le_bytes([v(8), v(9)]),
                rgb: [v(10), v(11), v(12)],
                lb: v(13),
            }
        });
        let solid: Vec<V> = all.by_ref().take(solid).collect();
        let translucent: Vec<V> = all.collect();
        out.push(SectionMesh::new([chunk.x * 16, chunk.min_y() + sy * 16, chunk.z * 16], solid, translucent));
    }
    let mut vis = vec![horizon_render_core::mesher::ALL_VISIBLE; chunk.sections.len()];
    if r.read_exact(&mut two).is_ok() {
        let n = usize::from(u16::from_le_bytes(two));
        let mut eight = [0u8; 8];
        for v in vis.iter_mut().take(n) {
            r.read_exact(&mut eight).map_err(short)?;
            *v = u64::from_le_bytes(eight);
        }
    }
    Ok((out, vis))
}

/// Makes what the world's area lacks, Horizon all the way, so that playing
/// never generates: every chunk of it decorated (with a border of terrain
/// the decoration reaches into), then lit and meshed into the mesh store.
/// A new world first finds where it spawns. `log` gets "making the world
/// k/n" as it goes; an old world (an earlier, smaller one) is only made up.
///
/// The generator's terrain tables, its decoration tables and the render
/// tables don't fit in the calculator's memory together, so each pass has
/// its own: the terrain into the store; the decoration in strips three
/// chunks wide (a chunk is kept while a later decoration in reach may write
/// into it, else parked in a scratch file, zlib needing memory the tables
/// hold), then zlib'd into the store; light and meshes in strips four wide.
fn prepare(paths: &Paths, assets: &Assets, size: i32, seed: i64, log: &mut dyn FnMut(&str)) -> Result<Area, Error> {
    use horizon_world::worldgen::generator::ProtoChunk;
    use std::collections::HashMap;
    convert_legacy(&paths.world)?;
    let decorate = horizon_core::nspire_fs::exists(&paths.worldgen.join("features.json"));
    let meshes_path = paths.world.with_file_name(MESHES_FILE);
    let mut store = if store::is_store(&paths.world) { Some(Store::open(&paths.world)?) } else { None };
    let mut meshes = if store.is_some() && store::is_store(&meshes_path) { Some(Store::open(&meshes_path)?) } else { None };
    // what is left: terrain (and the border the decoration reaches), the
    // decoration, and the meshes (all again when a chunk is decorated now:
    // its neighbours' meshes see into it)
    let plan = |s: &Store, m: Option<&Store>| {
        let area = Area::around(s.target, size);
        let terrain: Vec<(i32, i32)> = area.chunks(i32::from(decorate)).into_iter().filter(|&(x, z)| !s.has(x, z)).collect();
        let decoration: Vec<(i32, i32)> =
            if decorate { area.strips(3).into_iter().filter(|&(x, z)| !s.is_decorated(x, z)).collect() } else { Vec::new() };
        let all = !decoration.is_empty() || m.is_none();
        let mesh: Vec<(i32, i32)> = area.chunks(0).into_iter().filter(|&(x, z)| all || !m.is_some_and(|m| m.has(x, z))).collect();
        let total = terrain.len() * 3 + decoration.len() * 2 + mesh.len() * 2;
        (area, terrain, decoration, mesh, total)
    };
    let mut todo = store.as_ref().map(|s| plan(s, meshes.as_ref()));
    let mut done = 0;

    // 1. terrain (and, for a new world, where it spawns)
    if todo.as_ref().is_none_or(|t| !t.1.is_empty()) {
        let data = GeneratorData::load_terrain(&paths.worldgen, assets.registry)?;
        log("generator data");
        let names: Vec<String> = data.biome_names().iter().map(|n| n.to_string()).collect();
        let generator = OverworldGenerator::without_structures(data, seed)?;
        if store.is_none() {
            // NoiseSpawnFinder: a new world is made around where vanilla spawns
            let [sx, sz] = generator.spawn_position()?;
            store = Some(Store::create(&paths.world, [sx, sz], names)?);
            meshes = None;
            todo = Some(plan(store.as_ref().unwrap(), None));
        }
        let store = store.as_mut().unwrap();
        let (_, terrain, _, _, total) = todo.as_ref().unwrap();
        let mut worker = generator.worker();
        log("generator");
        // terrain records are written again once decorated: zlib's quickest
        // level for them (a decoration reaches every chunk of the border too)
        store.level = if decorate { 1 } else { CHUNK_LEVEL };
        for &(x, z) in terrain {
            let mut w = store::Packer::new();
            worker.generate_proto(ChunkPos::new(x, z))?.nspire_save(&mut w)?;
            store.put_packed(x, z, &w.finish()?)?;
            bar(log, &mut done, 3, *total);
        }
    }
    let store = store.as_mut().unwrap();
    store.level = CHUNK_LEVEL;
    let (area, _, decoration, mesh, total) = todo.unwrap();

    // 2. decoration
    if !decoration.is_empty() {
        meshes = None;
        let data = GeneratorData::load_decoration(&paths.worldgen, assets.registry)?;
        let generator = OverworldGenerator::without_structures(data, seed)?;
        let mut worker = generator.worker();
        log("decoration generator");
        // the decorations each chunk takes part in, in order
        let mut uses: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        for (k, &(x, z)) in decoration.iter().enumerate() {
            for dz in -1..=1 {
                for dx in -1..=1 {
                    uses.entry((x + dx, z + dz)).or_default().push(k);
                }
            }
        }
        // A chunk stays while the next decoration it is in comes within a
        // few (the strip's next rows); one the strip beside needs again only
        // later is parked: holding the whole column beside a strip was 23
        // chunks of ~190 KB, too many for the calculator.
        const SOON: usize = 3;
        let scratch_path = paths.world.with_file_name("decorated.tns");
        let mut scratch = store::Scratch::create(&scratch_path)?;
        let mut loaded: HashMap<(i32, i32), ProtoChunk> = HashMap::new();
        for (k, &(x, z)) in decoration.iter().enumerate() {
            for dz in -1..=1 {
                for dx in -1..=1 {
                    let p = (x + dx, z + dz);
                    if loaded.contains_key(&p) {
                        continue;
                    }
                    // read a section at a time: no block the size of a whole chunk
                    let packed = match scratch.get_packed(p.0, p.1)? {
                        Some(b) => b,
                        None => store.get_bytes(p.0, p.1)?.ok_or("a chunk the store should have is missing")?,
                    };
                    loaded.insert(p, ProtoChunk::nspire_load(generator.data(), &mut store::Unpacker::new(&packed)?)?);
                }
            }
            let mut region: [ProtoChunk; 9] = std::array::from_fn(|i| loaded.remove(&(x + i as i32 % 3 - 1, z + i as i32 / 3 - 1)).unwrap());
            worker.decorate(&mut region)?;
            for (i, chunk) in region.into_iter().enumerate() {
                loaded.insert((x + i as i32 % 3 - 1, z + i as i32 / 3 - 1), chunk);
            }
            bar(log, &mut done, 1, total);
            // parked once its next decoration is more than a few away
            let next = |p: &(i32, i32)| uses[p].iter().copied().find(|&u| u > k);
            let mut gone: Vec<(i32, i32)> = loaded.keys().copied().filter(|p| next(p).is_none_or(|u| u > k + SOON)).collect();
            gone.sort_by_key(|&(px, pz)| (pz, px));
            for p in gone {
                let mut w = store::Packer::new();
                loaded.remove(&p).unwrap().nspire_save(&mut w)?;
                scratch.put_packed(p.0, p.1, &w.finish()?)?;
            }
        }
        drop(worker);
        drop(generator);
        // zlib'd into the store with the generator gone
        let (n, mut parked) = (decoration.len(), 0);
        scratch.commit(store, &mut || {
            parked += 1;
            if parked <= n {
                bar(log, &mut done, 1, total);
            }
        })?;
        let _ = std::fs::remove_file(&scratch_path);
        // the terrain's quick records are all replaced now
        store.compact_all()?;
        log("decorated");
    }

    // 3. light and meshes
    if !mesh.is_empty() {
        let mut out = match meshes {
            Some(m) => m,
            None => Store::create(&meshes_path, store.target, Vec::new())?,
        };
        // past 6 zlib gains a thousandth here for five times the time
        out.level = 6;
        // the lighting's scratch first, in one go (~3.5 MiB in three blocks):
        // later the heap has the room but not in pieces that big
        horizon_render_core::light::nspire_reserve_scratch(24);
        // and the mesher's buffers, kept from section to section
        let mut mesh_bufs = horizon_render_core::mesher::NspireMeshBuffers::with_capacity(32_768);
        // only the models of the block states the area has (a few hundred of
        // 35,723): their faces are most of the render tables' memory
        let mut keep = vec![false; 65536];
        for (x, z) in area.chunks(0) {
            let packed = store.get_bytes(x, z)?.ok_or("a chunk of the world is missing")?;
            store::packed_sections(&packed, |_, palette, _| palette.iter().for_each(|&id| keep[usize::from(id)] = true))?;
        }
        let mut pack = horizon_core::pack::Reader::from_read(std::io::BufReader::with_capacity(16 << 10, horizon_core::nspire_fs::open(&paths.pack)?));
        let render = Arc::new(RenderAssets::nspire_unpack_for(&mut pack, Some(&|id| keep.get(id).copied().unwrap_or(false)))?);
        drop(keep);
        log("render assets");
        let light = LightTables::nspire_unpack(&mut pack)?;
        // MeshTables built on the PC: the block facts they need never load here
        let tables = MeshTables::nspire_unpack(&mut pack)?;
        let visibility = tables.visibility.clone();
        drop(pack);
        log("block tables");
        let biomes = Biomes::load(&paths.root)?;
        // the biomes as the render side's ids, and their tints (at the area's middle)
        let map: Vec<u16> = store.biome_names.iter().map(|n| biomes.id(n)).collect();
        let mut meta = Vec::new();
        meta.extend((map.len() as u16).to_le_bytes());
        map.iter().for_each(|id| meta.extend(id.to_le_bytes()));
        let [x0, z0, x1, z1] = area.bounds();
        let (mx, mz) = ((x0 + x1) / 2.0, (z0 + z1) / 2.0);
        let mut ids = map.clone();
        ids.sort_unstable();
        ids.dedup();
        meta.extend((ids.len() as u16).to_le_bytes());
        for id in ids {
            let b = biomes.get(id);
            meta.extend(id.to_le_bytes());
            for t in [biomes.grass(id, mx, mz), b.foliage, b.water] {
                meta.extend((t & 0xFF_FFFF).to_le_bytes());
            }
        }
        // then (horizon-nspire's own, "BIO2") plains' id and each biome's
        // tints as Horizon's `BiomeInfo` has them, so an edit is tinted the
        // way the mesher tints (`BlockModels::tint_at`)
        meta.extend(b"BIO2");
        let plains = biomes.id("minecraft:plains");
        meta.extend(plains.to_le_bytes());
        let mut all = map.clone();
        all.push(plains);
        all.sort_unstable();
        all.dedup();
        meta.extend((all.len() as u16).to_le_bytes());
        for id in all {
            let b = biomes.get(id);
            meta.extend(id.to_le_bytes());
            for t in [b.grass, b.foliage, b.dry_foliage, b.water] {
                meta.extend((t & 0xFF_FFFF).to_le_bytes());
            }
            meta.push(match b.modifier {
                horizon_render_core::biome::GrassModifier::None => 0,
                horizon_render_core::biome::GrassModifier::DarkForest => 1,
                horizon_render_core::biome::GrassModifier::Swamp => 2,
            });
        }
        out.put_bytes(META.0, META.1, 0, &meta)?;
        let mut mesher = Mesher {
            nether_shading: false,
            shader_pack_lighting: false,
            assets,
            render: &render,
            tables: &tables,
            biomes: &biomes,
            visibility,
            zoom: BiomeZoom::new(0),
            blend_radius: 0,
            smooth_lighting: true,
            cutout_leaves: true,
        };
        let table = brightness_table();
        let todo: std::collections::HashSet<(i32, i32)> = mesh.iter().copied().collect();
        // chunks of the strip and around it, lit once their neighbours are here
        let mut cache: HashMap<(i32, i32), (Chunk, bool)> = HashMap::new();
        fn region(cache: &HashMap<(i32, i32), (Chunk, bool)>, area: Area, x: i32, z: i32) -> [[Option<&Chunk>; 3]; 3] {
            let mut r = [[None; 3]; 3];
            for (dz, row) in r.iter_mut().enumerate() {
                for (dx, c) in row.iter_mut().enumerate() {
                    let p = (x + dx as i32 - 1, z + dz as i32 - 1);
                    *c = if area.contains(p.0, p.1) { cache.get(&p).map(|e| &e.0) } else { None };
                }
            }
            r
        }
        const STRIP: i32 = 4;
        for sx in (0..area.size).step_by(STRIP as usize) {
            cache.clear();
            let (x0, x1) = (area.min[0] + sx, area.min[0] + (sx + STRIP).min(area.size));
            for z in area.min[1]..area.min[1] + area.size {
                let row: Vec<(i32, i32)> = (x0..x1).map(|x| (x, z)).filter(|p| todo.contains(p)).collect();
                // the row's neighbours lit, and theirs read for that
                for &(x, z) in &row {
                    for dz in -1..=1 {
                        for dx in -1..=1 {
                            let p = (x + dx, z + dz);
                            if !area.contains(p.0, p.1) || cache.get(&p).is_some_and(|e| e.1) {
                                continue;
                            }
                            for ez in -1..=1 {
                                for ex in -1..=1 {
                                    let q = (p.0 + ex, p.1 + ez);
                                    if area.contains(q.0, q.1) && !cache.contains_key(&q) {
                                        cache.insert(q, (read_chunk(store, q.0, q.1, &map)?, false));
                                    }
                                }
                            }
                            let lit = light_chunk(&region(&cache, area, p.0, p.1), &light, true);
                            let e = cache.get_mut(&p).unwrap();
                            apply_lighting(&mut e.0, lit);
                            e.1 = true;
                        }
                    }
                }
                for &(x, z) in &row {
                    let r = region(&cache, area, x, z);
                    let c = r[1][1].unwrap();
                    let mut sections = Vec::new();
                    let mut vis = Vec::with_capacity(c.sections.len());
                    for sy in 0..c.sections.len() as i32 {
                        let m = mesher.nspire_mesh_into(&r, sy, &mut mesh_bufs);
                        vis.push(m.visibility);
                        if m.solid.is_empty() && m.translucent.is_empty() {
                            continue;
                        }
                        let mut s = SectionMesh {
                            origin: [c.x * 16, c.min_y() + sy * 16, c.z * 16],
                            solid: Vec::with_capacity(m.solid.len()),
                            translucent: Vec::with_capacity(m.translucent.len()),
                            groups: [0; 7],
                            edited: false,
                        };
                        convert(&m.solid, &table, &mut s.solid);
                        convert(&m.translucent, &table, &mut s.translucent);
                        sections.push(s);
                    }
                    out.put_with(x, z, 0, |w| {
                        mesh_record(c, &sections, &vis, w);
                        Ok(())
                    })?;
                    bar(log, &mut done, 2, total);
                }
                // no later row needs the ones above the last
                cache.retain(|&(_, cz), _| cz >= z);
            }
        }
        drop(cache);
        drop(mesher);
        out.compact()?;
        log("meshed");
    }
    // the light engine's and the generator's scratch (~3 MiB after making a
    // world) isn't needed while playing: edits aren't lit again
    release_scratch();
    // but the palette table is (every chunk read in builds palettes): made
    // whole now, in the room just freed, not later in a heap cut up by play
    horizon_core::paletted::nspire_reserve_scratch(assets.registry.len());
    Ok(area)
}

/// The area's chunks as the player walks: read from the stores, lit and
/// meshed as `prepare` made them.
pub struct Streamer {
    chunks: Store,
    meshes: Store,
    pub area: Area,
    /// the render side's biome id of each of the generator's
    map: Vec<u16>,
}
impl Streamer {
    /// The stores of `paths.world`, and the area's biome tints.
    fn open(paths: &Paths, area: Area) -> Result<(Self, crate::blocks::Tints), Error> {
        let chunks = Store::open(&paths.world)?;
        let meshes = Store::open(&paths.world.with_file_name(MESHES_FILE))?;
        let meta = meshes.get_bytes(META.0, META.1)?.ok_or("the world's biomes are missing")?;
        let short = || -> Error { "short biome record".into() };
        let u16_ = |at: usize| meta.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or_else(short);
        let u32_ = |at: usize| meta.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or_else(short);
        let n = usize::from(u16_(0)?);
        let map = (0..n).map(|i| u16_(2 + i * 2)).collect::<Result<Vec<_>, _>>()?;
        let mut at = 2 + n * 2;
        let mut tints = crate::blocks::Tints::default();
        for _ in 0..u16_(at)? {
            // a world from before "BIO2": its grass at the area's middle, no dry foliage of its own
            let (grass, foliage, water) = (u32_(at + 4)?, u32_(at + 8)?, u32_(at + 12)?);
            tints.of.insert(u16_(at + 2)?, crate::blocks::Colours { grass, modifier: 0, foliage, dry: foliage, water });
            at += 14;
        }
        at += 2;
        if meta.get(at..at + 4) == Some(b"BIO2") {
            tints.plains = Some(u16_(at + 4)?);
            let n = u16_(at + 6)?;
            at += 8;
            for _ in 0..n {
                let modifier = *meta.get(at + 18).ok_or_else(short)?;
                let c = crate::blocks::Colours { grass: u32_(at + 2)?, foliage: u32_(at + 6)?, dry: u32_(at + 10)?, water: u32_(at + 14)?, modifier };
                tints.of.insert(u16_(at)?, c);
                at += 19;
            }
        }
        Ok((Self { chunks, meshes, area, map }, tints))
    }

    /// The world's biomes' names by the render side's id.
    pub fn biome_names(&self) -> std::collections::HashMap<u16, String> {
        self.map.iter().zip(&self.chunks.biome_names).map(|(&id, name)| (id, name.clone())).collect()
    }

    /// The column the world spawns at.
    pub fn target(&self) -> [i32; 2] {
        self.chunks.target
    }

    /// A chunk of the area, lit, its sections' meshes and VisGraphs.
    pub fn load(&self, x: i32, z: i32) -> Result<(Chunk, Vec<SectionMesh>, Vec<u64>), Error> {
        let mut l = self.begin(x, z)?;
        loop {
            if let Some(done) = l.step(self)? {
                return Ok(done);
            }
        }
    }
    /// A chunk's reading begun: its blocks read, its mesh record opened.
    pub fn begin(&self, x: i32, z: i32) -> Result<Loading, Error> {
        let started = std::time::Instant::now();
        let packed = self.chunks.get_bytes(x, z)?.ok_or("a chunk of the world is missing")?;
        let cursor = store::SectionCursor::new(&packed)?;
        let blocks = started.elapsed().as_millis() as u32;
        Ok(Loading {
            at: (x, z),
            chunk: Chunk::empty(x, z),
            packed,
            cursor,
            buf: Box::new([0u32; 4096]),
            reader: None,
            lights: Vec::new(),
            left: None,
            meshes: Vec::new(),
            ms: [blocks, 0, 0],
            started,
        })
    }
}

/// Frees Horizon's assets for good, with the block registry `Assets::load`
/// leaks on purpose (`Box::leak`, so that worlds can borrow it as
/// `&'static`), and the uniform sections the chunks share. Only when these
/// are the last handle on the assets, which is so once a world is closed:
/// every chunk, generator and simulation that borrows the registry belongs to
/// the world. Otherwise nothing is freed and the assets come back.
pub fn release_assets(assets: Arc<Assets>) -> Result<(), Arc<Assets>> {
    let assets = Arc::try_unwrap(assets)?;
    let registry = assets.registry as *const horizon_world::registry::BlockRegistry as *mut horizon_world::registry::BlockRegistry;
    let states = assets.registry.len();
    drop(assets);
    // SAFETY: made by `Box::leak(Box::new(..))` in `Assets::load`; the assets
    // were its last user, and nothing of a world that borrowed it is left.
    unsafe { drop(Box::from_raw(registry)) };
    // the shared uniform sections (`chunk::share_uniform`); the next world's
    // assets set the same palette again
    horizon_render_core::chunk::set_block_states(states);
    Ok(())
}

/// The scratch space Horizon keeps between uses (lighting's, generation's
/// densities, the palette table: ~3.5 MiB after a world), given back once a
/// world is closed; the next world makes it again.
pub fn release_scratch() {
    store::release_compressor();
    horizon_render_core::light::nspire_release_scratch();
    horizon_render_core::light::nspire_release_queues();
    horizon_world::worldgen::terrain::nspire_release_scratch();
    horizon_core::paletted::nspire_release_scratch();
}

/// The world opened: its area (`size` chunks a side) made where it isn't
/// yet (`prepare`), then the chunks around `centre` (the spawn's when None
/// or outside the area) read in, lit and meshed as they were made; `log`
/// gets a line per step.
/// `assets`: ones already loaded, if any (the title frees them between
/// worlds, `release_assets`).
pub fn build(
    paths: &Paths,
    size: i32,
    seed: i64,
    centre: Option<[i32; 2]>,
    assets: Option<Arc<Assets>>,
    log: &mut dyn FnMut(&str),
) -> Result<Scene, Error> {
    let assets = match assets {
        Some(a) => a,
        None => Arc::new(Assets::load(&paths.root)?),
    };
    log("assets");
    let area = prepare(paths, &assets, size, seed, log)?;
    let (stream, tints) = Streamer::open(paths, area)?;
    let target = stream.target();
    let centre = centre.filter(|c| area.contains(c[0], c[1])).unwrap_or([target[0].div_euclid(16), target[1].div_euclid(16)]);
    let mut chunks = Vec::new();
    let mut meshes = Vec::new();
    let mut occlusion = horizon_render_core::occlusion::Occlusion::new(MIN_Y, SECTIONS);
    for (x, z) in window(centre, WINDOW) {
        if area.contains(x, z) {
            let (c, m, vis) = stream.load(x, z)?;
            for (y, &v) in vis.iter().enumerate() {
                occlusion.set((x, y as i32, z), v);
            }
            chunks.push(c);
            meshes.extend(m);
        }
    }
    log("world");
    let atlas = Atlas::parse(&horizon_core::nspire_fs::read(&paths.atlas)?)?;

    // spawn on dry land nearest the target (vanilla looks for a column whose
    // top is solid ground, not water); the target's surface if all is sea
    let top = |x: i32, z: i32| -> Option<(i32, bool)> {
        let c = chunks.iter().find(|c| c.x == x.div_euclid(16) && c.z == z.div_euclid(16))?;
        let (lx, lz) = (x.rem_euclid(16), z.rem_euclid(16));
        let y = (c.min_y()..c.max_y()).rev().find(|&y| c.get(lx, y, lz) != 0)?;
        let id = horizon_world::registry::BlockStateId(c.get(lx, y, lz));
        let name = assets.registry.state(id).map(|s| s.name.as_str());
        Some((y, !matches!(name, Some("minecraft:water" | "minecraft:lava" | "minecraft:bubble_column"))))
    };
    let mut columns: Vec<(i32, i32)> = chunks.iter().flat_map(|c| (0..256).map(move |i| (c.x * 16 + i % 16, c.z * 16 + i / 16))).collect();
    let [tx, tz] = target;
    columns.sort_by_key(|&(x, z)| (x - tx) * (x - tx) + (z - tz) * (z - tz));
    let spawn = columns
        .iter()
        .find_map(|&(x, z)| top(x, z).filter(|t| t.1).map(|(y, _)| [x, y + 1, z]))
        .unwrap_or_else(|| [tx, top(tx, tz).map_or(64, |t| t.0) + 1, tz]);
    Ok(Scene {
        atlas,
        meshes,
        chunks,
        assets,
        spawn,
        centre,
        tints,
        stream: Some(stream),
        occlusion,
        loading: None,
        endless: None,
    })
}

/// An endless world opened: the generator (`endless.rs`) with the render
/// side's biomes and their tints, and the chunks around `centre` (the
/// spawn's when None) made, `radius` chunks around and a ring more. Nothing
/// is meshed yet: `interact::stream` meshes as it goes.
/// The Nether of a world: `build_endless`'s scene with the Nether's
/// generator (nether.rs) in place of the fast one, its chunks (kept in
/// `dim`, the world's `DIM-1`) made as the player goes, none yet.
pub fn build_nether(paths: &Paths, seed: i64, dim: &std::path::Path, centre: [i32; 2], radius: i32, assets: Option<Arc<Assets>>, log: &mut dyn FnMut(&str)) -> Result<Scene, Error> {
    let mut scene = build_endless_with(paths, seed, Some(centre), radius, assets, false, log)?;
    let nether = crate::nether::NetherGen::open(&paths.root, dim, seed, scene.assets.registry)?;
    log("nether generator");
    if let Some(e) = scene.endless.as_mut() {
        e.names = nether.names.clone();
        e.nether = Some(nether);
    }
    scene.spawn = [centre[0] * 16 + 8, 64, centre[1] * 16 + 8];
    Ok(scene)
}

/// The End of a world: `build_endless`'s scene with the End's generator
/// (end.rs) in place of the fast one, its chunks kept in `dim` (`DIM1`).
pub fn build_end(paths: &Paths, seed: i64, dim: &std::path::Path, centre: [i32; 2], radius: i32, assets: Option<Arc<Assets>>, log: &mut dyn FnMut(&str)) -> Result<Scene, Error> {
    let mut scene = build_endless_with(paths, seed, Some(centre), radius, assets, false, log)?;
    let end = crate::end::EndGen::open(&paths.root, dim, seed, scene.assets.registry)?;
    log("end generator");
    if let Some(e) = scene.endless.as_mut() {
        e.names = end.names.clone();
        e.end = Some(end);
        // no structures of the overworld's there
        e.structures = None;
    }
    scene.spawn = crate::end::SPAWN;
    Ok(scene)
}

pub fn build_endless(paths: &Paths, seed: i64, centre: Option<[i32; 2]>, radius: i32, assets: Option<Arc<Assets>>, log: &mut dyn FnMut(&str)) -> Result<Scene, Error> {
    build_endless_with(paths, seed, centre, radius, assets, true, log)
}

fn build_endless_with(paths: &Paths, seed: i64, centre: Option<[i32; 2]>, radius: i32, assets: Option<Arc<Assets>>, make: bool, log: &mut dyn FnMut(&str)) -> Result<Scene, Error> {
    use crate::endless::{BIOME_NAMES, BiomeIds, Endless, Generator};
    let assets = match assets {
        Some(a) => a,
        None => Arc::new(Assets::load(&paths.root)?),
    };
    log("assets");
    let biomes = Biomes::load(&paths.root)?;
    let ids: Vec<u16> = BIOME_NAMES.iter().map(|n| biomes.id(n)).collect();
    let bio = BiomeIds { plains: ids[0], forest: ids[1], birch_forest: ids[2], desert: ids[3], taiga: ids[4], snowy_plains: ids[5], ocean: ids[6], beach: ids[7], stony_peaks: ids[8] };
    let mut tints = crate::blocks::Tints::default();
    tints.plains = Some(bio.plains);
    for &id in &ids {
        let c = biomes.get(id);
        let modifier = match c.modifier {
            horizon_render_core::biome::GrassModifier::None => 0,
            horizon_render_core::biome::GrassModifier::DarkForest => 1,
            horizon_render_core::biome::GrassModifier::Swamp => 2,
        };
        tints.of.insert(id, crate::blocks::Colours { grass: c.grass & 0xFF_FFFF, foliage: c.foliage & 0xFF_FFFF, dry: c.dry_foliage & 0xFF_FFFF, water: c.water & 0xFF_FFFF, modifier });
    }
    drop(biomes);
    let names = ids.iter().zip(BIOME_NAMES).map(|(&id, n)| (id, n.to_string())).collect();
    let registry = assets.registry;
    let state = |n: &str| registry.default_state(n).map(|s| s.0);
    let with = |id: u32, k: &str, v: &str| {
        let mut s = registry.state(horizon_world::registry::BlockStateId(id))?.clone();
        s.properties.insert(k.into(), v.into());
        registry.id(&s).map(|i| i.0)
    };
    let blocks = Generator::blocks(&state, &with).ok_or("a block the generator places is missing")?;
    let generator = Generator::new(seed, blocks, bio);
    let spawn = generator.spawn();
    let centre = centre.unwrap_or([spawn[0].div_euclid(16), spawn[2].div_euclid(16)]);
    // vanilla's structures in the Overworld (their data under structures/)
    let mut structures = if make {
        match crate::structures::Structures::open(&paths.root, seed, registry, &BIOME_NAMES) {
            Ok(s) => Some(s),
            Err(e) => {
                log(&format!("no structures: {e}"));
                None
            }
        }
    } else {
        None
    };
    let mut placed = Vec::new();
    let chunks: Vec<Chunk> = if make {
        window(centre, radius + 1)
            .into_iter()
            .map(|(x, z)| {
                let mut p = crate::structures::Placed::default();
                let c = generator.chunk_with(x, z, structures.as_mut(), &mut p);
                if p.pieces > 0 || !p.loot.is_empty() || !p.entities.is_empty() {
                    placed.push(((x, z), p));
                }
                c
            })
            .collect()
    } else {
        Vec::new()
    };
    log("world");
    let atlas = Atlas::parse(&horizon_core::nspire_fs::read(&paths.atlas)?)?;
    Ok(Scene {
        atlas,
        meshes: Vec::new(),
        chunks,
        assets,
        spawn,
        centre,
        tints,
        stream: None,
        occlusion: horizon_render_core::occlusion::Occlusion::new(MIN_Y, SECTIONS),
        loading: None,
        endless: Some(Endless { generator, meshed: Default::default(), surface: Default::default(), radius, names, nether: None, end: None, structures, placed, net: None }),
    })
}

/// A server's world (multiplayer, net.rs): an endless world whose chunks
/// come over the cable. Its biomes are the server's, by name; `spawn` where
/// the server put the player.
pub fn build_net(paths: &Paths, biomes: &[String], spawn: [i32; 3], radius: i32, assets: Option<Arc<Assets>>, log: &mut dyn FnMut(&str)) -> Result<Scene, Error> {
    let centre = [spawn[0].div_euclid(16), spawn[2].div_euclid(16)];
    let mut scene = build_endless_with(paths, 0, Some(centre), radius, assets, false, log)?;
    let table = Biomes::load(&paths.root)?;
    let biome_map: Vec<u16> = biomes.iter().map(|n| table.id(n)).collect();
    for &id in &biome_map {
        let c = table.get(id);
        let modifier = match c.modifier {
            horizon_render_core::biome::GrassModifier::None => 0,
            horizon_render_core::biome::GrassModifier::DarkForest => 1,
            horizon_render_core::biome::GrassModifier::Swamp => 2,
        };
        scene.tints.of.insert(id, crate::blocks::Colours { grass: c.grass & 0xFF_FFFF, foliage: c.foliage & 0xFF_FFFF, dry: c.dry_foliage & 0xFF_FFFF, water: c.water & 0xFF_FFFF, modifier });
    }
    scene.spawn = spawn;
    if let Some(e) = scene.endless.as_mut() {
        for (&id, n) in biome_map.iter().zip(biomes) {
            e.names.insert(id, n.clone());
        }
        e.net = Some(crate::net::NetWorld { biome_map, chunks: Default::default(), want: Vec::new() });
    }
    Ok(scene)
}
