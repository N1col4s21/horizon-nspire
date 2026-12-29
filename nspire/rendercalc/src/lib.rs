//! Horizon's client render pipeline on the calculator: the same steps as the
//! PC probe (crates/nspire-renderprobe), with heap use after each step and
//! the mesh fingerprint on the serial port, so the two can be compared.
//!
//! The calculator can't hold the terrain generator and the render tables at
//! once, so the world is generated first, the generator freed, and only then
//! the render tables are loaded (from the PC-built pack).
use horizon_core::{biome::BiomeZoom, position::ChunkPos};
use horizon_render_core::{
    assets::{Assets, RenderAssets},
    biome::Biomes,
    blocks::BlockFacts,
    chunk::{Chunk, Section},
    light::{LightTables, apply_lighting, light_chunk},
    mesher::{MeshTables, Mesher},
};
use horizon_world::worldgen::generator::{GeneratorData, OverworldGenerator};
use std::alloc::{GlobalAlloc, Layout};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Counting;
static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { ndless_rt::NdlessAlloc.alloc(l) };
        if !p.is_null() {
            let now = CURRENT.fetch_add(l.size(), Ordering::Relaxed) + l.size();
            PEAK.fetch_max(now, Ordering::Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        CURRENT.fetch_sub(l.size(), Ordering::Relaxed);
        unsafe { ndless_rt::NdlessAlloc.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let q = unsafe { ndless_rt::NdlessAlloc.realloc(p, l, n) };
        if !q.is_null() {
            if n >= l.size() {
                let now = CURRENT.fetch_add(n - l.size(), Ordering::Relaxed) + n - l.size();
                PEAK.fetch_max(now, Ordering::Relaxed);
            } else {
                CURRENT.fetch_sub(l.size() - n, Ordering::Relaxed);
            }
        }
        q
    }
}
#[global_allocator]
static ALLOC: Counting = Counting;

fn mark(what: &str) {
    let mib = |b: usize| b as f64 / 1048576.0;
    let (c, p) = (CURRENT.load(Ordering::Relaxed), PEAK.load(Ordering::Relaxed));
    ndless_rt::serial_line(&format!("{what:<34} heap {:6.1} MiB  peak {:6.1} MiB", mib(c), mib(p)));
    PEAK.store(c, Ordering::Relaxed);
}

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn region(chunks: &[Chunk]) -> [[Option<&Chunk>; 3]; 3] {
    let mut r = [[None; 3]; 3];
    for dz in 0..3 {
        for dx in 0..3 {
            r[dz][dx] = Some(&chunks[dz * 3 + dx]);
        }
    }
    r
}

fn run(root: &Path) -> Result<()> {
    mark("start");
    let assets = Arc::new(Assets::load(root)?);
    mark("Assets");

    // 1. the world, with Horizon's generator, which is then freed
    let mut chunks: Vec<Chunk> = Vec::new();
    {
        let data = GeneratorData::load_terrain(&root.join("worldgen"), assets.registry)?;
        let generator = OverworldGenerator::without_structures(data, 0)?;
        let mut worker = generator.worker();
        mark("terrain generator");
        let mut buf = Box::new([0u32; 4096]);
        for z in -1..=1 {
            for x in -1..=1 {
                let proto = worker.generate_proto(ChunkPos::new(x, z))?;
                let mut chunk = Chunk::empty(x, z);
                let min_y = chunk.min_y();
                for s in 0..chunk.sections.len() {
                    if proto.terrain.section_states(min_y + s as i32 * 16, &mut buf) {
                        Arc::make_mut(&mut chunk.sections[s]).blocks = Section::from_blocks(&buf);
                    }
                }
                chunks.push(chunk);
            }
        }
    }
    mark("9 chunks generated, generator freed");

    // 2. the render tables, built on the PC by Horizon's own loaders
    let mut pack = horizon_core::pack::Reader::from_read(std::fs::File::open(root.join("nspire.pack"))?);
    let render = Arc::new(RenderAssets::nspire_unpack(&mut pack)?);
    mark("RenderAssets (pack)");
    let facts = BlockFacts::nspire_unpack(&mut pack)?;
    mark("BlockFacts (pack)");
    let visibility = horizon_world::block_render::FaceVisibility::nspire_unpack(&mut pack)?;
    mark("FaceVisibility (pack)");
    let light = LightTables::nspire_unpack(&mut pack)?;
    drop(pack);
    mark("LightTables (pack)");
    let biomes = Arc::new(Biomes::load(root)?);
    mark("Biomes");
    let tables = MeshTables::new(&assets, &render, &facts, visibility.clone())?;
    drop(facts); // meshing reads the mesh tables, not the facts
    mark("MeshTables, BlockFacts freed");

    // 3. light and mesh the centre chunk
    let lights = light_chunk(&region(&chunks), &light, true);
    apply_lighting(&mut chunks[4], lights);
    mark("lit centre chunk");
    let mut mesher = Mesher {
        nether_shading: false,
        shader_pack_lighting: false,
        assets: &assets,
        render: &render,
        tables: &tables,
        biomes: &biomes,
        visibility: visibility.clone(),
        zoom: BiomeZoom::new(0),
        blend_radius: 0,
        smooth_lighting: true,
        cutout_leaves: true,
    };
    let r = region(&chunks);
    let mut fp: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            fp = (fp ^ b as u64).wrapping_mul(0x100_0000_01b3);
        }
    };
    let (mut solid, mut translucent) = (0, 0);
    for sy in 0..chunks[4].sections.len() as i32 {
        let mesh = mesher.mesh(&r, sy);
        solid += mesh.solid.len();
        translucent += mesh.translucent.len();
        feed(bytemuck::cast_slice(&mesh.solid));
        feed(bytemuck::cast_slice(&mesh.translucent));
        feed(&mesh.visibility.to_le_bytes());
        for (pos, state) in &mesh.block_entities {
            feed(bytemuck::cast_slice(pos));
            feed(&state.to_le_bytes());
        }
    }
    ndless_rt::serial_line(&format!("centre chunk: {solid} solid + {translucent} translucent vertices"));
    ndless_rt::serial_line(&format!("MESH FINGERPRINT {fp:016x}"));
    mark("meshed centre chunk");
    Ok(())
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_entry() -> i32 {
    ndless_rt::install_panic_hook();
    if let Err(e) = run(Path::new("/documents/hzr")) {
        ndless_rt::serial_line(&format!("error: {e}"));
    }
    0
}
