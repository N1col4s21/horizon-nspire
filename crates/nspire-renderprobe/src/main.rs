//! horizon-nspire: Horizon's client render pipeline on generated terrain,
//! with the heap measured after every step.
//!   nspire-renderprobe <resources dir (.local/horizon-client/26.3)>
use horizon_client_render::{
    assets::Assets,
    biome::Biomes,
    blocks::BlockFacts,
    chunk::{Chunk, Section},
    light::{LightTables, apply_lighting, light_chunk},
    mesher::{MeshTables, Mesher},
    models,
};
use horizon_core::{biome::BiomeZoom, position::ChunkPos};
use horizon_world::worldgen::generator::{GeneratorData, OverworldGenerator};
use std::alloc::{GlobalAlloc, Layout, System};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

struct Counting;
static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            let now = CURRENT.fetch_add(l.size(), Ordering::Relaxed) + l.size();
            PEAK.fetch_max(now, Ordering::Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        CURRENT.fetch_sub(l.size(), Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static ALLOC: Counting = Counting;

fn mib(b: usize) -> f64 {
    b as f64 / 1048576.0
}

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> Result<()> {
    let root = PathBuf::from(std::env::args().nth(1).expect("resources dir"));
    let t0 = Instant::now();
    let mark = |what: &str| {
        let (c, p) = (CURRENT.load(Ordering::Relaxed), PEAK.load(Ordering::Relaxed));
        println!("{:6.2}s {what:<34} heap {:7.1} MiB  peak {:7.1} MiB", t0.elapsed().as_secs_f64(), mib(c), mib(p));
        PEAK.store(c, Ordering::Relaxed); // peaks per step from here on
    };
    horizon_world::nspire::set_trace(|label| {
        let (c, p) = (CURRENT.load(Ordering::Relaxed), PEAK.load(Ordering::Relaxed));
        println!("          . {label:<40} heap {:7.1} MiB  peak {:7.1} MiB", mib(c), mib(p));
    });
    mark("start");
    let assets = Arc::new(Assets::load(&root)?);
    mark("Assets (registry, block facts)");
    let full = std::env::var_os("NSPIRE_FULL").is_some();
    let render = Arc::new(if full {
        assets.reload(&root)?
    } else {
        horizon_client_render::assets::RenderAssets::load_for_calculator(&root, &assets)?
    });
    mark("RenderAssets (models, sprites)");
    // NSPIRE_ATLAS=<file> (with NSPIRE_FULL): Horizon's sprite layers for the
    // calculator's rasterizer, 16x16 RGB565 and a 1-bit alpha mask per layer.
    // Format: "HZAT", u32 layers, u32 16, layers*256 u16 colours, layers*32
    // mask bytes (bit x of byte y*2+x/8), layers translucent flags.
    if let Ok(path) = std::env::var("NSPIRE_ATLAS") {
        assert!(full, "the atlas needs NSPIRE_FULL (the layers' pixels)");
        let (layers, size) = (render.texture_layers as usize, render.sprite_size as usize);
        let mut out = b"HZAT".to_vec();
        out.extend((layers as u32).to_le_bytes());
        out.extend(16u32.to_le_bytes());
        let px = |l: usize, x: usize, y: usize| {
            let (sx, sy) = (x * size / 16, y * size / 16);
            let i = (l * size * size + sy * size + sx) * 4;
            &render.pixels[i..i + 4]
        };
        for l in 0..layers {
            for y in 0..16 {
                for x in 0..16 {
                    let p = px(l, x, y);
                    let c = (u16::from(p[0]) >> 3) << 11 | (u16::from(p[1]) >> 2) << 5 | u16::from(p[2]) >> 3;
                    out.extend(c.to_le_bytes());
                }
            }
        }
        for l in 0..layers {
            for y in 0..16 {
                for half in 0..2 {
                    let mut byte = 0u8;
                    for b in 0..8 {
                        if px(l, half * 8 + b, y)[3] >= 128 {
                            byte |= 1 << b;
                        }
                    }
                    out.push(byte);
                }
            }
        }
        for l in 0..layers {
            out.push(render.translucent_layers.get(l).copied().unwrap_or(false) as u8);
        }
        std::fs::write(&path, &out)?;
        println!("        atlas: {layers} layers of {size}px -> 16px, {:.2} MB written to {path}", out.len() as f64 / 1e6);
    }
    // NSPIRE_ANIM=<file> (with NSPIRE_FULL): the animated sprites' frames for
    // the calculator, which keeps them on flash and writes the frame a layer
    // shows into its atlas. Format: "HZAN", u32 count; per animation u32
    // layer, u32 frames, u32 duration (ticks), u32 offset of its frames (from
    // the file's start), then per tick of the duration what
    // `SpriteAnimation::blend` shows: u8 frame, u8 next, u16 thousandths
    // towards it. The frames: 16x16 RGB565 (512 B) and the 1-bit mask (32 B).
    if let Ok(path) = std::env::var("NSPIRE_ANIM") {
        assert!(full, "the animations need NSPIRE_FULL (the frames' pixels)");
        let mut head = b"HZAN".to_vec();
        head.extend((render.animations.len() as u32).to_le_bytes());
        let mut frames = Vec::new();
        let mut entries = Vec::new();
        for a in &render.animations {
            let n = a.frame_count();
            // the clip's period: the first tick from which it repeats
            let duration = (1..=65536u64).find(|&p| (0..p.min(8192)).all(|k| a.blend(k + p) == a.blend(k))).expect("an animation's period");
            // as runs of ticks showing one frame on its way to the next:
            // (frame, next, ticks); within a run the mix is tick * 1000 / ticks
            // thousandths (checked against `blend` below)
            let mut timeline: Vec<(u8, u8, u16)> = Vec::new();
            let mut t = 0;
            while t < duration {
                let b = a.blend(t);
                let mut len = 1;
                while t + len < duration && len < 65535 && a.blend(t + len).frame == b.frame && a.blend(t + len).millis != 0 {
                    len += 1;
                }
                let next = if len > 1 { a.blend(t + 1).next } else { b.frame };
                for j in 0..len {
                    let c = a.blend(t + j);
                    let want = if next != b.frame { (j * 1000 / len) as u32 } else { 0 };
                    assert_eq!(c.millis, want, "layer {} tick {}", a.layer, t + j);
                    assert!(c.millis == 0 || c.next == next);
                }
                timeline.push((b.frame as u8, next as u8, len as u16));
                t += len;
            }
            entries.push((a.layer, n as u32, duration as u32, frames.len() as u32, timeline));
            for f in 0..n {
                let px = a.resized_pixels(f, 16, 16);
                for p in px.chunks_exact(4) {
                    let c = (u16::from(p[0]) >> 3) << 11 | (u16::from(p[1]) >> 2) << 5 | u16::from(p[2]) >> 3;
                    frames.extend(c.to_le_bytes());
                }
                for y in 0..16 {
                    for half in 0..2 {
                        let mut byte = 0u8;
                        for b in 0..8 {
                            if px[(y * 16 + half * 8 + b) * 4 + 3] >= 128 {
                                byte |= 1 << b;
                            }
                        }
                        frames.push(byte);
                    }
                }
            }
        }
        let head_len = 8 + entries.iter().map(|e| 20 + e.4.len() * 4).sum::<usize>();
        for (layer, n, duration, offset, timeline) in &entries {
            head.extend(layer.to_le_bytes());
            head.extend(n.to_le_bytes());
            head.extend(duration.to_le_bytes());
            head.extend((head_len as u32 + offset).to_le_bytes());
            head.extend((timeline.len() as u32).to_le_bytes());
            for (f, next, millis) in timeline {
                head.push(*f);
                head.push(*next);
                head.extend(millis.to_le_bytes());
            }
        }
        head.extend(&frames);
        std::fs::write(&path, &head)?;
        println!(
            "        animations: {} sprites, {} frames, longest period {} ticks ({} runs), {:.2} MB written to {path}",
            entries.len(),
            entries.iter().map(|e| e.1).sum::<u32>(),
            entries.iter().map(|e| e.2).max().unwrap_or(0),
            entries.iter().map(|e| e.4.len()).sum::<usize>(),
            head.len() as f64 / 1e6
        );
    }
    let (mp_states, mp_parts) = render.model_catalog.nspire_multipart();
    println!("        multipart: {mp_states} states, {mp_parts} part indices");
    println!("        distinct faces: {}", render.model_catalog.nspire_distinct_faces());
    let (baked, faces, states, defs) = render.model_catalog.nspire_stats();
    println!(
        "        models: {baked} baked, {faces} faces x {} B = {:.1} MiB, {states} states, {defs} definitions",
        std::mem::size_of::<horizon_client_render::models::catalog::BakedFace>(),
        mib(faces * std::mem::size_of::<horizon_client_render::models::catalog::BakedFace>())
    );
    println!(
        "        sprites: {} layers of {}px, {:.1} MiB pixels",
        render.texture_layers,
        render.sprite_size,
        mib(render.pixels.len())
    );
    let facts = BlockFacts::load(&root, assets.registry)?;
    mark("BlockFacts");
    let biomes = Arc::new(Biomes::load(&root)?);
    mark("Biomes");
    let visibility = models::load_visibility(&root, assets.registry)?;
    let (vs, vf, vc) = visibility.nspire_stats();
    println!("        visibility: {vs} states, {vf} face shapes, {vc} cached pairs");
    mark("FaceVisibility");
    let light = LightTables::load(&root, assets.registry, &facts)?;
    mark("LightTables");
    // NSPIRE_PACK=<file>: write what the calculator can't load itself, drop
    // it, and mesh with what comes back from the file.
    let (render, tables, visibility, light) = match std::env::var("NSPIRE_PACK") {
        Ok(path) => {
            let tables = MeshTables::new(&assets, &render, &facts, visibility.clone())?;
            let mut w = horizon_core::pack::Writer::new();
            let mut at = 0;
            let mut size = |w: &horizon_core::pack::Writer, what: &str| {
                println!("        pack section {what:<16} {:7.2} MB", (w.bytes.len() - at) as f64 / 1e6);
                at = w.bytes.len();
            };
            render.nspire_pack(&mut w);
            size(&w, "render assets");
            light.nspire_pack(&mut w);
            size(&w, "light tables");
            tables.nspire_pack(&mut w);
            size(&w, "mesh tables");
            std::fs::write(&path, &w.bytes)?;
            println!("        pack: {:.2} MB written to {path}", w.bytes.len() as f64 / 1e6);
            drop((w, render, tables, visibility, light));
            mark("packed, originals dropped");
            let mut r = horizon_core::pack::Reader::from_read(std::fs::File::open(&path)?);
            let render = Arc::new(horizon_client_render::assets::RenderAssets::nspire_unpack(&mut r)?);
            let light = LightTables::nspire_unpack(&mut r)?;
            let tables = MeshTables::nspire_unpack(&mut r)?;
            assert!(r.at_end(), "pack has trailing bytes");
            drop(r);
            mark("unpacked from the pack");
            let visibility = tables.visibility.clone();
            (render, tables, visibility, light)
        }
        Err(_) => {
            let tables = MeshTables::new(&assets, &render, &facts, visibility.clone())?;
            (render, tables, visibility, light)
        }
    };
    mark("MeshTables");

    let data = GeneratorData::load_terrain(&root.join("worldgen"), assets.registry)?;
    let generator = OverworldGenerator::without_structures(data, 0)?;
    let mut worker = generator.worker();
    mark("terrain generator");
    let mut chunks: Vec<Chunk> = Vec::new();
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
    drop(worker);
    drop(generator);
    mark("9 chunks generated -> render Chunk");
    fn region(chunks: &[Chunk]) -> [[Option<&Chunk>; 3]; 3] {
        let mut r = [[None; 3]; 3];
        for dz in 0..3 {
            for dx in 0..3 {
                r[dz][dx] = Some(&chunks[dz * 3 + dx]);
            }
        }
        r
    }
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
    let (mut solid, mut translucent, mut layers) = (0, 0, std::collections::BTreeSet::new());
    let t = Instant::now();
    let mut meshes = Vec::new();
    // FNV-1a over every vertex byte, the visibility graph and block entities:
    // shrinking the tables must not change it.
    let mut fp: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            fp = (fp ^ b as u64).wrapping_mul(0x100_0000_01b3);
        }
    };
    for sy in 0..chunks[4].sections.len() as i32 {
        let mesh = mesher.mesh(&r, sy);
        solid += mesh.solid.len();
        translucent += mesh.translucent.len();
        layers.extend(mesh.sprite_layers.iter().copied());
        feed(bytemuck::cast_slice(&mesh.solid));
        feed(bytemuck::cast_slice(&mesh.translucent));
        feed(&mesh.visibility.to_le_bytes());
        for (pos, state) in &mesh.block_entities {
            feed(bytemuck::cast_slice(pos));
            feed(&state.to_le_bytes());
        }
        meshes.push(mesh);
    }
    println!(
        "        centre chunk: {solid} solid + {translucent} translucent vertices, {} sprite layers, meshed in {:.1} ms",
        layers.len(),
        t.elapsed().as_secs_f64() * 1000.0
    );
    println!("        MESH FINGERPRINT {fp:016x}");
    mark("meshed centre chunk (24 sections)");
    Ok(())
}
