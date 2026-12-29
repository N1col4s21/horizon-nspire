//! The go/no-go test: load Horizon's world generator data and generate one
//! chunk, reporting heap use and time after every step. Shared by the
//! calculator program and the PC build so both report the same numbers.
use horizon_core::position::ChunkPos;
use horizon_world::{
    DATA_VERSION,
    nbt::Tag,
    registry::BlockRegistry,
    worldgen::generator::{GeneratorData, OverworldGenerator},
};
use serde_json::Value;
use std::alloc::{GlobalAlloc, Layout};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

pub type Error = Box<dyn std::error::Error + Send + Sync>;

/// Wraps an allocator and keeps current and peak bytes in use.
pub struct Counting<A>(pub A);

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl<A: GlobalAlloc> GlobalAlloc for Counting<A> {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { self.0.alloc(l) };
        if !p.is_null() {
            let now = CURRENT.fetch_add(l.size(), Ordering::Relaxed) + l.size();
            PEAK.fetch_max(now, Ordering::Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        CURRENT.fetch_sub(l.size(), Ordering::Relaxed);
        unsafe { self.0.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new_size: usize) -> *mut u8 {
        let n = unsafe { self.0.realloc(p, l, new_size) };
        if !n.is_null() {
            let now = if new_size >= l.size() {
                CURRENT.fetch_add(new_size - l.size(), Ordering::Relaxed) + new_size - l.size()
            } else {
                CURRENT.fetch_sub(l.size() - new_size, Ordering::Relaxed) - (l.size() - new_size)
            };
            PEAK.fetch_max(now, Ordering::Relaxed);
        }
        n
    }
}

pub fn heap() -> (f64, f64) {
    let mib = |b: usize| b as f64 / (1024.0 * 1024.0);
    (mib(CURRENT.load(Ordering::Relaxed)), mib(PEAK.load(Ordering::Relaxed)))
}

fn tag(v: &Value) -> Tag {
    match v {
        Value::String(s) => Tag::String(s.as_str().into()),
        Value::Number(n) => Tag::Int(n.as_i64().unwrap() as i32),
        Value::Array(a) => Tag::List(a.iter().map(tag).collect()),
        Value::Object(o) => Tag::Compound(o.iter().map(|(k, v)| (k.as_str().into(), tag(v))).collect()),
        _ => panic!("invalid registry metadata"),
    }
}

/// Horizon's chunkgen_bench builds the block registry from a full JSON tree
/// and an NBT tree of it (139.7 MiB peak); this is Horizon's own streaming
/// reader of the same file.
fn registry(resources: &Path) -> Result<&'static BlockRegistry, Error> {
    let file = std::fs::File::open(resources.join("facts.json"))?;
    let registry = BlockRegistry::from_facts_json(file)?;
    Ok(Box::leak(Box::new(registry)))
}

/// The tree-based reader, kept to compare against.
#[allow(dead_code)]
fn registry_tree(resources: &Path) -> Result<&'static BlockRegistry, Error> {
    let facts: Value = serde_json::from_str(&std::fs::read_to_string(resources.join("facts.json"))?)?;
    let registry = BlockRegistry::from_nbt(&Tag::compound([
        ("DataVersion", Tag::Int(DATA_VERSION)),
        (
            "states",
            Tag::List(facts["states"].as_array().unwrap().iter().map(|v| tag(&v[4])).collect()),
        ),
        ("defaults", tag(&facts["defaults"])),
    ]))?;
    Ok(Box::leak(Box::new(registry)))
}

/// Horizon's own Perlin noise (vanilla-exact, f64 coordinates), the inner
/// loop of terrain generation; needs no data files. Returns a checksum so
/// the work can't be optimized away and PC and calculator can be compared.
pub fn noise_bench(samples: u32) -> f64 {
    use horizon_core::{noise::PerlinNoise, random::XoroshiroRandom};
    let noise = PerlinNoise::new(&mut XoroshiroRandom::new(12345));
    let mut sum = 0.0f64;
    for i in 0..samples {
        let x = (i % 97) as f64 * 0.731 + 0.125;
        let y = (i % 31) as f64 * 1.37 - 20.0;
        let z = (i / 97) as f64 * 0.517;
        sum += noise.get3(x, y, z) as f64;
    }
    sum
}

/// `step` is called with a label after every stage; `clock` returns seconds.
pub fn run(
    resources: &Path,
    seed: i64,
    chunks: i32,
    clock: &dyn Fn() -> f64,
    step: &mut dyn FnMut(&str),
) -> Result<(), Error> {
    let t0 = clock();
    let mut report = |what: &str, step: &mut dyn FnMut(&str)| {
        let (cur, peak) = heap();
        step(&format!("{what}: t={:.2}s heap {cur:.1} MiB (peak {peak:.1})", clock() - t0));
    };
    report("start", step);
    let registry = registry(resources)?;
    report(&format!("block registry ({} states)", registry.len()), step);
    let data = GeneratorData::load_terrain(&resources.join("worldgen"), registry)?;
    report("worldgen data", step);
    let generator = OverworldGenerator::without_structures(data, seed)?;
    report("seeded generator", step);
    let mut worker = generator.worker();
    for i in 0..chunks {
        let chunk = worker.generate_proto(ChunkPos::new(i, 0))?;
        let h = chunk.surface_height(8, 8);
        report(
            &format!("chunk ({i},0): surface y={h} biome {} top {}", chunk.biome_at(8, h, 8), chunk.block_name(8, h - 1, 8)),
            step,
        );
    }
    let t = worker.stage_timings();
    step(&format!(
        "stages: biomes {:.2}s noise {:.2}s surface {:.2}s carvers {:.2}s",
        t.biomes.as_secs_f64(),
        t.noise.as_secs_f64(),
        t.surface.as_secs_f64(),
        t.carvers.as_secs_f64()
    ));
    Ok(())
}
