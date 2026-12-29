//! The port on the PC: builds the same world and writes frames as PNG.
//!   hzport-pc <resources> <worldgen> <pack> <atlas> <out dir> [radius]
use hzport::raster::{Camera, Raster};
use hzport::scene::{Paths, build};
use hzport::{fly, keys};
use std::time::Instant;

fn crc32(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

/// A PNG with stored (uncompressed) deflate blocks: no dependencies.
fn png(path: &str, pixels: &[u16], w: usize, h: usize) {
    let mut raw = Vec::with_capacity((w * 3 + 1) * h);
    for y in 0..h {
        raw.push(0);
        for &p in &pixels[y * w..][..w] {
            raw.push(((p >> 11) as u32 * 255 / 31) as u8);
            raw.push((((p >> 5) & 63) as u32 * 255 / 63) as u8);
            raw.push(((p & 31) as u32 * 255 / 31) as u8);
        }
    }
    let mut z = vec![0x78, 0x01];
    for (i, block) in raw.chunks(65535).enumerate() {
        z.push(((i + 1) * 65535 >= raw.len()) as u8);
        z.extend((block.len() as u16).to_le_bytes());
        z.extend((!(block.len() as u16)).to_le_bytes());
        z.extend(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend(((b << 16) | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend(data);
        out.extend(&body);
        out.extend(crc32(&body).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend((w as u32).to_be_bytes());
    ihdr.extend((h as u32).to_be_bytes());
    ihdr.extend([8, 2, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    std::fs::write(path, out).unwrap();
}

/// Every mob type drawn alone into a contact sheet (`--mob-lineup`): a
/// thumbnail each, the type's name order, plus armoured zombies and
/// skeletons and a walking pose; the camera framed by the mob's size.
fn mob_lineup(dir: &str, out: &str, filter: Option<&str>) {
    use horizon_motion_core::mobs::spawning::BiomeFacts;
    let root = std::path::Path::new(dir);
    let mut mobs = hzport::mobs::Mobs::load(root, 1, None).unwrap();
    let registry_air = horizon_world::registry::BlockStateId(0);
    let world = horizon_render_core::world::World::new(registry_air, 0);
    let mut ids: Vec<String> = mobs.types.list.iter().map(|t| t.id.clone()).filter(|id| filter.is_none_or(|f| f.split(',').any(|f| id.ends_with(&format!(":{f}"))))).collect();
    // armour on the humanoids: one per material
    let armour = ["leather", "chainmail", "iron", "golden", "diamond", "netherite"];
    for m in armour {
        ids.push(format!("armour:{m}"));
    }
    if let Some(f) = filter {
        for part in f.split(',').filter(|p| p.starts_with("yaw")) {
            ids.push(part.to_string());
        }
    }
    ids.push("walk:minecraft:zombie".into());
    ids.push("walk:minecraft:cow".into());
    ids.push("walk:minecraft:spider".into());
    ids.push("baby:minecraft:pig".into());
    let (tw, th) = if filter.is_some() { (320usize, 240usize) } else { (160, 120) };
    let cols = if filter.is_some() { 4 } else { 10 };
    let rows = ids.len().div_ceil(cols);
    let mut sheet = vec![0u16; tw * cols * th * rows];
    let facts = BiomeFacts::default();
    let t0 = std::time::Instant::now();
    let mut quads = 0;
    for (k, label) in ids.iter().enumerate() {
        mobs.list.clear();
        // "yaw<degrees>:<id>": that mob turned so
        let (label_yaw, label) = match label.strip_prefix("yaw").and_then(|r| r.split_once(':')) {
            Some((d, rest)) => (d.parse::<f32>().ok(), rest.to_string()),
            None => (None, label.clone()),
        };
        let label = &label;
        let (kind, mode) = if let Some(m) = label.strip_prefix("armour:") {
            ("minecraft:zombie".to_string(), Some(m))
        } else if let Some(k) = label.strip_prefix("walk:") {
            (k.to_string(), Some("walk"))
        } else if let Some(k) = label.strip_prefix("baby:") {
            (k.to_string(), Some("baby"))
        } else {
            (label.clone(), None)
        };
        let Some(id) = mobs.spawn(&kind, [0.5, 64.0, 0.5], true, &facts) else {
            println!("{label}: not in the pack");
            continue;
        };
        let m = mobs.list.iter_mut().find(|m| m.id == id).unwrap();
        // facing the camera, three quarters
        for y in [&mut m.yaw, &mut m.previous_yaw, &mut m.body_yaw, &mut m.previous_body_yaw, &mut m.head_yaw, &mut m.previous_head_yaw] {
            *y = label_yaw.unwrap_or(150.0);
        }
        match mode {
            Some("walk") => {
                m.limb_position = 3.0;
                m.limb_speed = 0.9;
                m.previous_limb_speed = 0.9;
            }
            Some("baby") => horizon_motion_core::mobs::finalize::set_baby(m, true),
            Some(mat) => {
                let piece = |p: &str| Some(std::sync::Arc::<str>::from(format!("minecraft:{mat}_{p}")));
                m.extra.head = piece("helmet");
                m.extra.chest = piece("chestplate");
                m.extra.legs = piece("leggings");
                m.extra.feet = piece("boots");
            }
            None => {}
        }
        if filter.is_some() {
            let (model, tex) = horizon_motion_core::mobs::render::body(m);
            let layers: Vec<String> = horizon_motion_core::mobs::render::layers(m, 0.0).iter().map(|l| format!("{}={}", l.model, l.texture)).collect();
            println!("  {label}: baby {} body {model}={tex} layers {layers:?} gear {:?} {:?} {:?} {:?}", m.is_baby(), m.extra.head, m.extra.chest, m.extra.legs, m.extra.feet);
        }
        let (w, h, _) = m.dims();
        let size = w.max(h).max(0.5);
        let dist = size * 1.9 + 0.8;
        let mut r = Raster::new(tw, th, 64);
        r.clear();
        let cam = Camera {
            x: (0.5 * 256.0) as i32,
            y: ((64.0 + h * 0.55) * 256.0) as i32,
            z: ((0.5 - dist) * 256.0) as i32,
            yaw: 0,
            pitch: 0,
            roll: 0,
        };
        // full light: no chunks here
        mobs.draw_lit(&mut r, &cam, &world, 0.0, 0xF0F0);
        quads += r.drawn_triangles;
        let (cx, cy) = (k % cols, k / cols);
        for y in 0..th {
            let row = (cy * th + y) * tw * cols + cx * tw;
            sheet[row..row + tw].copy_from_slice(&r.color[y * tw..(y + 1) * tw]);
        }
        println!("{k:3} {label}: {} triangles, {} texture bytes resident", r.drawn_triangles, mobs.textures.resident_bytes());
    }
    println!("{} mobs in {:.2} s, {} triangles", ids.len(), t0.elapsed().as_secs_f64(), quads);
    png(out, &sheet, tw * cols, th * rows);
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.first().map(String::as_str) == Some("--atlas8") {
        // hzport-pc --atlas8 IN.atlas OUT.atlas: the atlas at 8x8 a sprite
        let out = hzport::atlas::halve(&std::fs::read(&a[1]).unwrap()).unwrap();
        std::fs::write(&a[2], &out).unwrap();
        println!("8x8 atlas: {} KB", out.len() >> 10);
        return;
    }
    if a.first().map(String::as_str) == Some("--enchant-data") {
        // hzport-pc --enchant-data RES OUT: enchanting's data files
        println!("{}", hzport::enchanting::make(a[1].as_ref(), a[2].as_ref()).unwrap());
        return;
    }
    if a.first().map(String::as_str) == Some("--nether-save") {
        // hzport-pc --nether-save DIR: a creative world "Nether" whose player
        // has just come through a portal into the Nether at 8 64 8
        let dir = std::path::Path::new(&a[1]);
        std::fs::create_dir_all(dir).unwrap();
        let mut player = hzport::worlds::PlayerData { pos: [8.5, 64.0, 8.5], health: 20.0, food: 20, saturation: 5.0, nether: true, arriving: 1, portal_cooldown: 10, ..Default::default() };
        player.inventory = vec![(0, "minecraft:gold_ingot".into(), 64, None), (1, "minecraft:flint_and_steel".into(), 1, None), (2, "minecraft:obsidian".into(), 64, None)];
        let level = hzport::worlds::Level { name: "Nether".into(), seed: 42, mode: hzport::worlds::GameMode::Creative, hardcore: false, difficulty: 2, commands: true, last_played: hzport::worlds::now_ms(), player: Some(player), area: 0, bonus_chest: false, structures: true };
        level.save(dir).unwrap();
        println!("nether save in {}", dir.display());
        return;
    }
    if a.first().map(String::as_str) == Some("--import-java") {
        // hzport-pc --import-java JAVA_WORLD OUT_SAVE RES WORLDGEN PACK ATLAS [MAX_SIZE]:
        // a Java map as a calculator save (import.rs), its meshes made here
        let (world, out) = (std::path::Path::new(&a[1]), std::path::Path::new(&a[2]));
        std::fs::create_dir_all(out).unwrap();
        let paths = Paths { root: a[3].clone().into(), worldgen: a[4].clone().into(), pack: a[5].clone().into(), atlas: a[6].clone().into(), world: out.join(hzport::worlds::CHUNKS_FILE) };
        let max = a.get(7).map_or(48, |s| s.parse().unwrap_or(48));
        let assets = std::sync::Arc::new(horizon_render_core::assets::Assets::load(&paths.root).unwrap());
        let t = Instant::now();
        let imported = match hzport::import::import_java(world, out, assets.registry, max, &mut |s| println!("import: {s}")) {
            Ok(i) => i,
            Err(e) => {
                println!("import: FAILED: {e}");
                std::process::exit(1);
            }
        };
        println!("import: \"{}\": {} chunks, {}x{} area; blocks this version doesn't know (air now): {:?}", imported.name, imported.chunks, imported.size, imported.size, imported.blocks_unknown);
        let level = hzport::worlds::Level::load(out).unwrap();
        let centre = level.player.as_ref().map(|p| [(p.pos[0].floor() as i32).div_euclid(16), (p.pos[2].floor() as i32).div_euclid(16)]);
        match build(&paths, level.area, level.seed, centre, Some(assets), &mut |s| if !s.starts_with("making") { println!("import: {s}") }) {
            Ok(scene) => println!("import: meshes made: {} sections around the player, spawn {:?}; {:.1} s", scene.meshes.len(), scene.spawn, t.elapsed().as_secs_f64()),
            Err(e) => println!("import: meshes FAILED: {e}"),
        }
        return;
    }
    if a.first().map(String::as_str) == Some("--trade-data") {
        // hzport-pc --trade-data RES OUTDIR: the villager trades, a file per profession (trading.rs)
        println!("{}", hzport::trading::TradeData::make(a[1].as_ref(), a[2].as_ref()).unwrap());
        return;
    }
    if a.first().map(String::as_str) == Some("--structures-pack") {
        // hzport-pc --structures-pack RES STRUCTURE-BLOCKS.json OUT.pack: the
        // state transforms as bytes (structures.rs reads them on the calculator)
        let assets = horizon_render_core::assets::Assets::load(a[1].as_ref()).unwrap();
        let json = std::fs::read_to_string(&a[2]).unwrap();
        let t = horizon_world::worldgen::structure::StateTransforms::from_json(&json, assets.registry.len()).unwrap();
        let mut w = horizon_core::pack::Writer::new();
        t.nspire_pack(&mut w);
        let bytes = w.bytes;
        std::fs::write(&a[3], &bytes).unwrap();
        println!("structures pack: {} KB", bytes.len() >> 10);
        // [TEMPLATES CALC_TEMPLATES]: every template packed (`nspire_pack`):
        // NAME.hzt beside NAME.nbt, and NAME.hzt.tns in place of the
        // calculator's NAME.nbt.tns (it reads them without an NBT tree)
        if let (Some(src), Some(calc)) = (a.get(4), a.get(5)) {
            let (mut n, mut before, mut after) = (0, 0usize, 0usize);
            let mut stack = vec![std::path::PathBuf::from(src)];
            while let Some(dir) = stack.pop() {
                for e in std::fs::read_dir(&dir).unwrap().flatten() {
                    let path = e.path();
                    if path.is_dir() {
                        stack.push(path);
                        continue;
                    }
                    if path.extension().is_none_or(|x| x != "nbt") {
                        continue;
                    }
                    let gz = std::fs::read(&path).unwrap();
                    // gzip: a 10-byte header (no optional fields in these), deflate, 8-byte trailer
                    assert!(gz[0] == 0x1f && gz[1] == 0x8b && gz[3] == 0, "{path:?}: gzip with extra fields");
                    let raw = miniz_oxide::inflate::decompress_to_vec(&gz[10..gz.len() - 8]).unwrap();
                    let tag = horizon_world::nbt::read_named(&raw, horizon_world::nbt::Limits::templates()).unwrap().0.tag;
                    let tpl = horizon_world::worldgen::structure::StructureTemplate::from_nbt(&tag, assets.registry, &t);
                    let mut w = horizon_core::pack::Writer::new();
                    tpl.nspire_pack(&mut w);
                    // read back: every block, state and entity the same
                    let back = horizon_world::worldgen::structure::StructureTemplate::nspire_unpack(&w.bytes).unwrap();
                    assert!(back.size == tpl.size && back.palettes().len() == tpl.palettes().len() && back.entities.len() == tpl.entities.len(), "{path:?}");
                    for (a, b) in back.palettes().iter().zip(tpl.palettes()) {
                        assert!(a.blocks() == b.blocks(), "{path:?}: blocks differ");
                    }
                    for (a, b) in back.entities.iter().zip(&tpl.entities) {
                        assert!(a.pos == b.pos && a.block_pos == b.block_pos && a.nbt == b.nbt, "{path:?}: entity differs");
                    }
                    let rel = path.strip_prefix(src).unwrap().with_extension("");
                    let z = miniz_oxide::deflate::compress_to_vec_zlib(&w.bytes, 9);
                    std::fs::write(path.with_extension("hzt"), &z).unwrap();
                    let dst = std::path::Path::new(calc).join(&rel);
                    let _ = std::fs::remove_file(dst.with_extension("nbt.tns"));
                    std::fs::write(dst.with_extension("hzt.tns"), &z).unwrap();
                    n += 1;
                    before += gz.len();
                    after += z.len();
                }
            }
            println!("templates packed: {n}, {:.1} MB gzip NBT -> {:.1} MB", before as f64 / 1e6, after as f64 / 1e6);
        }
        return;
    }
    if a.first().map(String::as_str) == Some("--structures") {
        // hzport-pc --structures RES PACK ATLAS SEED RADIUS OUTDIR: the structures
        // starting within RADIUS chunks of the endless world's spawn, then the
        // first village's chunks made and drawn from above
        let paths = Paths { root: a[1].clone().into(), worldgen: a[1].clone().into(), pack: a[2].clone().into(), atlas: a[3].clone().into(), world: std::env::temp_dir().join("hz-none") };
        let seed: i64 = a[4].parse().unwrap();
        let radius: i32 = a[5].parse().unwrap();
        let out = std::path::PathBuf::from(&a[6]);
        let mut scene = hzport::scene::build_endless(&paths, seed, None, 0, None, &mut |l| println!("scene: {l}")).unwrap();
        let reg = scene.assets.registry;
        let e = scene.endless.as_mut().unwrap();
        let Some(st) = e.structures.as_mut() else { println!("structures: none"); return };
        let spawn = scene.spawn;
        let (sx, sz) = (spawn[0].div_euclid(16), spawn[2].div_euclid(16));
        st.forget(true);
        let mut last = CUR.load(SeqCst);
        println!("structures: mem light part loaded: {} KB", last >> 10);
        st.load_heavy_traced(&mut |s| {
            let now = CUR.load(SeqCst);
            println!("structures: mem {s}: +{} KB", (now as i64 - last as i64) >> 10);
            last = now;
        }).unwrap();
        let t = std::time::Instant::now();
        let mut found: Vec<(String, i32, i32)> = Vec::new();
        for z in sz - radius..=sz + radius {
            for x in sx - radius..=sx + radius {
                let (refs, _) = st.references(&e.generator, x, z);
                for (n, r) in st.names(&refs).into_iter().zip(&refs) {
                    let b = r.boxes[0];
                    let key = (n.clone(), b.min[0], b.min[2]);
                    if !found.contains(&key) {
                        found.push(key);
                    }
                }
            }
        }
        println!("structures: strongholds (first 3) at chunks {:?}", hzport::ender::stronghold_chunks(seed).iter().take(3).collect::<Vec<_>>());
        println!("structures: {} found within {radius} chunks in {} ms (heap {} KB)", found.len(), t.elapsed().as_millis(), CUR.load(SeqCst) >> 10);
        for (n, x, z) in &found {
            println!("structures:   {n} at {x} {z}");
        }
        for (n, starts, pieces, json) in st.stats() {
            println!("structures: kept {n}: {starts} starts, {pieces} pieces, {} KB saved JSON", json >> 10);
        }
        st.forget(false);
        println!("structures: mem starts forgotten: {} KB", CUR.load(SeqCst) >> 10);
        st.forget(true);
        println!("structures: mem heavy part forgotten: {} KB", CUR.load(SeqCst) >> 10);
        let want = std::env::var("HZ_WANT").unwrap_or("village".into());
        let Some((name, vx, vz)) = found.iter().find(|f| f.0.contains(&want)).cloned() else { return };
        // its chunks made, a picture of their tops
        let (cx, cz) = (vx.div_euclid(16) + 2, vz.div_euclid(16) + 2);
        let n = 9;
        let mut img = vec![0u16; (n * 16 * n * 16) as usize];
        let t = std::time::Instant::now();
        let mut pieces = 0;
        let mut loot = 0;
        let mut ents = 0;
        let mut spawners = 0;
        for dz in 0..n {
            for dx in 0..n {
                let (x, z) = (cx - n / 2 + dx, cz - n / 2 + dz);
                let mut placed = hzport::structures::Placed::default();
                let c = e.generator.chunk_with(x, z, Some(st), &mut placed);
                pieces += placed.pieces;
                loot += placed.loot.len();
                ents += placed.entities.len();
                spawners += placed.spawners.len();
                for (p, tbl, _) in &placed.loot {
                    println!("structures:   loot {tbl} at {p:?}");
                }
                for lz in 0..16 {
                    for lx in 0..16 {
                        let mut y = 319;
                        let mut col = 0u16;
                        while y > -64 {
                            let s = c.block(lx, y, lz);
                            let name = reg.state(s).map(|s| s.name.to_string()).unwrap_or_default();
                            if name != "minecraft:air" && name != "minecraft:cave_air" {
                                let h = name.bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ u32::from(b));
                                let base: (u32, u32, u32) = if name.contains("grass_block") { (90, 160, 60) } else if name.contains("water") { (50, 80, 200) } else if name.contains("sand") { (220, 210, 150) } else if name.contains("path") { (150, 120, 70) } else if name.contains("leaves") { (40, 110, 40) } else { (h & 255, (h >> 8) & 255, (h >> 16) & 255) };
                                col = ((base.0 >> 3) << 11 | (base.1 >> 2) << 5 | base.2 >> 3) as u16;
                                break;
                            }
                            y -= 1;
                        }
                        img[((dz * 16 + lz) * n * 16 + dx * 16 + lx) as usize] = col;
                    }
                }
            }
        }
        println!("structures: {name}: {} chunks in {} ms, {pieces} pieces, {loot} loot containers, {ents} entities, {spawners} spawners (heap {} KB)", n * n, t.elapsed().as_millis(), CUR.load(SeqCst) >> 10);
        std::fs::create_dir_all(&out).unwrap();
        png(&out.join(format!("{}.png", name.replace("minecraft:", ""))).to_string_lossy(), &img, (n * 16) as usize, (n * 16) as usize);
        st.forget_heavy_only();
        println!("structures: mem the village's starts alone: {} KB", CUR.load(SeqCst) >> 10);
        return;
    }
    if a.first().map(String::as_str) == Some("--view-save") {
        // hzport-pc --view-save SAVE RES WORLDGEN PACK ATLAS OUT.png: a fixed-area
        // save (an imported map) opened as the calculator does, a picture from the player
        let save = std::path::Path::new(&a[1]);
        let paths = Paths { root: a[2].clone().into(), worldgen: a[3].clone().into(), pack: a[4].clone().into(), atlas: a[5].clone().into(), world: save.join(hzport::worlds::CHUNKS_FILE) };
        let level = hzport::worlds::Level::load(save).unwrap();
        let pd = level.player.clone().unwrap_or_default();
        let centre = Some([(pd.pos[0].floor() as i32).div_euclid(16), (pd.pos[2].floor() as i32).div_euclid(16)]);
        let mut scene = build(&paths, level.area, level.seed, centre, None, &mut |_| {}).unwrap();
        let chunks = std::mem::take(&mut scene.chunks);
        let mut player = Player::new(&paths.root, scene.assets.clone(), chunks, scene.spawn, &mut |_| {}).unwrap();
        player.restore(&pd).unwrap();
        println!("view: \"{}\" area {} at {:?} yaw {} pitch {}, {} sections", level.name, level.area, pd.pos, pd.yaw, pd.pitch, scene.meshes.len());
        let mut r = Raster::new(320, 240, 32);
        let mut frame = vec![0u16; 320 * 240];
        let cam = player.camera();
        scene.look_from(player.eye(), 32);
        r.render(&scene, &cam);
        r.present(&mut frame, 320, 240);
        png(&a[6], &frame, 320, 240);
        return;
    }
    if a.first().map(String::as_str) == Some("--gen-time") {
        // hzport-pc --gen-time RES WORLDGEN DIMENSION N: Horizon's exact terrain, ms a chunk
        let assets = horizon_render_core::assets::Assets::load(a[1].as_ref()).unwrap();
        if std::env::var_os("HZ_CACHE").is_some() {
            horizon_world::worldgen::generator::NSPIRE_CACHE_LIMIT.store(32, SeqCst);
        }
        let before = CUR.load(SeqCst);
        horizon_world::nspire::set_trace(|s| println!("gen trace: {s} {} KB", CUR.load(SeqCst) >> 10));
        let data = horizon_world::worldgen::generator::GeneratorData::load_terrain(a[2].as_ref(), assets.registry).unwrap_or_else(|e| panic!("load: {e}"));
        let g = horizon_world::worldgen::generator::OverworldGenerator::for_world(data, 42, "minecraft:normal", &a[3], false).unwrap_or_else(|e| panic!("build: {e}"));
        let mut w = g.worker();
        println!("gen: {} terrain generator {} KB", a[3], (CUR.load(SeqCst) as i64 - before as i64) >> 10);
        let n: i32 = a[4].parse().unwrap();
        let t = std::time::Instant::now();
        for i in 0..n {
            if i % 100 == 0 {
                println!("gen: {i} chunks, heap {} KB", CUR.load(SeqCst) >> 10);
            }
            let c = w.generate_proto(horizon_core::position::ChunkPos::new(i % 4 + 1000 * i32::from(n > 50) + i, i / 4)).unwrap();
            let mut h: u64 = 1469598103934665603;
            for y in 0..256 {
                for z in 0..16 {
                    for x in 0..16 {
                        h = (h ^ u64::from(c.block(x, y, z).0)).wrapping_mul(1099511628211);
                    }
                }
            }
            for qy in 0..64 {
                for qz in 0..4 {
                    for qx in 0..4 {
                        for b in c.biome_at(qx * 4, qy * 4, qz * 4).bytes() {
                            h = (h ^ u64::from(b)).wrapping_mul(1099511628211);
                        }
                    }
                }
            }
            println!("gen: chunk {i} hash {h:016x}");
            if i == 0 {
                let mut names = std::collections::BTreeMap::<String, u32>::new();
                for y in [10, 31, 32, 50, 70, 100, 126] {
                    for x in 0..16 {
                        *names.entry(format!("{y}:{}", c.block_name(x, y, 7))).or_default() += 1;
                    }
                }
                println!("gen: chunk 0 row z=7: {names:?}");
            }
        }
        println!("gen: {} {n} chunks, {:.1} ms a chunk", a[3], t.elapsed().as_secs_f64() * 1000.0 / f64::from(n));
        if std::env::var_os("HZ_DECO").is_some() {
            drop(w);
            drop(g);
            horizon_world::nspire::set_trace(|s| println!("gen trace: {s} {} KB", CUR.load(SeqCst) >> 10));
            let before = CUR.load(SeqCst);
            let data = horizon_world::worldgen::generator::GeneratorData::load_decoration(a[2].as_ref(), assets.registry).unwrap();
            let g = horizon_world::worldgen::generator::OverworldGenerator::for_world(data, 42, "minecraft:normal", &a[3], false).unwrap_or_else(|e| panic!("build: {e}"));
            let mut w = g.worker();
            println!("gen: {} decoration generator {} KB", a[3], (CUR.load(SeqCst) as i64 - before as i64) >> 10);
            let mut chunks: std::collections::HashMap<(i32, i32), horizon_world::worldgen::generator::ProtoChunk> = Default::default();
            for z in -1..=4 {
                for x in -1..=4 {
                    chunks.insert((x, z), w.generate_proto(horizon_core::position::ChunkPos::new(x, z)).unwrap());
                }
            }
            let t = std::time::Instant::now();
            for z in 0..4 {
                for x in 0..4 {
                    let mut region: [horizon_world::worldgen::generator::ProtoChunk; 9] = std::array::from_fn(|i| chunks.remove(&(x + i as i32 % 3 - 1, z + i as i32 / 3 - 1)).unwrap());
                    w.decorate(&mut region).unwrap();
                    for (i, c) in region.into_iter().enumerate() {
                        chunks.insert((x + i as i32 % 3 - 1, z + i as i32 / 3 - 1), c);
                    }
                }
            }
            println!("gen: {} decoration {:.1} ms a chunk", a[3], t.elapsed().as_secs_f64() * 1000.0 / 16.0);
            let c = &chunks[&(1, 1)];
            let mut names = std::collections::BTreeMap::<String, u32>::new();
            for y in 0..128 {
                for z in 0..16 {
                    for x in 0..16 {
                        let n = c.block_name(x, y, z);
                        if !matches!(n, "minecraft:netherrack" | "minecraft:air" | "minecraft:lava" | "minecraft:stone" | "minecraft:water") {
                            *names.entry(n.to_string()).or_default() += 1;
                        }
                    }
                }
            }
            println!("gen: decorated chunk 1 1: {names:?}");
        }
        return;
    }
    if a.first().map(String::as_str) == Some("--items-check") {
        // the creative tabs' potions and enchanted books, with their data
        hzport::lang_files::load(a[1].as_ref());
        let db = hzport::items::ItemDb::load(a[1].as_ref()).unwrap();
        let gui = Gui::load(a[1].as_ref()).unwrap();
        let mut tinted: Vec<&String> = gui.atlas.sprites.keys().filter(|k| k.contains('#')).collect();
        tinted.sort();
        println!("gui: {} potion-coloured icons, e.g. {:?}", tinted.len(), tinted.iter().take(6).collect::<Vec<_>>());
        let mut gui = gui;
        let sga = gui.sprite_pixels("font/ascii_sga");
        println!("gui: font/ascii_sga {:?}", sga.as_ref().map(|(w, h, p)| (w, h, p.iter().filter(|c| **c >> 24 != 0).count())));
        let ks: Vec<&String> = gui.atlas.sprites.keys().filter(|k| k.starts_with("font/")).collect();
        println!("gui: font sprites {ks:?}");
        for n in ["entity/experience/experience_orb", "entity/enchanting_table_book", "entity/armorstand/armorstand", "entity/armorstand/wood", "gui/container/enchanting_table", "gui/container/anvil", "misc/enchanted_glint_item"] {
            println!("gui sprite {n}: {}", gui.atlas.sprites.contains_key(n));
        }
        for t in &db.tabs {
            let mut shown = 0;
            for s in &t.items {
                let st = db.stack(*s);
                if st.item.contains("potion") || st.item.contains("enchanted_book") || st.item.contains("tipped_arrow") {
                    if shown < 4 || shown % 37 == 0 {
                        let lines: Vec<String> = hzport::tooltip::lines(&db, *s).iter().map(|l| l.plain()).collect();
                        println!("{}: {lines:?}", t.id);
                    }
                    shown += 1;
                }
            }
            if shown > 0 {
                println!("{}: {shown} such entries", t.id);
            }
        }
        return;
    }
    if a.first().map(String::as_str) == Some("--mobs-pack") {
        println!("{}", hzport::mobs::make(a[1].as_ref(), a[2].as_ref()).unwrap());
        return;
    }
    if a.first().map(String::as_str) == Some("--mob-mem") {
        // what the mob tables hold in memory, in the PC's 64-bit layout
        let root = std::path::Path::new(&a[1]);
        let k = |n: usize| format!("{:.0} KB", n as f64 / 1024.0);
        let at = CUR.load(SeqCst);
        let (mut types, data, tags, _, _, _) = hzport::mobs::MobTypes::open(root).unwrap();
        let all = CUR.load(SeqCst) - at;
        drop(tags);
        let no_tags = CUR.load(SeqCst) - at;
        println!("open: {} (block tags {}), peak above start {}", k(all), k(all - no_tags), k(PEAK.load(SeqCst) - at));
        let b0 = CUR.load(SeqCst);
        let biome_tags = data.biome_tags.clone();
        let entity_tags = data.entity_tags.clone();
        println!("biome tags {}", k(CUR.load(SeqCst) - b0));
        let b1 = CUR.load(SeqCst);
        drop(biome_tags);
        drop(entity_tags);
        let anims = data.animations.clone();
        println!("animations {} ({} of them)", k(CUR.load(SeqCst) - b1 + (b1 - CUR.load(SeqCst)).max(0)), anims.len());
        drop(anims);
        let t0 = CUR.load(SeqCst);
        let tex = hzport::mobs::MobTextures::open(root).unwrap();
        println!("texture index {}", k(CUR.load(SeqCst) - t0));
        drop(tex);
        let ids: Vec<String> = types.list.iter().map(|t| t.id.clone()).collect();
        let mut sizes = Vec::new();
        for id in &ids {
            let c = CUR.load(SeqCst);
            let t = types.get(id).unwrap();
            sizes.push((CUR.load(SeqCst) - c, id.clone()));
            drop(t);
            types.release_unused();
        }
        sizes.sort();
        let total: usize = sizes.iter().map(|s| s.0).sum();
        println!("types: mean {}, largest {:?}", k(total / sizes.len()), sizes.iter().rev().take(5).map(|s| format!("{} {}", s.1, k(s.0))).collect::<Vec<_>>());
        return;
    }
    if a.first().map(String::as_str) == Some("--mob-lineup") {
        mob_lineup(&a[1], &a[2], a.get(3).map(String::as_str));
        return;
    }
    if a.first().map(String::as_str) == Some("--bundle") {
        let (n, bytes) = hzport::bundle::make(a[1].as_ref(), a[2].as_ref()).unwrap();
        println!("bundled {n} files, {:.1} MB, into {}", bytes as f64 / 1e6, a[2]);
        return;
    }
    if a.first().map(String::as_str) == Some("--blocks-pack") {
        let paths = Paths {
            root: a[1].clone().into(),
            pack: a[2].clone().into(),
            worldgen: Default::default(),
            atlas: Default::default(),
            world: Default::default(),
        };
        hzport::blocks::make(&paths, a[3].as_ref(), a.get(4).map(|p| p.as_ref())).unwrap();
        return;
    }
    if a.first().map(String::as_str) == Some("--panorama") {
        hzport::panorama::make(a[1].as_ref(), a[2].as_ref()).unwrap();
        println!("panorama into {}", a[2]);
        return;
    }
    if a.first().map(String::as_str) == Some("--motion-pack") {
        let n = hzport::player::make_motion_pack(a[1].as_ref(), a[2].as_ref()).unwrap();
        println!("motion pack: {:.2} MB into {}", n as f64 / 1e6, a[2]);
        return;
    }
    if a.first().map(String::as_str) == Some("--behaviour-pack") {
        // RES WORLDGEN OUT: the block behaviour tables decoration needs
        let registry: &'static _ = Box::leak(Box::new(horizon_world::level::data::load_registry(a[1].as_ref()).unwrap()));
        let n = horizon_world::worldgen::generator::GeneratorData::nspire_pack_block_behaviour(a[2].as_ref(), registry, a[3].as_ref()).unwrap();
        println!("behaviour pack: {:.2} MB into {}", n as f64 / 1e6, a[3]);
        return;
    }
    if a.first().map(String::as_str) == Some("--level-pack") {
        // RES OUT: Horizon's block behaviour tables (placement, use, updates, survival)
        if std::env::var_os("HZ_TRACE").is_some() {
            horizon_world::nspire::set_trace(|l| println!("  {l}: heap {} now, peak {}", mib(CUR.load(SeqCst)), mib(PEAK.swap(CUR.load(SeqCst), SeqCst))));
        }
        let registry: &'static _ = Box::leak(Box::new(horizon_world::level::data::load_registry(a[1].as_ref()).unwrap()));
        let base = CUR.load(SeqCst);
        PEAK.store(base, SeqCst);
        let t = Instant::now();
        let behaviours = horizon_world::level::Behaviours::load(registry, a[1].as_ref()).unwrap();
        println!("behaviours: {:.1}s, {} resident, load peak +{}", t.elapsed().as_secs_f64(), mib(CUR.load(SeqCst) - base), mib(PEAK.load(SeqCst) - base));
        let bytes = behaviours.nspire_pack().unwrap();
        drop(behaviours);
        std::fs::write(&a[2], &bytes).unwrap();
        let base = CUR.load(SeqCst);
        PEAK.store(base, SeqCst);
        let t = Instant::now();
        let back = horizon_world::level::Behaviours::nspire_unpack(&std::fs::read(&a[2]).unwrap(), registry).unwrap();
        println!("level pack: {:.2} MB; unpacked in {:.2}s, {} resident, peak +{}", bytes.len() as f64 / 1e6, t.elapsed().as_secs_f64(), mib(CUR.load(SeqCst) - base), mib(PEAK.load(SeqCst) - base));
        // (hash maps inside: the bytes come in another order, the length is the same)
        assert_eq!(back.nspire_pack().unwrap().len(), bytes.len(), "level pack round trip");
        return;
    }
    if a.first().map(String::as_str) == Some("--assets-mem") {
        // what Horizon's Assets hold, and what stays when they are dropped
        let root = std::path::Path::new(&a[1]);
        let before = CUR.load(SeqCst);
        let assets = horizon_render_core::assets::Assets::load(root).unwrap();
        let loaded = CUR.load(SeqCst);
        drop(assets);
        let after = CUR.load(SeqCst);
        println!("assets: {} loaded, {} left after a plain drop", mib(loaded - before), mib(after - before));
        // released as the calculator does, three times over (nothing may pile up)
        let before = CUR.load(SeqCst);
        for round in 0..3 {
            let assets = std::sync::Arc::new(horizon_render_core::assets::Assets::load(root).unwrap());
            let held = std::sync::Arc::clone(&assets);
            // with a second handle alive nothing is freed
            let back = hzport::scene::release_assets(assets).expect_err("released while still in use");
            drop(held);
            hzport::scene::release_assets(back).unwrap_or_else(|_| panic!("not released"));
            println!("release round {round}: {} left", mib(CUR.load(SeqCst) - before));
        }
        return;
    }
    if a.first().map(String::as_str) == Some("--fishing-loot") {
        let n = hzport::fishing::make(a[1].as_ref(), a[2].as_ref()).unwrap();
        println!("fishing loot: {:.2} MB into {}", n as f64 / 1e6, a[2]);
        return;
    }
    if a.first().map(String::as_str) == Some("--animate-pack") {
        let n = hzport::ambient::make(a[1].as_ref(), a[2].as_ref()).unwrap();
        println!("animate pack: {:.2} MB into {}", n as f64 / 1e6, a[2]);
        return;
    }
    if a.first().map(String::as_str) == Some("--item-facts") {
        let n = hzport::drops::make(a[1].as_ref(), a[2].as_ref()).unwrap();
        println!("item facts pack: {:.2} MB into {}", n as f64 / 1e6, a[2]);
        return;
    }
    if a.first().map(String::as_str) == Some("--decorate") {
        decorate_probe(a[1].as_ref(), a[2].as_ref());
        return;
    }
    assert!(a.len() >= 5, "usage: hzport-pc <resources> <worldgen> <pack> <atlas> <out dir> [radius]");
    let paths = Paths {
        root: a[0].clone().into(),
        worldgen: a[1].clone().into(),
        pack: a[2].clone().into(),
        atlas: a[3].clone().into(),
        world: std::path::Path::new(&a[4]).join("world.bin"),
    };
    let out = &a[4];
    // the area made, chunks a side
    let radius = a.get(5).map_or(4, |r| r.parse().unwrap());
    std::fs::create_dir_all(out).unwrap();
    let t0 = Instant::now();
    let seed = std::env::var("HZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    if std::env::var_os("HZ_EXACT").is_some() {
        hzport::raster::init();
        println!("exact: {}", hzport::raster::self_check().unwrap_or_else(|| "all the fast paths agree with the divisions".into()));
        return;
    }
    // HZ_MOB_PLAY=ticks: an endless world in survival with mobs: those the
    // chunks start with, plus a ring of eggs' mobs around the player; ticked
    // (time a tick, heap, what happened to the player), pictures, then the
    // mobs saved and read back
    if let Some(ticks) = std::env::var("HZ_MOB_PLAY").ok().and_then(|s| s.parse::<u32>().ok()) {
        let base = CUR.load(SeqCst);
        let mut s = hzport::scene::build_endless(&paths, seed, None, 1, None, &mut |_| {}).unwrap();
        let chunks = std::mem::take(&mut s.chunks);
        let mut player = Player::new(&paths.root, s.assets.clone(), chunks, s.spawn, &mut |_| {}).unwrap();
        player.motion.position = horizon_core::geometry::Vec3::new(f64::from(s.spawn[0]) + 0.5, f64::from(s.spawn[1]), f64::from(s.spawn[2]) + 0.5);
        let sim = hzport::level::Level::load(&paths.root, s.assets.registry, &player.world, seed).ok();
        let mut models = hzport::blocks::BlockModels::load(&paths.root).unwrap();
        models.tints = s.tints.clone();
        let db = hzport::items::ItemDb::load(&paths.root).unwrap();
        let drops = hzport::drops::Drops::load(&paths.root, seed).ok();
        let mut inter = hzport::interact::Interact::new(models, Default::default(), db, sim, drops, &player);
        inter.block_loot = hzport::block_loot::BlockLoot::open(&paths.root, seed).ok();
        // HZ_LOOT: block loot tables rolled 100 times with each tool
        if std::env::var_os("HZ_LOOT").is_some() {
            use horizon_motion_core::items::ItemStack;
            let tool = |id: &str, ench: &[(&str, u32)]| {
                let mut s = ItemStack::new(id, 1);
                for (e, l) in ench {
                    s.data_mut().enchantments.push((std::sync::Arc::from(*e), *l));
                }
                s
            };
            let pick = tool("minecraft:iron_pickaxe", &[]);
            let fortune = tool("minecraft:iron_pickaxe", &[("minecraft:fortune", 3)]);
            let silk = tool("minecraft:iron_pickaxe", &[("minecraft:silk_touch", 1)]);
            let shears = tool("minecraft:shears", &[]);
            let cases: [(&str, Option<&ItemStack>, &str); 12] = [
                ("minecraft:diamond_ore", Some(&pick), "pick"),
                ("minecraft:diamond_ore", Some(&fortune), "fortune III"),
                ("minecraft:diamond_ore", Some(&silk), "silk"),
                ("minecraft:redstone_ore", Some(&fortune), "fortune III"),
                ("minecraft:stone", Some(&pick), "pick"),
                ("minecraft:stone", Some(&silk), "silk"),
                ("minecraft:glass", Some(&pick), "pick"),
                ("minecraft:glass", Some(&silk), "silk"),
                ("minecraft:oak_leaves", None, "hand"),
                ("minecraft:oak_leaves", Some(&shears), "shears"),
                ("minecraft:gravel", None, "hand"),
                ("minecraft:short_grass", None, "hand"),
            ];
            let l = inter.block_loot.as_mut().expect("no block loot pack");
            for (block, held, what) in cases {
                let state = player.default_state(block).unwrap();
                let mut total: std::collections::BTreeMap<String, u32> = Default::default();
                for _ in 0..100 {
                    for s in l.player_drops(player.registry(), state, block, held, &mut player.world.random).unwrap_or_default() {
                        *total.entry(s.item.to_string()).or_default() += s.count;
                    }
                }
                println!("loot: {block} with {what}: {total:?} (per 100)");
            }
            let state = player.default_state("minecraft:diamond_ore").unwrap();
            let mut n = 0;
            for _ in 0..100 {
                n += l.exploded_drops(player.registry(), state, "minecraft:diamond_ore", 4.0, &mut player.world.random).unwrap_or_default().len();
            }
            println!("loot: diamond_ore in a radius 4 blast: {n} drops per 100");
            return;
        }
        if let Ok(a) = hzport::ambient::Ambient::load(&paths.root, player.registry()) {
            inter.set_ambient(a, &player.world);
        }
        let save = std::path::PathBuf::from(&a[4]).join("mobsave");
        let _ = std::fs::remove_dir_all(&save);
        std::fs::create_dir_all(&save).unwrap();
        let before = CUR.load(SeqCst);
        let mut mobs = hzport::mobs::Mobs::load(&paths.root, seed, Some(player.registry())).unwrap();
        mobs.open_store(&save);
        println!("mobs loaded: heap +{}", mib(CUR.load(SeqCst) - before));
        inter.mobs = Some(mobs);
        let held: Vec<(i32, i32)> = player.world.chunks.keys().copied().collect();
        for (x, z) in held {
            inter.with_mobs(&mut player, |m, env| m.chunk_loaded(env, x, z));
        }
        hzport::interact::stream_endless(&mut s, &mut player, &mut inter, true).unwrap();
        let p = player.motion.position;
        // HZ_PLACE=item,item: each placed on the ground ahead (`use_or_place`
        // as the use key does), what it made and how many quads that has
        if let Ok(items) = std::env::var("HZ_PLACE") {
            for (i, item) in items.split(',').enumerate() {
                // on a row of planks two blocks ahead, at the player's feet height
                let (x, z) = (p.x.floor() as i32 + i as i32 - 2, p.z.floor() as i32 + 3);
                let y = p.y.floor() as i32;
                let planks = player.default_state("minecraft:oak_planks").unwrap();
                let air = player.default_state("minecraft:air").unwrap();
                for (yy, st) in [(y, planks), (y + 1, air), (y + 2, air)] {
                    for zz in z - 2..=z {
                        let _ = player.world.set(x, yy, if yy == y { z } else { zz }, horizon_world::registry::BlockStateId(st));
                    }
                }
                let who = player.who(false, true);
                let (mut changed, mut events) = (Vec::new(), Vec::new());
                let level = inter.level.as_mut().unwrap();
                let (done, placed) = level.use_or_place(
                    &mut player.world, &who, [x, y, z], hzport::level::face([x, y, z], [x, y + 1, z]),
                    horizon_core::geometry::Vec3 { x: f64::from(x) + 0.5, y: f64::from(y) + 1.0, z: f64::from(z) + 0.5 },
                    Some(item), &mut changed, &mut events,
                );
                let there = player.world.block(x, y + 1, z).0;
                println!("place {item}: done {done}, placed {:?} -> {} (quads in the blocks pack: {})", placed.map(|s| s.0), player.state_name(there), inter.models.quads_of(there));
                if let Some(h) = inter.mobs.as_mut().and_then(|m| m.heads.as_mut()) {
                    h.changed(&player.world, &[[x, y + 1, z]]);
                }
            }
            // a picture of them (the heads are drawn with the mobs)
            let mut r = hzport::raster::Raster::new(320, 240, 16);
            let mut frame = vec![0u16; 320 * 240];
            player.motion.yaw = 0.0;
            player.motion.pitch = 10.0;
            let cam = player.camera();
            s.look_from(player.eye(), 16);
            r.render(&s, &cam);
            let m = inter.mobs.as_mut().unwrap();
            m.draw(&mut r, &cam, &player.world, 0.0, false);
            r.present(&mut frame, 320, 240);
            png(&format!("{}/heads.png", a[4]), &frame, 320, 240);
            return;
        }
        // HZ_USES=ticks: the item uses on the ground ahead (a hoe, a shovel,
        // an axe on a log, bone meal), then a fire lit beside placed planks
        // and left to burn: what each made, how the fire went, the player in it
        if let Ok(spec) = std::env::var("HZ_QUADS") {
            // HZ_QUADS=block:key=value,...: that state's lone-block quads
            let (name, props) = spec.split_once(':').unwrap_or((&spec, ""));
            let mut id = player.default_state(&format!("minecraft:{name}")).unwrap();
            for kv in props.split(',').filter(|s| !s.is_empty()) {
                let (k, v) = kv.split_once('=').unwrap();
                id = player.state_with(id, k, v).unwrap();
            }
            for q in inter.models.quads_text(id) {
                println!("quad {q}");
            }
            return;
        }
        // HZ_BUILD: golems and a wither built (the head placed last), an
        // armor stand dressed, an enchanting table's book; a picture
        if std::env::var_os("HZ_BUILD").is_some() {
            let (px, pz) = (p.x.floor() as i32, p.z.floor() as i32);
            let y0 = 150;
            let states: std::collections::HashMap<&str, u32> = ["minecraft:air", "minecraft:stone", "minecraft:snow_block", "minecraft:iron_block", "minecraft:soul_sand", "minecraft:wither_skeleton_skull", "minecraft:enchanting_table"].into_iter().map(|n| (n, player.default_state(n).unwrap())).collect();
            let st = |n: &str| horizon_world::registry::BlockStateId(states[n]);
            let (air, stone) = (st("minecraft:air"), st("minecraft:stone"));
            for x in px - 10..=px + 10 {
                for z in pz - 4..=pz + 14 {
                    for y in y0 + 1..y0 + 8 {
                        let _ = player.world.set(x, y, z, air);
                    }
                    let _ = player.world.set(x, y0, z, stone);
                }
            }
            if let Some(m) = inter.mobs.as_mut() {
                m.spawning = false;
                m.list.clear();
            }
            let count = |inter: &hzport::interact::Interact, k: &str| inter.mobs.as_ref().unwrap().list.iter().filter(|m| m.kind.id.as_str() == k).count();
            // snow golem: two snow blocks, the pumpkin on top
            let (sx, sz) = (px - 6, pz + 8);
            for y in 1..=2 {
                let _ = player.world.set(sx, y0 + y, sz, st("minecraft:snow_block"));
            }
            let placed = inter.place_at(&mut player, &mut s.meshes, "minecraft:carved_pumpkin", [sx, y0 + 2, sz], [sx, y0 + 3, sz], true);
            println!("build: pumpkin placed {placed}: snow golems {}, blocks left {:?}", count(&inter, "minecraft:snow_golem"), [1, 2, 3].map(|y| player.state_name(player.world.block(sx, y0 + y, sz).0)));
            // iron golem: a T of iron blocks
            let (ix, iz) = (px, pz + 8);
            for (dx, dy) in [(0, 1), (0, 2), (-1, 2), (1, 2)] {
                let _ = player.world.set(ix + dx, y0 + dy, iz, st("minecraft:iron_block"));
            }
            let placed = inter.place_at(&mut player, &mut s.meshes, "minecraft:carved_pumpkin", [ix, y0 + 2, iz], [ix, y0 + 3, iz], true);
            println!("build: pumpkin placed {placed}: iron golems {}", count(&inter, "minecraft:iron_golem"));
            // wither: a T of soul sand, three skulls (the last placed)
            let (wx, wz) = (px + 6, pz + 8);
            for (dx, dy) in [(0, 1), (0, 2), (-1, 2), (1, 2)] {
                let _ = player.world.set(wx + dx, y0 + dy, wz, st("minecraft:soul_sand"));
            }
            for dx in [-1, 0] {
                let _ = player.world.set(wx + dx, y0 + 3, wz, st("minecraft:wither_skeleton_skull"));
            }
            let placed = inter.place_at(&mut player, &mut s.meshes, "minecraft:wither_skeleton_skull", [wx + 1, y0 + 2, wz], [wx + 1, y0 + 3, wz], true);
            println!("build: skull placed {placed}: withers {}", count(&inter, "minecraft:wither"));
            {
                let ms = inter.mobs.as_ref().unwrap();
                let t = |k: &str| ms.data.entity_tags.get(k).map(|t| t.len());
                println!("build: tags smite {:?} bane {:?}", t("minecraft:sensitive_to_smite"), t("minecraft:sensitive_to_bane_of_arthropods"));
            }
            // a zombie hit with plain and enchanted diamond swords (full strength)
            for (label, ench) in [("plain", vec![]), ("sharpness 5", vec![("minecraft:sharpness", 5u32)]), ("smite 5", vec![("minecraft:smite", 5u32)])] {
                let at = [f64::from(px) + 0.5, f64::from(y0 + 1), f64::from(pz) + 3.5];
                let id = inter.with_mobs(&mut player, |m, env| {
                    let facts = m.biome_facts(&env.player.world, env.biomes, at[0] as i32, at[1] as i32, at[2] as i32);
                    m.spawn_from_egg("zombie", at, &facts)
                }).flatten().unwrap();
                let hp = inter.with_mobs(&mut player, |m, env| {
                    env.held = Some(std::sync::Arc::from("minecraft:diamond_sword"));
                    env.held_enchants = ench.iter().map(|(e, l)| (std::sync::Arc::<str>::from(*e), *l)).collect();
                    let i = m.list.iter().position(|z| z.id == id).unwrap();
                    m.attack(i, env, 100);
                    let h = m.list[i].health;
                    m.list.remove(i);
                    h
                });
                println!("build: zombie hit {label}: health 20 -> {hp:?}");
            }
            // an armor stand with armour
            let mut scene = horizon_render_core::collisions::SceneCollisions { world: &player.world, binding: player.collisions(), subject: None };
            let ok = inter.mobs.as_mut().unwrap().stands.place([px - 2, y0 + 1, pz + 4], 180.0, &mut scene);
            drop(scene);
            let ms = inter.mobs.as_mut().unwrap();
            for item in ["minecraft:iron_helmet", "minecraft:diamond_chestplate", "minecraft:golden_boots"] {
                let slot = ms.uses.equip.get(item).cloned();
                let after = ms.stands.interact(0, [0.0; 3], Some(horizon_motion_core::items::ItemStack::new(item, 1)), slot.as_deref(), false);
                println!("build: stand placed {ok}, {item} ({slot:?}) -> hand {:?}", after.map(|a| a.map(|s| s.item)));
            }
            // an enchanting table, its book turned to the player
            let table = [px + 2, y0 + 1, pz + 4];
            let _ = player.world.set(table[0], table[1], table[2], st("minecraft:enchanting_table"));
            if let Some(h) = inter.mobs.as_mut().unwrap().heads.as_mut() {
                h.changed(&player.world, &[table]);
            }
            player.motion.position = horizon_core::geometry::Vec3::new(f64::from(px) + 0.5, f64::from(y0 + 1), f64::from(pz) + 1.5);
            player.motion.yaw = 0.0;
            player.motion.pitch = 15.0;
            for _ in 0..30 {
                inter.tick(&mut player, &mut s.meshes, 0, 0, true).unwrap();
            }
            let mut r = hzport::raster::Raster::new(320, 240, 32);
            let mut frame = vec![0u16; 320 * 240];
            let cam = player.camera();
            s.look_from(player.eye(), 32);
            r.render(&s, &cam);
            let ms = inter.mobs.as_mut().unwrap();
            ms.draw(&mut r, &cam, &player.world, 0.0, false);
            ms.draw(&mut r, &cam, &player.world, 0.0, true);
            inter.draw_mob_blocks(&player, &mut r, &s.atlas, &cam, 0.0);
            r.present(&mut frame, 320, 240);
            png(&format!("{}/build.png", a[4]), &frame, 320, 240);
            // the table's book up close
            player.motion.position = horizon_core::geometry::Vec3::new(f64::from(table[0]) + 0.5, f64::from(y0 + 1), f64::from(table[2]) - 1.2);
            player.motion.yaw = 0.0;
            player.motion.pitch = 35.0;
            for _ in 0..20 {
                inter.tick(&mut player, &mut s.meshes, 0, 0, true).unwrap();
            }
            let cam = player.camera();
            s.look_from(player.eye(), 32);
            r.render(&s, &cam);
            let ms = inter.mobs.as_mut().unwrap();
            ms.draw(&mut r, &cam, &player.world, 0.0, false);
            r.present(&mut frame, 320, 240);
            png(&format!("{}/book.png", a[4]), &frame, 320, 240);
            return;
        }
        // HZ_THROW: a snowball at a zombie, an egg, an ender pearl (survival)
        if std::env::var_os("HZ_THROW").is_some() {
            let (px, pz) = (p.x.floor() as i32, p.z.floor() as i32);
            let y0 = 150;
            let reg = player.registry();
            let (air, stone) = (reg.default_state("minecraft:air").unwrap(), reg.default_state("minecraft:stone").unwrap());
            for x in px - 12..=px + 12 {
                for z in pz - 4..=pz + 24 {
                    for y in y0 + 1..y0 + 8 {
                        let _ = player.world.set(x, y, z, air);
                    }
                    let _ = player.world.set(x, y0, z, stone);
                }
            }
            if let Some(m) = inter.mobs.as_mut() {
                m.spawning = false;
                m.list.clear();
            }
            let home = horizon_core::geometry::Vec3::new(f64::from(px) + 0.5, f64::from(y0 + 1), f64::from(pz) + 0.5);
            player.motion.position = home;
            player.motion.yaw = 0.0;
            player.motion.pitch = 0.0;
            let at = [f64::from(px) + 0.5, f64::from(y0 + 1), f64::from(pz) + 6.5];
            let zid = inter.with_mobs(&mut player, |m, env| {
                let facts = m.biome_facts(&env.player.world, env.biomes, at[0] as i32, at[1] as i32, at[2] as i32);
                m.spawn_from_egg("zombie", at, &facts)
            }).flatten().unwrap();
            for item in ["minecraft:snowball", "minecraft:egg", "minecraft:ender_pearl"] {
                inter.inv.slots[0] = Some(hzport::items::Stack::new(inter.db.item(item).unwrap(), 4));
                inter.inv.selected = 0;
                if item == "minecraft:ender_pearl" {
                    player.motion.pitch = -20.0;
                    player.motion.position = home;
                    inter.mobs.as_mut().unwrap().list.clear();
                }
                let swing = inter.wants_swing(&player, hzport::keys::PLACE, hzport::keys::PLACE);
                inter.tick(&mut player, &mut s.meshes, hzport::keys::PLACE, hzport::keys::PLACE, false).unwrap();
                let flying = inter.mobs.as_ref().unwrap().projectiles.len();
                let mut zpos = Vec::new();
                for _ in 0..60 {
                    if item != "minecraft:ender_pearl" {
                        player.motion.position = home;
                    }
                    inter.tick(&mut player, &mut s.meshes, 0, 0, false).unwrap();
                    if let Some(z) = inter.mobs.as_ref().unwrap().list.iter().find(|m| m.id == zid) {
                        zpos.push(z.position.z - at[2]);
                    }
                }
                let left = inter.inv.slots[0].map_or(0, |s| s.count);
                let moved = zpos.iter().cloned().fold(0.0f64, f64::max);
                let q = player.motion.position;
                println!("throw: {item}: swing {swing}, in flight {flying}, {left} left; zombie pushed back up to {moved:.2}; player at z {:.1} (from {:.1}), health {:.1}; chickens {}", q.z - home.z, 0.0, player.motion.health.health(), inter.mobs.as_ref().unwrap().list.iter().filter(|m| m.kind.id.as_str() == "minecraft:chicken").count());
            }
            let drink = inter.db.item("minecraft:potion").unwrap();
            inter.inv.slots[0] = Some(hzport::items::Stack::new(drink, 1));
            println!("throw: swing for drinking a potion: {}", inter.wants_swing(&player, hzport::keys::PLACE, hzport::keys::PLACE));
            println!("throw: swing for a click at air: {}", inter.wants_swing(&player, hzport::keys::BREAK, hzport::keys::BREAK));
            return;
        }
        // HZ_HEADS_BREAK: a head and a skull placed, aimed at and broken (survival)
        if std::env::var_os("HZ_HEADS_BREAK").is_some() {
            let (px, pz) = (p.x.floor() as i32, p.z.floor() as i32);
            let y0 = 150;
            let reg = player.registry();
            let (air, stone) = (reg.default_state("minecraft:air").unwrap(), reg.default_state("minecraft:stone").unwrap());
            for x in px - 4..=px + 4 {
                for z in pz - 4..=pz + 4 {
                    for y in y0 + 1..y0 + 5 {
                        let _ = player.world.set(x, y, z, air);
                    }
                    let _ = player.world.set(x, y0, z, stone);
                }
            }
            for head in ["minecraft:zombie_head", "minecraft:skeleton_skull", "minecraft:player_head", "minecraft:creeper_head"] {
                let at = [px, y0 + 1, pz + 2];
                let placed = inter.place_at(&mut player, &mut s.meshes, head, [at[0], y0, at[2]], at, false);
                let st = player.world.block(at[0], at[1], at[2]).0;
                println!("heads: {head} state {st}: flags {:#x}, outline {:?}", inter.models.flags(st), inter.models.shape(st).boxes);
                player.motion.position = horizon_core::geometry::Vec3::new(f64::from(px) + 0.5, f64::from(y0 + 1), f64::from(pz) + 0.5);
                player.motion.yaw = 0.0;
                player.motion.pitch = 35.0;
                inter.aim(&player, player.eye(), false);
                let target = inter.target;
                let mut broke = None;
                for t in 0..200 {
                    inter.aim(&player, player.eye(), false);
                    inter.tick(&mut player, &mut s.meshes, hzport::keys::BREAK, if t == 0 { hzport::keys::BREAK } else { 0 }, false).unwrap();
                    if player.world.block(at[0], at[1], at[2]).0 == air.0 {
                        broke = Some(t);
                        break;
                    }
                }
                let drops: Vec<String> = inter.drops.as_ref().unwrap().items.iter().map(|e| e.stack.item.to_string()).collect();
                println!("heads: {head} placed {placed} ({}), target {target:?}, broken after {broke:?} ticks, drops {drops:?}", player.state_name(player.world.block(at[0], at[1], at[2]).0));
                inter.drops.as_mut().unwrap().items.clear();
                let _ = player.world.set(at[0], at[1], at[2], air);
            }
            return;
        }
        // HZ_CREATIVE_INV: creative's Survival Inventory tab clicked through:
        // a hotbar stack into the main inventory, then into the bin
        if std::env::var_os("HZ_CREATIVE_INV").is_some() {
            use hzport::container::{Container, Kind};
            use hzport::menu::Nav;
            hzport::lang_files::load(&paths.root);
            let mut gui = Gui::load(&paths.root).unwrap();
            {
                let m = inter.mobs.as_ref().unwrap();
                inter.db.equip = m.uses.equip.clone();
                inter.db.worn = m.uses.worn.clone();
            }
            let mut inv = hzport::items::Inventory::default();
            let log = inter.db.item("minecraft:oak_log").unwrap();
            inv.slots[0] = Some(hzport::items::Stack::new(log, 5));
            let mut c = Container::open(Kind::Creative, &inter.db);
            for _ in 0..20 {
                if inter.db.tabs[c.state().1].inventory {
                    break;
                }
                c.input(&Nav { text: vec!['3'], ..Nav::default() }, &mut inv, &inter.db);
            }
            println!("creative: tab {} ({}), inventory {}", c.state().1, inter.db.tabs[c.state().1].id, inter.db.tabs[c.state().1].inventory);
            let click = |c: &mut Container, inv: &mut hzport::items::Inventory, x: f32, y: f32| {
                c.input(&Nav { pointer: Some((x, y)), moved: true, click: true, ..Nav::default() }, inv, &inter.db);
            };
            let (lx, ly) = (((320.0f32 - 195.0) / 2.0).floor(), ((240.0f32 - 136.0) / 2.0).floor());
            click(&mut c, &mut inv, lx + 9.0 + 8.0, ly + 112.0 + 8.0);
            println!("creative: picked the hotbar's logs: carried {:?}", c.state().0);
            click(&mut c, &mut inv, lx + 9.0 + 8.0, ly + 54.0 + 8.0);
            println!("creative: into the main inventory: slot 9 {:?}, slot 0 {:?}, carried {:?}", inv.slots[9], inv.slots[0], c.state().0);
            // the keys too: from that slot, right then select picks nothing (slot 10 empty), down to row 2
            c.input(&Nav { right: true, ..Nav::default() }, &mut inv, &inter.db);
            c.input(&Nav { left: true, ..Nav::default() }, &mut inv, &inter.db);
            c.input(&Nav { select: true, ..Nav::default() }, &mut inv, &inter.db);
            println!("creative: keys: picked slot 9 again: carried {:?}", c.state().0);
            click(&mut c, &mut inv, lx + 173.0 + 8.0, ly + 112.0 + 8.0);
            println!("creative: into the bin: carried {:?}, slot 9 {:?}", c.state().0, inv.slots[9]);
            // armour: put on through the slots (one that doesn't fit refused)
            let armour = ["minecraft:diamond_helmet", "minecraft:iron_chestplate", "minecraft:leather_leggings", "minecraft:golden_boots"];
            let slot_at = [(54.0, 6.0), (54.0, 33.0), (108.0, 6.0), (108.0, 33.0)];
            // a helmet into the boots slot first: refused
            inv.slots[0] = Some(hzport::items::Stack::new(inter.db.item(armour[0]).unwrap(), 1));
            click(&mut c, &mut inv, lx + 9.0 + 8.0, ly + 112.0 + 8.0);
            click(&mut c, &mut inv, lx + slot_at[3].0 + 8.0, ly + slot_at[3].1 + 8.0);
            println!("creative: helmet onto the feet: boots slot {:?}, carried {:?}", inv.armor[3], c.state().0.is_some());
            click(&mut c, &mut inv, lx + 9.0 + 8.0, ly + 112.0 + 8.0);
            for (k, id) in armour.iter().enumerate() {
                inv.slots[0] = Some(hzport::items::Stack::new(inter.db.item(id).unwrap(), 1));
                click(&mut c, &mut inv, lx + 9.0 + 8.0, ly + 112.0 + 8.0);
                click(&mut c, &mut inv, lx + slot_at[k].0 + 8.0, ly + slot_at[k].1 + 8.0);
            }
            println!("creative: worn {:?}", inv.armor.iter().map(|s| s.map(|s| inter.db.items[s.item as usize].id.clone())).collect::<Vec<_>>());
            // protection: the player's armour attribute once worn
            inter.inv = inv.clone();
            inter.tick(&mut player, &mut s.meshes, 0, 0, false).unwrap();
            println!("creative: armour {:?}, toughness {:?}, gold for piglins {}", player.motion.attribute("minecraft:armor").ok(), player.motion.attribute("minecraft:armor_toughness").ok(), inter.wearing_gold());
            let hit = |player: &mut Player| {
                let before = player.motion.health.health();
                let _ = player.hurt_caused_by("minecraft:mob_attack", 10.0, true, 0);
                before - player.motion.health.health()
            };
            let with = hit(&mut player);
            let _ = player.motion.set_health(20.0, false);
            inter.inv.armor = [None; 4];
            inter.tick(&mut player, &mut s.meshes, 0, 0, false).unwrap();
            let without = hit(&mut player);
            let _ = player.motion.set_health(20.0, false);
            println!("creative: a 10 damage hit takes {with:.2} with the armour, {without:.2} without");
            {
                fn walk(p: &horizon_motion_core::mobs::Part, depth: usize, out: &mut Vec<String>) {
                    out.push(format!("{}{} pose {:?} polys {} first {:?}", " ".repeat(depth), p.name, &p.pose[..3], p.polygons.len(), p.polygons.first().map(|q| q.vertices[0])));
                    for c in &p.children {
                        walk(c, depth + 1, out);
                    }
                }
                let m = inter.mobs.as_ref().unwrap();
                for (k, model) in m.models.iter().skip(hzport::mobs::PLAYER_MODEL).take(5).enumerate() {
                    let mut out = Vec::new();
                    walk(model, 0, &mut out);
                    println!("creative: model {k}:
{}", out.join("
"));
                }
            }
            // potions and tipped arrows from the creative tabs in the main inventory
            let potions: Vec<hzport::items::Stack> = inter.db.tabs.iter().flat_map(|t| t.items.iter().copied()).filter(|st| inter.db.stack(*st).potion().is_some()).step_by(7).take(27).collect();
            for (k, st) in potions.iter().enumerate() {
                inv.slots[9 + k] = Some(*st);
                if k < 3 {
                    let h = inter.db.stack(*st);
                    println!("creative: potion {} {:?} -> icon {:?}", h.item, h.potion(), hzport::hud::stack_icon(&gui, &h));
                }
            }
            let survival = Container::open(Kind::Inventory, &inter.db);
            for (name, cc) in [("creative-inventory", &mut c), ("survival-inventory", &mut { survival })] {
                let mut frame = vec![0x4208u16; 320 * 240];
                let mut hud = Hud::default();
                let mut batch = hud.batch(&gui, &mut player, 0, true);
                cc.prepare(&mut gui);
                cc.draw(&gui, &mut batch, &inv, &inter.db);
                gui.draw(&batch, &mut frame);
                if let Some((b, scale, look)) = cc.player_box(&inter.db) {
                    let armor = inv.armor.map(|s| s.map(|s| inter.db.stack(s)));
                    let m = inter.mobs.as_mut().unwrap();
                    let models = m.models.get(hzport::mobs::PLAYER_MODEL..).unwrap_or(&[]);
                    hzport::heads::draw_gui_player(models, &mut m.textures, &mut frame, b, scale, look, &armor);
                }
                png(&format!("{}/{name}.png", a[4]), &frame, 320, 240);
            }
            return;
        }
        // HZ_BONUS: the bonus chest by the spawn, what it holds
        if std::env::var_os("HZ_BONUS").is_some() {
            let p = player.motion.position;
            let spawn = [p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32];
            println!("bonus: mobs loaded {}", inter.mobs.is_some());
            let at = inter.place_bonus_chest(&mut player, &mut s.meshes, spawn, 42);
            println!("bonus: chest at {at:?} (spawn {spawn:?}), block {:?}", at.map(|b| player.state_name(player.world.block(b[0], b[1], b[2]).0)));
            if let Some(b) = at {
                let items = inter.storage.items(b, hzport::storage::Holder::Chest, false);
                for (i, s) in items.iter().enumerate() {
                    if let Some(s) = s {
                        println!("bonus: slot {i}: {} x{}", inter.db.items[s.item as usize].id, s.count);
                    }
                }
                let torches = [[0, -1], [1, 0], [0, 1], [-1, 0]].iter().filter(|d| player.state_name(player.world.block(b[0] + d[0], b[1], b[2] + d[1]).0) == "minecraft:torch").count();
                println!("bonus: {torches} torches");
            }
            return;
        }
        // HZ_HOLDERS: a chest, a double chest and a furnace: their screens, cooking, saving, breaking
        if std::env::var_os("HZ_HOLDERS").is_some() {
            use hzport::container::Container;
            hzport::lang_files::load(&paths.root);
            let mut gui = Gui::load(&paths.root).unwrap();
            inter.storage.cooking = hzport::storage::Cooking::load(&paths.root);
            println!("holders: {} cooking recipes", inter.storage.cooking.recipe_count());
            let reg = player.registry();
            let with = |name: &str, props: &[(&str, &str)]| {
                let mut st = reg.state(reg.default_state(name).unwrap()).unwrap().clone();
                for (k, v) in props {
                    st.properties.insert((*k).into(), (*v).into());
                }
                reg.id(&st).unwrap().0
            };
            let p = player.motion.position;
            let (x0, y0, z0) = (p.x.floor() as i32, p.y.floor() as i32 + 30, p.z.floor() as i32);
            let air = player.default_state("minecraft:air").unwrap();
            let stone = player.default_state("minecraft:stone").unwrap();
            let mut list = Vec::new();
            for x in x0 - 4..=x0 + 4 {
                for z in z0 - 4..=z0 + 4 {
                    list.push(([x, y0 - 1, z], stone));
                    for y in y0..y0 + 4 {
                        list.push(([x, y, z], air));
                    }
                }
            }
            let chest = [x0, y0, z0 + 2];
            let (left, right) = ([x0 + 2, y0, z0 + 2], [x0 + 3, y0, z0 + 2]);
            let furnace = [x0 - 2, y0, z0 + 2];
            list.push((chest, with("minecraft:chest", &[("facing", "north")])));
            // facing north: a left half joins east (clockwise)
            list.push((left, with("minecraft:chest", &[("facing", "north"), ("type", "left")])));
            list.push((right, with("minecraft:chest", &[("facing", "north"), ("type", "right")])));
            list.push((furnace, with("minecraft:furnace", &[("facing", "north")])));
            inter.set_blocks(&mut player, &mut s.meshes, &list);
            let shot = |c: &Container, name: &str, gui: &mut Gui, inv: &hzport::items::Inventory, db: &hzport::items::ItemDb| {
                let mut frame = vec![0x4208u16; 320 * 240];
                let mut batch = gui.batch();
                c.draw(gui, &mut batch, inv, db);
                gui.draw(&batch, &mut frame);
                png(&format!("{}/{name}.png", a[4]), &frame, 320, 240);
            };
            let ids: std::collections::HashMap<&str, u16> = ["minecraft:diamond", "minecraft:oak_log", "minecraft:iron_ore", "minecraft:coal"].iter().map(|n| (*n, inter.db.item(n).unwrap())).collect();
            let id = |n: &str| ids[n];
            // the chest: items in, closed, opened again
            let mut c = inter.open_holder(&player, chest).expect("a chest opens");
            let mut items = c.block_items().to_vec();
            items[0] = Some(hzport::items::Stack::new(id("minecraft:diamond"), 12));
            items[13] = Some(hzport::items::Stack::new(id("minecraft:oak_log"), 64));
            c.set_block_items(&items);
            inter.holder_store(&c, &player, 0);
            let c = inter.open_holder(&player, chest).unwrap();
            println!("holders: chest {:?} reopened: slot 0 {:?}, slot 13 {:?}", c.kind, c.block_items()[0].map(|s| s.count), c.block_items()[13].map(|s| s.count));
            shot(&c, "chest", &mut gui, &inter.inv, &inter.db);
            let c = inter.open_holder(&player, left).expect("a double chest opens");
            println!("holders: double chest {:?}, {} slots, title {}", c.kind, c.block_items().len(), c.title);
            shot(&c, "chest-double", &mut gui, &inter.inv, &inter.db);
            // the furnace: 3 iron ore, 1 coal, cooking
            let mut c = inter.open_holder(&player, furnace).expect("a furnace opens");
            let mut items = c.block_items().to_vec();
            items[0] = Some(hzport::items::Stack::new(id("minecraft:iron_ore"), 3));
            items[1] = Some(hzport::items::Stack::new(id("minecraft:coal"), 1));
            c.set_block_items(&items);
            inter.holder_store(&c, &player, 0);
            for t in 0..260 {
                inter.tick(&mut player, &mut s.meshes, 0, 0, false).unwrap();
                if t == 150 {
                    inter.holder_refresh(&mut c);
                    println!("holders: furnace at tick 150: {:?}, lit {:?}", c.furnace, player.state_prop(player.world.block(furnace[0], furnace[1], furnace[2]).0, "lit"));
                    shot(&c, "furnace", &mut gui, &inter.inv, &inter.db);
                }
            }
            inter.holder_refresh(&mut c);
            let name = |s: Option<hzport::items::Stack>| s.map(|s| (inter.db.items[s.item as usize].id.to_string(), s.count));
            println!("holders: furnace after 260 ticks: input {:?}, fuel {:?}, result {:?}", name(c.block_items()[0]), name(c.block_items()[1]), name(c.block_items()[2]));
            // saved and read back
            let dir = std::path::Path::new(&a[4]).join("holders-save");
            std::fs::create_dir_all(&dir).unwrap();
            inter.storage.save(&dir.join(hzport::storage::FILE), &inter.db);
            let mut again = hzport::storage::Storage::default();
            again.load(&dir.join(hzport::storage::FILE), &inter.db);
            println!("holders: saved and read back: {} holders, chest slot 0 {:?}", again.map.len(), again.items(chest, hzport::storage::Holder::Chest, false)[0].map(|s| s.count));
            // the chest broken: what it held drops
            let before = inter.drops.as_ref().map_or(0, |d| d.items.len());
            inter.set_blocks(&mut player, &mut s.meshes, &[(chest, air)]);
            println!("holders: chest broken: {} stacks dropped", inter.drops.as_ref().map_or(0, |d| d.items.len()) - before);
            return;
        }
        // HZ_CUSHION: a cushion placed on the ground, sat on, got up from (sneak), a picture, broken
        if std::env::var_os("HZ_CUSHION").is_some() {
            if let Some(m) = inter.mobs.as_mut() {
                m.spawning = false;
                m.list.clear();
            }
            let p = player.motion.position;
            let (x0, y0, z0) = (p.x.floor() as i32, p.y.floor() as i32 + 30, p.z.floor() as i32);
            let air = player.default_state("minecraft:air").unwrap();
            let stone = player.default_state("minecraft:stone").unwrap();
            let mut list = Vec::new();
            for x in x0 - 4..=x0 + 4 {
                for z in z0 - 4..=z0 + 4 {
                    list.push(([x, y0 - 1, z], stone));
                    for y in y0..y0 + 4 {
                        list.push(([x, y, z], air));
                    }
                }
            }
            inter.set_blocks(&mut player, &mut s.meshes, &list);
            player.motion.position = horizon_core::geometry::Vec3::new(f64::from(x0) + 0.5, f64::from(y0), f64::from(z0) + 0.5);
            player.motion.velocity = horizon_core::geometry::Vec3::ZERO;
            player.motion.yaw = 0.0;
            player.motion.pitch = 40.0;
            for _ in 0..5 {
                player.tick(keys_from(0)).unwrap();
                inter.tick(&mut player, &mut s.meshes, 0, 0, false).unwrap();
            }
            let cushion = inter.db.item("minecraft:red_cushion").unwrap();
            inter.inv.slots[0] = Some(hzport::items::Stack::new(cushion, 2));
            inter.inv.selected = 0;
            let ground = [x0, y0 - 1, z0 + 2];
            inter.target = Some((ground, [ground[0], ground[1] + 1, ground[2]]));
            inter.tick(&mut player, &mut s.meshes, hzport::keys::PLACE, hzport::keys::PLACE, false).unwrap();
            println!("cushion: placed {} at {:?}, {} left in hand", inter.cushions.list.len(), inter.cushions.list.first().map(|c| c.position), inter.inv.slots[0].map_or(0, |s| s.count));
            // a picture
            {
                let mut r = hzport::raster::Raster::new(320, 240, 32);
                let mut frame = vec![0u16; 320 * 240];
                let cam = player.camera();
                s.look_from(player.eye(), 32);
                r.render(&s, &cam);
                inter.draw_cushions(&player, &mut r, &cam);
                r.present(&mut frame, 320, 240);
                png(&format!("{}/cushion.png", a[4]), &frame, 320, 240);
            }
            // sit: look at it and use
            inter.inv.slots[0] = None;
            for _ in 0..5 {
                inter.tick(&mut player, &mut s.meshes, 0, 0, false).unwrap();
            }
            inter.tick(&mut player, &mut s.meshes, hzport::keys::PLACE, hzport::keys::PLACE, false).unwrap();
            for _ in 0..3 {
                inter.tick(&mut player, &mut s.meshes, 0, 0, false).unwrap();
            }
            println!("cushion: seated {:?}, riding {}, player at {:.2} {:.2} {:.2}", inter.cushions.seated, inter.riding(), player.motion.position.x, player.motion.position.y, player.motion.position.z);
            inter.tick(&mut player, &mut s.meshes, hzport::keys::SINK, hzport::keys::SINK, false).unwrap();
            println!("cushion: after sneaking seated {:?}, player y {:.2}", inter.cushions.seated, player.motion.position.y);
            // break: back off, look at it, hit
            player.motion.position = horizon_core::geometry::Vec3::new(f64::from(x0) + 0.5, f64::from(y0), f64::from(z0) + 0.5);
            for _ in 0..5 {
                inter.tick(&mut player, &mut s.meshes, 0, 0, false).unwrap();
            }
            let before = inter.drops.as_ref().map_or(0, |d| d.items.len());
            inter.tick(&mut player, &mut s.meshes, hzport::keys::BREAK, hzport::keys::BREAK, false).unwrap();
            println!("cushion: after the hit {} cushions, {} item(s) dropped", inter.cushions.list.len(), inter.drops.as_ref().map_or(0, |d| d.items.len()) - before);
            return;
        }
        // HZ_PAINT: paintings on a wall (picked sizes), a picture, one hit off, one whose wall goes
        if std::env::var_os("HZ_PAINT").is_some() {
            inter.paintings = hzport::paintings::Paintings::load(&paths.root);
            let p = player.motion.position;
            let (x0, y0, z0) = (p.x.floor() as i32, p.y.floor() as i32 + 30, p.z.floor() as i32);
            let air = player.default_state("minecraft:air").unwrap();
            let stone = player.default_state("minecraft:stone").unwrap();
            let mut list = Vec::new();
            for x in x0 - 8..=x0 + 8 {
                for z in z0 - 3..=z0 + 6 {
                    list.push(([x, y0 - 1, z], stone));
                    for y in y0..y0 + 7 {
                        list.push(([x, y, z], if z == z0 + 6 { stone } else { air }));
                    }
                }
            }
            inter.set_blocks(&mut player, &mut s.meshes, &list);
            player.motion.position = horizon_core::geometry::Vec3::new(f64::from(x0) + 0.5, f64::from(y0), f64::from(z0) - 2.5);
            player.motion.velocity = horizon_core::geometry::Vec3::ZERO;
            player.motion.yaw = 0.0;
            player.motion.pitch = -10.0;
            let painting = inter.db.item("minecraft:painting").unwrap();
            for (dx, dy) in [(-5, 2), (0, 1), (4, 3), (-2, 5)] {
                inter.inv.slots[0] = Some(hzport::items::Stack::new(painting, 1));
                inter.inv.selected = 0;
                let wall = [x0 + dx, y0 + dy, z0 + 6];
                inter.target = Some((wall, [wall[0], wall[1], wall[2] - 1]));
                for _ in 0..5 {
                    inter.tick(&mut player, &mut s.meshes, 0, 0, false).ok();
                }
                inter.tick(&mut player, &mut s.meshes, hzport::keys::PLACE, hzport::keys::PLACE, false).ok();
                println!("paint: at {dx} {dy}: {} paintings {:?}", inter.paintings.list.len(), inter.paintings.list.last().map(|p| (p.variant.to_string(), p.width, p.height)));
            }
            player.tick(keys_from(0)).unwrap();
            let mut r = hzport::raster::Raster::new(320, 240, 32);
            let mut frame = vec![0u16; 320 * 240];
            let cam = player.camera();
            s.look_from(player.eye(), 32);
            r.render(&s, &cam);
            inter.draw_paintings(&player, &mut r, &cam);
            r.present(&mut frame, 320, 240);
            png(&format!("{}/paintings.png", a[4]), &frame, 320, 240);
            // knock the wall out behind the first, then wait for the check
            if let Some(first) = inter.paintings.list.first().cloned() {
                let s2 = first.step();
                let behind = [first.pos[0] - s2[0], first.pos[1] - s2[1], first.pos[2] - s2[2]];
                inter.set_blocks(&mut player, &mut s.meshes, &[(behind, air)]);
                let before = inter.drops.as_ref().map_or(0, |d| d.items.len());
                for _ in 0..105 {
                    inter.tick(&mut player, &mut s.meshes, 0, 0, false).unwrap();
                }
                println!("paint: wall gone behind {}: {} paintings left, {} item(s) dropped", first.variant, inter.paintings.list.len(), inter.drops.as_ref().map_or(0, |d| d.items.len()) - before);
            }
            let dir = std::path::Path::new(&a[4]).join("paint-save");
            std::fs::create_dir_all(&dir).unwrap();
            inter.paintings.save(&dir.join(hzport::paintings::FILE));
            let mut again = hzport::paintings::Paintings::load(&paths.root);
            again.load_saved(&dir.join(hzport::paintings::FILE));
            println!("paint: saved and read back: {} paintings", again.list.len());
            return;
        }
        // HZ_BE: the block entities placed in a row, a picture
        if std::env::var_os("HZ_BE").is_some() {
            let reg = player.registry();
            let with = |name: &str, props: &[(&str, &str)]| {
                let mut st = reg.state(reg.default_state(name).unwrap()).unwrap().clone();
                for (k, v) in props {
                    st.properties.insert((*k).into(), (*v).into());
                }
                reg.id(&st).unwrap().0
            };
            let p = player.motion.position;
            let (x0, y0, z0) = (p.x.floor() as i32, p.y.floor() as i32 + 30, p.z.floor() as i32);
            let air = player.default_state("minecraft:air").unwrap();
            let stone = player.default_state("minecraft:stone").unwrap();
            let mut list = Vec::new();
            for x in x0 - 8..=x0 + 8 {
                for z in z0 - 2..=z0 + 8 {
                    list.push(([x, y0 - 1, z], stone));
                    for y in y0..y0 + 6 {
                        list.push(([x, y, z], air));
                    }
                }
            }
            let row = [
                with("minecraft:chest", &[("facing", "north")]),
                with("minecraft:shulker_box", &[("facing", "up")]),
                with("minecraft:red_shulker_box", &[("facing", "up")]),
                with("minecraft:white_banner", &[("rotation", "8")]),
                with("minecraft:bell", &[("attachment", "floor"), ("facing", "north")]),
                with("minecraft:decorated_pot", &[("facing", "north")]),
                with("minecraft:conduit", &[]),
                with("minecraft:end_portal", &[]),
                with("minecraft:ender_chest", &[("facing", "north")]),
                with("minecraft:lectern", &[("has_book", "true"), ("facing", "north")]),
            ];
            for (i, st) in row.iter().enumerate() {
                list.push(([x0 - 5 + i as i32, y0, z0 + 4], *st));
            }
            inter.set_blocks(&mut player, &mut s.meshes, &list);
            player.motion.position = horizon_core::geometry::Vec3::new(f64::from(x0) + 0.5, f64::from(y0) + 1.5, f64::from(z0) - 1.5);
            player.motion.yaw = 0.0;
            player.motion.pitch = 35.0;
            player.motion.velocity = horizon_core::geometry::Vec3::ZERO;
            inter.tick(&mut player, &mut s.meshes, 0, 0, true).unwrap();
            inter.tick(&mut player, &mut s.meshes, 0, 0, true).unwrap();
            for st in row.iter() {
                let name = player.state_name(*st);
                let rolled = inter.block_loot.as_mut().and_then(|l| l.player_drops(player.registry(), *st, &name, None, &mut player.world.random));
                let (fixed, harvest) = inter.db.drops(*st, &name, true);
                println!("be: {name}: mesh quads {}, loot table {:?}, fixed list {:?} harvest {harvest}", inter.models.quads_of(*st), rolled.map(|r| format!("{r:?}")), fixed.iter().map(|f| inter.db.items[f.item as usize].id.to_string()).collect::<Vec<_>>());
            }
{
                let mut gui = Gui::load(&paths.root).unwrap();
                let mut hand = hzport::hand::FirstPerson::load(&paths.root).unwrap();
                for item in ["minecraft:stone", "minecraft:chest", "minecraft:shulker_box", "minecraft:red_shulker_box", "minecraft:decorated_pot", "minecraft:white_banner", "minecraft:conduit", "minecraft:bell", "minecraft:shield"] {
                    for _ in 0..12 {
                        hand.tick(Some(item), 0.0, 0.0);
                    }
                    let mut screen = vec![0u16; 320 * 240];
                    let n = hand.draw(&mut screen, 320, 240, &mut gui, Some(item), 0xF0, 0.0, glam::Mat4::IDENTITY, 0.0, 0.0, None);
                    println!("be: hand {item}: {n} pixels");
                    if item == "minecraft:shulker_box" {
                        png(&format!("{}/hand-shulker.png", a[4]), &screen, 320, 240);
                    }
                }
            }
                        let mut r = hzport::raster::Raster::new(320, 240, 32);
            let mut frame = vec![0u16; 320 * 240];
            let cam = player.camera();
            s.look_from(player.eye(), 32);
            r.render(&s, &cam);
            let ms = inter.mobs.as_mut().unwrap();
            ms.draw(&mut r, &cam, &player.world, 0.0, false);
            ms.draw(&mut r, &cam, &player.world, 0.0, true);
            r.present(&mut frame, 320, 240);
            png(&format!("{}/be.png", a[4]), &frame, 320, 240);
            return;
        }
        // HZ_MISSING: every item without a GUI icon, every block with no mesh (not air, not a fluid)
        if std::env::var_os("HZ_MISSING").is_some() {
            let gui = Gui::load(&paths.root).unwrap();
            let no_icon: Vec<String> = inter.db.items.iter().filter(|i| hzport::hud::icon_for(&gui, &i.id).is_none()).map(|i| i.id.trim_start_matches("minecraft:").to_string()).collect();
            println!("missing: {} of {} items have no icon: {}", no_icon.len(), inter.db.items.len(), no_icon.join(" "));
            let mut gui = gui;
            let mut blank = Vec::new();
            for i in &inter.db.items {
                let Some(name) = hzport::hud::icon_for(&gui, &i.id) else { continue };
                let opaque = gui.sprite_pixels(&name).map_or(0, |(_, _, px)| px.iter().filter(|p| *p >> 24 > 0).count());
                if opaque < 8 {
                    blank.push(format!("{}({opaque})", i.id.trim_start_matches("minecraft:")));
                }
            }
            println!("missing: {} icons are (nearly) blank: {}", blank.len(), blank.join(" "));
            let reg = player.registry();
            let mut blocks: std::collections::BTreeSet<String> = Default::default();
            for id in 0..reg.len() as u32 {
                let name = player.state_name(id);
                if inter.models.quads_of(id) == 0 && !name.ends_with("air") && name != "minecraft:water" && name != "minecraft:lava" {
                    blocks.insert(name.trim_start_matches("minecraft:").to_string());
                }
            }
            println!("missing: {} blocks draw nothing: {}", blocks.len(), blocks.iter().cloned().collect::<Vec<_>>().join(" "));
            return;
        }
        // HZ_ROCKET: a rocket boosting a glide (speed with and without), and one launched off the ground
        if std::env::var_os("HZ_ROCKET").is_some() {
            if let Some(m) = inter.mobs.as_ref() {
                inter.db.equip = m.uses.equip.clone();
                inter.db.worn = m.uses.worn.clone();
            }
            let rocket = inter.db.item("minecraft:firework_rocket").unwrap();
            let elytra = inter.db.item("minecraft:elytra").unwrap();
            inter.inv.armor[1] = Some(hzport::items::Stack::new(elytra, 1));
            let p0 = player.motion.position;
            for boost in [false, true] {
                player.motion.position = horizon_core::geometry::Vec3::new(p0.x, p0.y + 60.0, p0.z);
                player.motion.velocity = horizon_core::geometry::Vec3::ZERO;
                player.motion.pitch = 0.0;
                player.motion.yaw = 0.0;
                // the worn elytra's glider flag, then a jump in the air starts gliding
                inter.tick(&mut player, &mut s.meshes, 0, 0, false).unwrap();
                player.motion.fall_flying = true;
                player.motion.velocity = horizon_core::geometry::Vec3::new(0.0, -0.3, 0.5);
                inter.inv.slots[0] = Some(hzport::items::Stack::new(rocket, 3));
                inter.inv.selected = 0;
                inter.target = None;
                let mut top = 0.0f64;
                for t in 0..30 {
                    player.tick(keys_from(0)).unwrap();
                    let press = if boost && t == 0 { hzport::keys::PLACE } else { 0 };
                    inter.tick(&mut player, &mut s.meshes, press, press, false).unwrap();
                    let v = player.motion.velocity;
                    top = top.max((v.x * v.x + v.y * v.y + v.z * v.z).sqrt());
                    if t < 4 || t % 10 == 0 {
                        println!("rocket:   t {t}: flying {} glider {} y {:.1} v {:.2} {:.2} {:.2}", player.motion.fall_flying, player.motion.glider, player.motion.position.y, v.x, v.y, v.z);
                    }
                }
                println!("rocket: boost {boost}: top speed {:.2} blocks/tick, gliding {}, rockets left {}, {} in flight", top, player.motion.fall_flying, inter.inv.slots[0].map_or(0, |s| s.count), inter.rockets.len());
            }
            // off the ground
            player.motion.position = p0;
            player.motion.fall_flying = false;
            player.motion.velocity = horizon_core::geometry::Vec3::ZERO;
            let below = [p0.x.floor() as i32, p0.y.floor() as i32 - 1, p0.z.floor() as i32 + 2];
            inter.target = Some((below, [below[0], below[1] + 1, below[2]]));
            inter.inv.slots[0] = Some(hzport::items::Stack::new(rocket, 1));
            inter.tick(&mut player, &mut s.meshes, hzport::keys::PLACE, hzport::keys::PLACE, false).ok();
            let start = inter.rockets.first().map(|r| r.position.y);
            let mut t = 0;
            let mut last = 0.0;
            while !inter.rockets.is_empty() && t < 100 {
                last = inter.rockets[0].position.y;
                inter.tick(&mut player, &mut s.meshes, 0, 0, false).unwrap();
                t += 1;
            }
            println!("rocket: launched at y {:?}, burst after {t} ticks at y {last:.1}", start);
            return;
        }
        // HZ_EYE: an Eye of Ender thrown (where it flies) and a ring of frames filled
        if std::env::var_os("HZ_EYE").is_some() {
            hzport::lang_files::load(&paths.root);
            inter.seed = 42;
            let eye = inter.db.item("minecraft:ender_eye").unwrap();
            inter.inv.slots[0] = Some(hzport::items::Stack::new(eye, 5));
            inter.inv.selected = 0;
            inter.target = None;
            player.motion.pitch = -60.0;
            let start = player.motion.position;
            inter.tick(&mut player, &mut s.meshes, hzport::keys::PLACE, hzport::keys::PLACE, false).unwrap();
            println!("eye: thrown: {} in flight, {} eyes left in hand", inter.eyes.len(), inter.inv.slots[0].map_or(0, |s| s.count));
            let rings = hzport::ender::stronghold_chunks(42);
            println!("eye: nearest stronghold chunk to spawn {:?} (of {})", hzport::ender::nearest(&rings, [start.x, start.y, start.z]), rings.len());
            for t in 0..90 {
                inter.tick(&mut player, &mut s.meshes, 0, 0, false).unwrap();
                if t % 15 == 0 && let Some(e) = inter.eyes.first() {
                    println!("eye: tick {t}: at {:.1} {:.1} {:.1} (from {:.1} {:.1} {:.1})", e.position.x, e.position.y, e.position.z, start.x, start.y, start.z);
                }
            }
            println!("eye: after 90 ticks {} in flight, {} dropped items", inter.eyes.len(), inter.drops.as_ref().map_or(0, |d| d.items.len()));
            // a ring of frames, eleven filled, facing the centre
            let reg = player.registry();
            let frame = |facing: &str, eye: bool| {
                let mut st = reg.state(reg.default_state("minecraft:end_portal_frame").unwrap()).unwrap().clone();
                st.properties.insert("facing".into(), facing.into());
                st.properties.insert("eye".into(), if eye { "true" } else { "false" }.into());
                reg.id(&st).unwrap().0
            };
            let c = [start.x.floor() as i32 + 4, start.y.floor() as i32 + 3, start.z.floor() as i32];
            let mut list = Vec::new();
            for i in -1..=1 {
                for (d, f) in [([i, -2], "south"), ([i, 2], "north"), ([-2, i], "east"), ([2, i], "west")] {
                    let last = d == [1, 2];
                    list.push(([c[0] + d[0], c[1], c[2] + d[1]], frame(f, !last)));
                }
            }
            inter.set_blocks(&mut player, &mut s.meshes, &list);
            let last = [c[0] + 1, c[1], c[2] + 2];
            inter.target = Some((last, [last[0], last[1] + 1, last[2]]));
            inter.tick(&mut player, &mut s.meshes, hzport::keys::PLACE, hzport::keys::PLACE, false).ok();
            let name = |p: [i32; 3]| player.state_name(player.world.block(p[0], p[1], p[2]).0);
            println!("eye: last frame eye={:?}, centre {}, corner {}", player.state_prop(player.world.block(last[0], last[1], last[2]).0, "eye"), name(c), name([c[0] + 1, c[1], c[2] - 1]));
            return;
        }
        // HZ_FALL: sand and an anvil set in the air fall as entities and land
        if std::env::var_os("HZ_FALL").is_some() {
            hzport::lang_files::load(&paths.root);
            let mut level = hzport::worlds::Level { commands: true, difficulty: 2, seed: 42, ..Default::default() };
            let mut chat = hzport::commands::Chat::default();
            let p = player.motion.position;
            let (x, y, z) = (p.x.floor() as i32 + 2, p.y.floor() as i32, p.z.floor() as i32);
            for line in [format!("setblock {x} {} {z} minecraft:sand", y + 6), format!("setblock {x} {} {z} minecraft:gravel", y + 9), format!("setblock {} {} {z} minecraft:anvil", x + 1, y + 12)] {
                let before = chat.lines.len();
                let mut ctx = hzport::commands::Ctx { player: &mut player, inter: &mut inter, meshes: &mut s.meshes, level: &mut level, nether: false };
                chat.run(&line, &mut ctx);
                for (t, _, _) in &chat.lines[before..] {
                    println!("fall: /{line} -> {t}");
                }
            }
            let name = |player: &Player, p: [i32; 3]| player.state_name(player.world.block(p[0], p[1], p[2]).0);
            let mut shot = false;
            for tick in 0..80 {
                player.tick(keys_from(0)).unwrap();
                inter.tick(&mut player, &mut s.meshes, 0, 0, false).unwrap();
                if tick % 5 == 0 || inter.falling.is_empty() {
                    println!("fall: tick {tick}: {} falling at {:?}", inter.falling.len(), inter.falling.iter().map(|f| (player.state_name(f.state), (f.position.y * 10.0).round() / 10.0)).collect::<Vec<_>>());
                }
                if !shot && inter.falling.len() >= 2 && tick > 6 {
                    shot = true;
                    let mut r = hzport::raster::Raster::new(320, 240, 32);
                    let mut frame = vec![0u16; 320 * 240];
                    player.motion.pitch = -30.0;
                    player.motion.yaw = -90.0;
                    let cam = player.camera();
                    s.look_from(player.eye(), 32);
                    r.render(&s, &cam);
                    inter.draw_tnt(&player, &mut r, &s.atlas, &cam, 0.0);
                    r.present(&mut frame, 320, 240);
                    png(&format!("{}/fall.png", a[4]), &frame, 320, 240);
                }
                if inter.falling.is_empty() && tick > 3 {
                    break;
                }
            }
            for dy in -2..14 {
                let n = name(&player, [x, y + dy, z]);
                let n2 = name(&player, [x + 1, y + dy, z]);
                if n != "minecraft:air" || n2 != "minecraft:air" {
                    println!("fall: y {}: {n} | {n2}", y + dy);
                }
            }
            return;
        }
        // HZ_CHATKEYS: typing, suggestions, Tab, the caret, the history, and a picture
        if std::env::var_os("HZ_CHATKEYS").is_some() {
            use hzport::menu::Nav;
            hzport::lang_files::load(&paths.root);
            let mut gui = Gui::load(&paths.root).unwrap();
            let mut level = hzport::worlds::Level { commands: true, difficulty: 2, seed: 42, ..Default::default() };
            let mut chat = hzport::commands::Chat::default();
            chat.open("/", &inter, &player, true);
            let press = |chat: &mut hzport::commands::Chat, nav: Nav, what: &str, player: &mut Player, inter: &mut hzport::interact::Interact, s: &mut hzport::scene::Scene, level: &mut hzport::worlds::Level| {
                let mut ctx = hzport::commands::Ctx { player, inter, meshes: &mut s.meshes, level, nether: false };
                chat.input(&nav, &mut ctx);
                let (cursor, sugg, sel) = chat.state();
                println!("keys: {what:<10} -> {:?} caret {cursor}, {} suggestions {:?} (selected {sel})", chat.input, sugg.len(), sugg.iter().take(6).collect::<Vec<_>>());
            };
            let typed = |t: &str| Nav { text: t.chars().collect(), ..Default::default() };
            let tab = || Nav { tab: true, ..Default::default() };
            press(&mut chat, typed("gi"), "type gi", &mut player, &mut inter, &mut s, &mut level);
            press(&mut chat, tab(), "tab", &mut player, &mut inter, &mut s, &mut level);
            press(&mut chat, typed(" "), "space", &mut player, &mut inter, &mut s, &mut level);
            press(&mut chat, tab(), "tab", &mut player, &mut inter, &mut s, &mut level);
            press(&mut chat, tab(), "tab again", &mut player, &mut inter, &mut s, &mut level);
            press(&mut chat, typed(" dia"), "type dia", &mut player, &mut inter, &mut s, &mut level);
            {
                let mut frame = vec![0x4208u16; 320 * 240];
                let mut batch = gui.batch();
                chat.draw(&gui, &mut batch);
                gui.draw(&batch, &mut frame);
                png(&format!("{}/chat-suggest.png", a[4]), &frame, 320, 240);
            }
            press(&mut chat, tab(), "tab", &mut player, &mut inter, &mut s, &mut level);
            press(&mut chat, Nav { left: true, ..Default::default() }, "left", &mut player, &mut inter, &mut s, &mut level);
            press(&mut chat, Nav { left: true, ..Default::default() }, "left", &mut player, &mut inter, &mut s, &mut level);
            press(&mut chat, typed("X"), "type X", &mut player, &mut inter, &mut s, &mut level);
            press(&mut chat, Nav { text: vec![char::from(8u8)], ..Default::default() }, "delete", &mut player, &mut inter, &mut s, &mut level);
            press(&mut chat, Nav { right: true, ..Default::default() }, "right", &mut player, &mut inter, &mut s, &mut level);
            press(&mut chat, Nav { enter: true, ..Default::default() }, "enter", &mut player, &mut inter, &mut s, &mut level);
            chat.open("/", &inter, &player, true);
            press(&mut chat, typed("se"), "type se", &mut player, &mut inter, &mut s, &mut level);
            press(&mut chat, Nav { up: true, ..Default::default() }, "up", &mut player, &mut inter, &mut s, &mut level);
            press(&mut chat, Nav { down: true, ..Default::default() }, "down", &mut player, &mut inter, &mut s, &mut level);
            for (t, _, _) in &chat.lines {
                println!("keys: chat line: {t}");
            }
            let _ = &mut gui;
            return;
        }
        // HZ_COMMANDS: the chat's commands, their answers and the parser's memory
        if std::env::var_os("HZ_COMMANDS").is_some() {
            hzport::lang_files::load(&paths.root);
            let mut level = hzport::worlds::Level { commands: true, difficulty: 2, seed: 42, ..Default::default() };
            let mut chat = hzport::commands::Chat::default();
            let h0 = CUR.load(SeqCst);
            let t = Instant::now();
            {
                let a = CUR.load(SeqCst);
                let d = horizon_motion_core::command::vanilla::build();
                let b = CUR.load(SeqCst);
                println!("cmd: dispatcher alone {} KB", (b as i64 - a as i64) >> 10);
                drop(d);
            }
            chat.open("/", &inter, &player, true);
            println!("cmd: parser built in {:.0} ms, {} KB", t.elapsed().as_secs_f64() * 1000.0, (CUR.load(SeqCst) as i64 - h0 as i64) >> 10);
            let list = [
                "help", "setblock ~ ~-1 ~ minecraft:gold_block", "setblock ~1 ~ ~ minecraft:oak_stairs[facing=east]", "fill ~1 ~ ~1 ~3 ~2 ~3 minecraft:glass hollow", "fill ~ ~ ~ ~100 ~100 ~100 stone",
                "give @s minecraft:diamond 70", "give @s stone", "give @p minecraft:nope", "tp @s ~ ~10 ~", "tp 0.5 120 0.5",
                "gamemode creative", "gamemode survival", "summon minecraft:zombie ~2 ~ ~", "summon creeper ~3 ~ ~", "kill @e[type=zombie]",
                "effect give @s speed 30 1", "effect give @s minecraft:instant_health", "effect clear @s",
                "xp add @s 5 levels", "xp add @s 30 points", "xp query @s levels", "clear @s minecraft:diamond 10", "difficulty hard", "difficulty",
                "seed", "time set day", "weather clear", "gamerule keep_inventory", "gamerule keep_inventory true", "gamerule keep_inventory", "gamerule random_tick_speed 10", "gamerule random_tick_speed", "gibberish", "give @s", "kill @s", "say hello",
            ];
            for line in list {
                let before = chat.lines.len();
                let mut ctx = hzport::commands::Ctx { player: &mut player, inter: &mut inter, meshes: &mut s.meshes, level: &mut level, nether: false };
                let done = chat.run(line, &mut ctx);
                for (text, colour, _) in &chat.lines[before..] {
                    println!("cmd: /{line} -> {}{text}{}", if *colour == hzport::commands::RED { "[red] " } else { "" }, if done.mode || done.moved { "  (mode/moved)" } else { "" });
                }
            }
            let p = player.motion.position;
            println!("cmd: player at {:.1} {:.1} {:.1}, health {}, xp level {}, mode {:?}, diamonds {}", p.x, p.y, p.z, player.motion.health.health(), inter.xp.experience.level, level.mode,
                inter.inv.slots.iter().flatten().filter(|s| &*inter.db.items[s.item as usize].id == "minecraft:diamond").map(|s| u32::from(s.count)).sum::<u32>());
            chat.close();
            println!("cmd: after closing, {} KB above the start", (CUR.load(SeqCst) as i64 - h0 as i64) >> 10);
            return;
        }
        // HZ_DEATH: dying (a zombie's hit, a fall), the death message, what
        // drops, respawning, the death screens and hardcore's hearts
        if std::env::var_os("HZ_DEATH").is_some() {
            use hzport::menu::{Menu, Screen, Settings};
            hzport::lang_files::load(&paths.root);
            let mut gui = Gui::load(&paths.root).unwrap();
            let mut menu = Menu::new(&paths.root);
            let settings = Settings::default();
            let mut r = hzport::raster::Raster::new(320, 240, 32);
            let mut frame = vec![0u16; 320 * 240];
            let spawn = [player.motion.position.x.floor() as i32, player.motion.position.y.floor() as i32, player.motion.position.z.floor() as i32];
            let mut world = |player: &mut Player, frame: &mut Vec<u16>, r: &mut hzport::raster::Raster| {
                let at = player.motion.position;
                let cam = player.camera_bobbed(at, player.hurt_tilt(0.0));
                s.look_from(player.eye(), 32);
                r.render(&s, &cam);
                r.present(frame, 320, 240);
            };
            // hardcore's hearts, 13 health
            let _ = player.motion.set_health(13.0, false);
            world(&mut player, &mut frame, &mut r);
            let mut hud = Hud::default();
            hud.hardcore = true;
            let batch = hud.batch(&gui, &mut player, 0, false);
            gui.draw(&batch, &mut frame);
            png(&format!("{}/hardcore-hud.png", a[4]), &frame, 320, 240);
            // a zombie's killing hit
            player.attacker = Some("minecraft:zombie".into());
            let out = player.hurt_caused_by("minecraft:mob_attack", 100.0, true, 1);
            player.read_events();
            println!("death: zombie hit {:?}, health {}, last hit {:?}: \"{}\"", out.map(|o| o.hurt), player.motion.health.health(), player.last_hit, player.death_message(-64));
            // what drops: three stacks, armour, 5 levels
            let id = |n: &str| inter.db.item(n).unwrap();
            inter.inv.slots[0] = Some(hzport::items::Stack::new(id("minecraft:diamond"), 64));
            inter.inv.slots[20] = Some(hzport::items::Stack::new(id("minecraft:stone"), 12));
            inter.inv.armor[0] = Some(hzport::items::Stack::new(id("minecraft:iron_helmet"), 1));
            inter.xp.experience.level = 5;
            inter.xp.experience.total = 160;
            let (d0, o0) = (inter.drops.as_ref().map_or(0, |d| d.items.len()), inter.xp.orbs.len());
            let score = inter.died(&player);
            let (d1, o1) = (inter.drops.as_ref().map_or(0, |d| d.items.len()), inter.xp.orbs.len());
            let orb_xp: u32 = inter.xp.orbs.iter().map(|o| o.value).sum();
            println!("death: score {score}, {} items dropped, {} orbs worth {orb_xp} xp, inventory left {}", d1 - d0, o1 - o0, inter.inv.slots.iter().chain(inter.inv.armor.iter()).filter(|s| s.is_some()).count());
            // the death screen over the tilted world, its buttons a second later
            player.death_time = Some(20);
            let message = player.death_message(-64);
            for (name, hardcore, screen) in [("death", false, Screen::Dead), ("death-hardcore", true, Screen::Dead), ("death-confirm", false, Screen::DeathConfirm)] {
                menu.died(message.clone(), score, hardcore);
                if screen != Screen::Dead {
                    menu.open(screen);
                }
                std::thread::sleep(std::time::Duration::from_millis(1100));
                world(&mut player, &mut frame, &mut r);
                let mut hud = Hud::default();
                hud.hardcore = hardcore;
                let mut batch = hud.batch(&gui, &mut player, 0, true);
                menu.draw(&gui, &mut batch, &settings);
                gui.draw(&batch, &mut frame);
                png(&format!("{}/{name}.png", a[4]), &frame, 320, 240);
            }
            // the buttons: select on the first (Respawn) answers it
            menu.died(message.clone(), score, false);
            let nav = hzport::menu::Nav { select: true, ..Default::default() };
            let mut s2 = settings;
            println!("death: select at once -> {:?}", menu.input(&nav, &mut s2));
            std::thread::sleep(std::time::Duration::from_millis(1100));
            println!("death: select after a second -> {:?}", menu.input(&nav, &mut s2));
            // respawning: a new player at the spawn
            player.respawn(spawn).unwrap();
            inter.respawned(&mut player);
            println!("death: respawned at {:?}, health {}, food {}, death time {:?}", player.motion.position, player.motion.health.health(), player.motion.health.food.food, player.death_time);
            // a fall
            let out = player.hurt("minecraft:fall", 100.0);
            player.read_events();
            println!("death: fall {out}, \"{}\"", player.death_message(-64));
            player.respawn(spawn).unwrap();
            // out of the world
            player.motion.position.y = -200.0;
            println!("death: void \"{}\"", player.death_message(-64));
            player.respawn(spawn).unwrap();
            // spectator: hardcore after Spectate World
            player.set_spectator();
            let mut hud = Hud::default();
            hud.spectator = true;
            world(&mut player, &mut frame, &mut r);
            let batch = hud.batch(&gui, &mut player, 0, false);
            gui.draw(&batch, &mut frame);
            png(&format!("{}/spectator.png", a[4]), &frame, 320, 240);
            let lv = hzport::worlds::Level { name: "hc".into(), mode: hzport::worlds::GameMode::Spectator, hardcore: true, ..Default::default() };
            let dir = std::path::Path::new(&a[4]).join("hc-save");
            std::fs::create_dir_all(&dir).unwrap();
            lv.save(&dir).unwrap();
            println!("death: spectator saved and read back: {:?}", hzport::worlds::Level::load(&dir).map(|l| (l.mode, l.hardcore)));
            return;
        }
        // HZ_STATIONS: the enchanting table and the anvil, their screens
        if std::env::var_os("HZ_STATIONS").is_some() {
            use hzport::container::Container;
            use hzport::station::Which;
            hzport::lang_files::load(&paths.root);
            let mut gui = Gui::load(&paths.root).unwrap();
            let ids: std::collections::HashMap<&str, u16> = ["minecraft:diamond_sword", "minecraft:lapis_lazuli", "minecraft:book", "minecraft:iron_sword"].into_iter().map(|n| (n, inter.db.item(n).unwrap())).collect();
            let id = |n: &str| ids[n];
            let mut inv = hzport::items::Inventory::default();
            let mut frame = vec![0u16; 320 * 240];
            let mut hud = Hud::default();
            let mut shot = |c: &mut Container, gui: &mut Gui, inter: &mut hzport::interact::Interact, inv: &hzport::items::Inventory, name: &str, frame: &mut Vec<u16>, player: &mut Player| {
                frame.fill(0x4208);
                c.prepare(gui);
                let mut batch = hud.batch(gui, player, 0, true);
                c.draw(gui, &mut batch, inv, &inter.db);
                gui.draw(&batch, frame);
                if let Some((x, y, open, flip)) = c.book(1.0)
                    && let Some(m) = inter.mobs.as_mut()
                    && let Some(model) = m.models.get(hzport::mobs::BOOK_MODEL)
                {
                    hzport::heads::draw_gui_book(model, &mut m.textures, frame, x, y, open, flip);
                }
                png(&format!("{}/{name}.png", a[4]), frame, 320, 240);
            };
            let t0 = CUR.load(SeqCst);
            let mut c = Container::open_station(Which::Enchanting, &inter.db, [0, 64, 0], &paths.root, 15, 12345, 30, false);
            println!("stations: enchanting data in memory {} KB", (CUR.load(SeqCst) as i64 - t0 as i64) >> 10);
            c.put(0, Some(hzport::items::Stack::new(id("minecraft:diamond_sword"), 1)), &inter.db);
            c.put(1, Some(hzport::items::Stack::new(id("minecraft:lapis_lazuli"), 10)), &inter.db);
            let st = c.station.as_ref().unwrap();
            println!("stations: offers {:?} clues {:?}", st.offers.costs, st.offers.clues);
            for _ in 0..12 {
                c.tick();
            }
            shot(&mut c, &mut gui, &mut inter, &inv, "st0-enchanting", &mut frame, &mut player);
            c.press(Some(2), &mut inv, &inter.db);
            let sword = c.grid()[0].unwrap();
            println!("stations: enchanted -> {:?}; levels spent {}, lapis left {:?}, new seed {}", hzport::tooltip::lines(&inter.db, sword).iter().map(|l| l.plain()).collect::<Vec<_>>(), c.spent, c.grid()[1].map(|s| s.count), c.seed);
            shot(&mut c, &mut gui, &mut inter, &inv, "st2-enchanted", &mut frame, &mut player);
            // a book on the table
            let mut c = Container::open_station(Which::Enchanting, &inter.db, [0, 64, 0], &paths.root, 15, 777, 30, false);
            c.put(0, Some(hzport::items::Stack::new(id("minecraft:book"), 1)), &inter.db);
            c.put(1, Some(hzport::items::Stack::new(id("minecraft:lapis_lazuli"), 3)), &inter.db);
            c.press(Some(2), &mut inv, &inter.db);
            let book = c.grid()[0].unwrap();
            println!("stations: book -> {:?}", hzport::tooltip::lines(&inter.db, book).iter().map(|l| l.plain()).collect::<Vec<_>>());
            // the anvil: that book onto a fresh iron sword
            let mut c = Container::open_station(Which::Anvil, &inter.db, [0, 64, 0], &paths.root, 0, 1, 30, false);
            c.put(0, Some(hzport::items::Stack::new(id("minecraft:iron_sword"), 1)), &inter.db);
            let mut sharp = horizon_motion_core::items::ItemStack::new("minecraft:enchanted_book", 1);
            sharp.data_mut().stored_enchantments.push((std::sync::Arc::from("minecraft:sharpness"), 3));
            let _ = book;
            c.put(1, inter.db.from_stack(&sharp), &inter.db);
            let st = c.station.as_ref().unwrap();
            println!("stations: anvil cost {}, result {:?}", st.anvil.cost, st.result(&inter.db).map(|r| hzport::tooltip::lines(&inter.db, r).iter().map(|l| l.plain()).collect::<Vec<_>>()));
            shot(&mut c, &mut gui, &mut inter, &inv, "st1-anvil", &mut frame, &mut player);
            c.press(None, &mut inv, &inter.db);
            println!("stations: took {:?}, spent {}, slots now {:?}, anvil used {:?}", c.carried().map(|s| hzport::tooltip::name(&inter.db, s)), c.spent, c.grid(), c.anvil_used);
            return;
        }
        // HZ_CARTS: minecarts on a track (powered start, riding, TNT) and an
        // end crystal; a picture of them
        if std::env::var_os("HZ_CARTS").is_some() {
            use hzport::keys::{FORWARD, SINK};
            let (px, pz) = (p.x.floor() as i32, p.z.floor() as i32);
            let y0 = 150;
            let reg = player.registry();
            let st = |n: &str| reg.default_state(n).unwrap();
            let (air, stone) = (st("minecraft:air"), st("minecraft:stone"));
            for x in px - 14..=px + 18 {
                for z in pz - 10..=pz + 10 {
                    for y in y0 + 1..y0 + 8 {
                        let _ = player.world.set(x, y, z, air);
                    }
                    let _ = player.world.set(x, y0, z, stone);
                }
            }
            if let Some(m) = inter.mobs.as_mut() {
                m.spawning = false;
                m.list.clear();
            }
            let all: Vec<[i32; 3]> = (px - 14..=px + 18).flat_map(|x| (pz - 10..=pz + 10).flat_map(move |z| (y0..y0 + 8).map(move |y| [x, y, z]))).collect();
            inter.models.remesh(&mut player.world, &mut s.meshes, &all);
            let rz = pz + 3;
            // the redstone blocks beside the first two rails, then the track
            for x in [px - 12, px - 11] {
                inter.place_at(&mut player, &mut s.meshes, "minecraft:redstone_block", [x, y0, rz + 1], [x, y0 + 1, rz + 1], true);
            }
            // the block at the track's start a resting cart pushes off
            inter.place_at(&mut player, &mut s.meshes, "minecraft:stone", [px - 13, y0, rz], [px - 13, y0 + 1, rz], true);
            for x in px - 12..=px + 16 {
                let rail = if x <= px - 11 { "minecraft:powered_rail" } else { "minecraft:rail" };
                inter.place_at(&mut player, &mut s.meshes, rail, [x, y0, rz], [x, y0 + 1, rz], true);
            }
            for _ in 0..4 {
                inter.tick(&mut player, &mut s.meshes, 0, 0, true).unwrap();
            }
            let name = |player: &Player, x: i32| player.state_name(player.world.block(x, y0 + 1, rz).0);
            println!("carts: track {} {:?} .. {} .. {}; chest quads {}", name(&player, px - 12), player.state_prop(player.world.block(px - 12, y0 + 1, rz).0, "powered"), name(&player, px), name(&player, px + 16), inter.models.quads_of(st("minecraft:chest").0));
            let place = |inter: &mut hzport::interact::Interact, player: &Player, x: i32, item: &str| {
                let d = inter.drops.as_ref().unwrap();
                let w = hzport::carts::CartWorld { world: &player.world, registry: player.registry(), facts: &d.facts, collisions: player.collisions() };
                inter.mobs.as_mut().unwrap().carts.place_cart(&w, [x, y0 + 1, rz], item)
            };
            let home = horizon_core::geometry::Vec3::new(f64::from(px) + 0.5, f64::from(y0 + 1), f64::from(pz) - 3.5);
            // A: a cart on the powered start
            println!("carts: placed on the powered rail {}", place(&mut inter, &player, px - 12, "minecraft:minecart"));
            for t in 0..=60 {
                if t % 15 == 0 {
                    let c = &inter.mobs.as_ref().unwrap().carts.list[0];
                    println!("carts: tick {t}: cart at x {:.2} y {:.2}, speed {:.3}", c.position.x - f64::from(px), c.position.y, c.velocity.x);
                }
                player.motion.position = home;
                inter.tick(&mut player, &mut s.meshes, 0, 0, true).unwrap();
            }
            inter.mobs.as_mut().unwrap().carts.list.clear();
            // B: riding, the forward key pushing east (yaw -90)
            place(&mut inter, &player, px, "minecraft:minecart");
            let id = inter.mobs.as_ref().unwrap().carts.list[0].id;
            inter.mobs.as_mut().unwrap().carts.riding = Some(id);
            player.motion.yaw = -90.0;
            for t in 0..=60 {
                inter.tick(&mut player, &mut s.meshes, FORWARD, 0, true).unwrap();
                if t % 20 == 0 {
                    let c = &inter.mobs.as_ref().unwrap().carts.list[0];
                    println!("carts: riding tick {t}: cart x {:.2} speed {:.4}, player at x {:.2} y {:.2} (riding {})", c.position.x - f64::from(px), c.velocity.x, player.motion.position.x - f64::from(px), player.motion.position.y, inter.riding());
                }
            }
            inter.tick(&mut player, &mut s.meshes, SINK, SINK, true).unwrap();
            println!("carts: after sneak: riding {}, player at x {:.2} y {:.2} z {:.2}", inter.riding(), player.motion.position.x - f64::from(px), player.motion.position.y, player.motion.position.z - f64::from(pz));
            inter.mobs.as_mut().unwrap().carts.list.clear();
            // the picture: each kind on the track, a crystal on obsidian
            for (k, item) in ["minecraft:minecart", "minecraft:chest_minecart", "minecraft:furnace_minecart", "minecraft:hopper_minecart", "minecraft:tnt_minecart"].iter().enumerate() {
                place(&mut inter, &player, px - 4 + 2 * k as i32, item);
            }
            let obsidian = [px + 2, y0, pz - 1];
            let _ = player.world.set(obsidian[0], obsidian[1], obsidian[2], st("minecraft:obsidian"));
            inter.models.remesh(&mut player.world, &mut s.meshes, &[obsidian]);
            {
                let d = inter.drops.as_ref().unwrap();
                let w = hzport::carts::CartWorld { world: &player.world, registry: player.registry(), facts: &d.facts, collisions: player.collisions() };
                let m = inter.mobs.as_mut().unwrap();
                println!("carts: crystal on stone {}, on obsidian {}", m.carts.place_crystal(&w, [px + 4, y0, pz - 1], &[]), m.carts.place_crystal(&w, obsidian, &[]));
            }
            player.motion.position = horizon_core::geometry::Vec3::new(f64::from(px) + 0.5, f64::from(y0 + 1), f64::from(pz) - 5.5);
            player.motion.yaw = 0.0;
            player.motion.pitch = 20.0;
            for _ in 0..3 {
                inter.tick(&mut player, &mut s.meshes, 0, 0, true).unwrap();
            }
            for x in px - 8..=px + 8 {
                for z in rz - 1..=rz + 1 {
                    let b = player.world.block(x, y0 + 1, z);
                    if b != air && player.state_name(b.0) != "minecraft:rail" {
                        println!("carts: block at x {} z {}: {}", x - px, z - pz, player.state_name(b.0));
                    }
                }
            }
            println!("carts: carts at {:?}", inter.mobs.as_ref().unwrap().carts.list.iter().map(|c| (c.kind, (c.position.x - f64::from(px) * 1.0) as f32)).collect::<Vec<_>>());
            let mut r = hzport::raster::Raster::new(320, 240, 32);
            let mut frame = vec![0u16; 320 * 240];
            let cam = player.camera();
            s.look_from(player.eye(), 32);
            r.render(&s, &cam);
            inter.draw_mob_blocks(&player, &mut r, &s.atlas, &cam, 0.0);
            r.present(&mut frame, 320, 240);
            png(&format!("{}/carts.png", a[4]), &frame, 320, 240);
            // close up: the hopper and TNT carts (x 2.5, 4.5)
            player.motion.position = horizon_core::geometry::Vec3::new(f64::from(px) + 3.5, f64::from(y0 + 1), f64::from(rz) - 2.0);
            player.motion.pitch = 35.0;
            let mut r = hzport::raster::Raster::new(320, 240, 32);
            let cam = player.camera();
            s.look_from(player.eye(), 32);
            r.render(&s, &cam);
            inter.draw_mob_blocks(&player, &mut r, &s.atlas, &cam, 0.0);
            r.present(&mut frame, 320, 240);
            png(&format!("{}/carts2.png", a[4]), &frame, 320, 240);
            // C: the TNT cart lit with flint and steel
            let tnt = inter.mobs.as_ref().unwrap().carts.list.iter().position(|c| c.kind == hzport::carts::CartKind::Tnt).unwrap();
            let lit = inter.mobs.as_mut().unwrap().carts.interact(tnt, Some("minecraft:flint_and_steel"), player.motion.position, false);
            let solid = |player: &Player| all.iter().filter(|p| player.world.block(p[0], p[1], p[2]) != air).count();
            let before = solid(&player);
            for _ in 0..90 {
                player.motion.position = home;
                inter.tick(&mut player, &mut s.meshes, 0, 0, true).unwrap();
            }
            let carts = &inter.mobs.as_ref().unwrap().carts;
            println!("carts: TNT lit {lit:?}; after 90 ticks {} carts left ({:?}), blocks {} -> {}", carts.list.len(), carts.list.iter().map(|c| c.kind).collect::<Vec<_>>(), before, solid(&player));
            // D: the crystal hit (the TNT's blast took the first)
            {
                let d = inter.drops.as_ref().unwrap();
                let w = hzport::carts::CartWorld { world: &player.world, registry: player.registry(), facts: &d.facts, collisions: player.collisions() };
                let ok = inter.mobs.as_mut().unwrap().carts.place_crystal(&w, obsidian, &[]);
                println!("carts: crystal placed again {ok} (obsidian still {})", player.state_name(player.world.block(obsidian[0], obsidian[1], obsidian[2]).0));
            }
            let before = solid(&player);
            let fx = inter.mobs.as_mut().unwrap().carts.hit_crystal(0);
            println!("carts: crystal hit -> {} effects", fx.len());
            if let hzport::carts::Effect::Explode(at, power) = fx[0] {
                println!("carts: blast at {:.1} {:.1} {:.1} power {power}", at[0] - f64::from(px), at[1], at[2] - f64::from(pz));
            }
            inter.queue_cart_fx(fx);
            player.motion.position = home;
            inter.tick(&mut player, &mut s.meshes, 0, 0, true).unwrap();
            println!("carts: crystals left {}, blocks {} -> {}, drops on the ground {}", inter.mobs.as_ref().unwrap().carts.crystals.len(), before, solid(&player), inter.drops.as_ref().unwrap().items.len());
            return;
        }
        // HZ_PORTAL: an obsidian frame lit with flint and steel, the player
        // standing in it: the portal and the travel
        if std::env::var_os("HZ_PORTAL").is_some() {
            let (px, pz) = (p.x.floor() as i32, p.z.floor() as i32);
            let y0 = 150;
            let reg = player.registry();
            let (air, stone, obsidian) = (reg.default_state("minecraft:air").unwrap(), reg.default_state("minecraft:stone").unwrap(), reg.default_state("minecraft:obsidian").unwrap());
            for x in px - 6..=px + 6 {
                for z in pz - 6..=pz + 6 {
                    for y in y0 + 1..y0 + 8 {
                        let _ = player.world.set(x, y, z, air);
                    }
                    let _ = player.world.set(x, y0, z, stone);
                }
            }
            // a 4 x 5 frame along x at z = pz + 2: inside x px..px+1, y y0+2..y0+4
            for x in px - 1..=px + 2 {
                for y in y0 + 1..=y0 + 5 {
                    if x == px - 1 || x == px + 2 || y == y0 + 1 || y == y0 + 5 {
                        let _ = player.world.set(x, y, pz + 2, obsidian);
                    }
                }
            }
            player.motion.position = horizon_core::geometry::Vec3::new(f64::from(px) + 0.5, f64::from(y0 + 1), f64::from(pz) + 0.5);
            let lit = inter.use_item_at(&mut player, &mut s.meshes, "minecraft:flint_and_steel", [px, y0 + 1, pz + 2], [px, y0 + 2, pz + 2], false);
            let portals = (px - 1..=px + 2).flat_map(|x| (y0 + 1..=y0 + 5).map(move |y| (x, y))).filter(|&(x, y)| player.state_name(player.world.block(x, y, pz + 2).0).starts_with("minecraft:nether_portal")).count();
            println!("portal: flint and steel used {lit}; {portals} portal blocks: {}", player.state_name(player.world.block(px, y0 + 2, pz + 2).0));
            player.motion.position = horizon_core::geometry::Vec3::new(f64::from(px) + 1.0, f64::from(y0 + 2), f64::from(pz) + 2.5);
            for t in 0..100 {
                player.motion.position = horizon_core::geometry::Vec3::new(f64::from(px) + 1.0, f64::from(y0 + 2), f64::from(pz) + 2.5);
                inter.tick(&mut player, &mut s.meshes, 0, 0, false).unwrap();
                if inter.travel.is_some() {
                    println!("portal: travel after {} ticks from {:?} (progress {:.2})", t + 1, inter.travel, inter.portal_progress(false));
                    break;
                }
            }
            return;
        }
        // HZ_KILLS: what kills drop: a burning cow, Looting III, a wither's kill
        if std::env::var_os("HZ_KILLS").is_some() {
            let (px, pz) = (p.x.floor() as i32, p.z.floor() as i32);
            let y0 = 150;
            let (air, grass) = (player.default_state("minecraft:air").unwrap(), player.default_state("minecraft:grass_block").unwrap());
            for x in px - 12..=px + 12 {
                for z in pz - 12..=pz + 12 {
                    for y in y0 + 1..y0 + 8 {
                        let _ = player.world.set(x, y, z, horizon_world::registry::BlockStateId(air));
                    }
                    let _ = player.world.set(x, y0, z, horizon_world::registry::BlockStateId(grass));
                }
            }
            let home = horizon_core::geometry::Vec3::new(f64::from(px) + 0.5, f64::from(y0 + 1), f64::from(pz) + 0.5);
            player.motion.position = home;
            if let Some(m) = inter.mobs.as_mut() {
                m.spawning = false;
                m.list.clear();
            }
            let mut sword = horizon_motion_core::items::ItemStack::new("minecraft:diamond_sword", 1);
            sword.data_mut().enchantments.push((std::sync::Arc::from("minecraft:sharpness"), 5));
            let plain_sword = sword.clone();
            sword.data_mut().enchantments.push((std::sync::Arc::from("minecraft:looting"), 3));
            let count_drops = |inter: &hzport::interact::Interact| {
                let mut t: std::collections::BTreeMap<String, u32> = Default::default();
                for i in &inter.drops.as_ref().unwrap().items {
                    *t.entry(i.stack.item.to_string()).or_default() += i.stack.count;
                }
                t
            };
            // kill `n` of `kind` with `held`, each set burning when `burning`
            let mut kill = |inter: &mut hzport::interact::Interact, player: &mut Player, kind: &str, n: usize, held: &horizon_motion_core::items::ItemStack, burning: bool| {
                inter.drops.as_mut().unwrap().items.clear();
                inter.inv.slots[0] = inter.db.from_stack(held);
                inter.inv.selected = 0;
                for k in 0..n {
                    let at = [f64::from(px) + 2.5, f64::from(y0 + 1), f64::from(pz) + 0.5 + (k % 5) as f64 * 0.01];
                    let id = inter.with_mobs(player, |m, env| {
                        let facts = m.biome_facts(&env.player.world, env.biomes, at[0] as i32, at[1] as i32, at[2] as i32);
                        m.spawn_from_egg(kind, at, &facts)
                    }).flatten().unwrap();
                    for _ in 0..40 {
                        player.motion.position = home;
                        let alive = inter.with_mobs(player, |m, env| {
                            let Some(i) = m.list.iter().position(|x| x.id == id) else { return false };
                            if burning {
                                m.list[i].fire_ticks = 100;
                            }
                            m.attack(i, env, 100);
                            true
                        }).unwrap_or(false);
                        inter.tick(player, &mut s.meshes, 0, 0, true).unwrap();
                        if !alive {
                            break;
                        }
                    }
                }
                // the items fall and settle
                for _ in 0..5 {
                    player.motion.position = home;
                    inter.tick(player, &mut s.meshes, 0, 0, true).unwrap();
                }
                count_drops(inter)
            };
            println!("kills: 20 cows, Sharpness V: {:?}", kill(&mut inter, &mut player, "cow", 20, &plain_sword, false));
            println!("kills: 20 burning cows, Sharpness V: {:?}", kill(&mut inter, &mut player, "cow", 20, &plain_sword, true));
            println!("kills: 20 cows, Looting III: {:?}", kill(&mut inter, &mut player, "cow", 20, &sword, false));
            println!("kills: 20 zombies, Sharpness V: {:?}", kill(&mut inter, &mut player, "zombie", 20, &plain_sword, false));
            println!("kills: 20 zombies, Looting III: {:?}", kill(&mut inter, &mut player, "zombie", 20, &sword, false));
            // a wither's kill: a pig it hurt (last_hurt_by) dies
            inter.drops.as_mut().unwrap().items.clear();
            let wither_at = [f64::from(px) - 6.5, f64::from(y0 + 1), f64::from(pz) + 0.5];
            let pig_at = [f64::from(px) + 3.5, f64::from(y0 + 1), f64::from(pz) + 3.5];
            let r = inter.with_mobs(&mut player, |m, env| {
                let facts = m.biome_facts(&env.player.world, env.biomes, pig_at[0] as i32, pig_at[1] as i32, pig_at[2] as i32);
                let w = m.spawn_from_egg("wither", wither_at, &facts)?;
                let pig = m.spawn_from_egg("pig", pig_at, &facts)?;
                let i = m.list.iter().position(|x| x.id == pig)?;
                let age = m.list[i].age as i32;
                let p = &mut m.list[i];
                p.ai.last_hurt_by = Some(horizon_motion_core::mobs::Who::Mob(w));
                p.ai.last_hurt_by_time = age;
                p.health = 0.0;
                Some((w, pig))
            }).flatten();
            for _ in 0..3 {
                player.motion.position = home;
                inter.tick(&mut player, &mut s.meshes, 0, 0, true).unwrap();
            }
            let pos = [pig_at[0].floor() as i32, pig_at[1].floor() as i32, pig_at[2].floor() as i32];
            println!("kills: wither {:?}: block where the pig died {}, drops {:?}", r, player.state_name(player.world.block(pos[0], pos[1], pos[2]).0), count_drops(&inter));
            return;
        }
        // HZ_FEED: items used on mobs (`Mobs::interact`): what each did
        if std::env::var_os("HZ_FEED").is_some() {
            let (px, pz) = (p.x.floor() as i32, p.z.floor() as i32);
            let y0 = 150;
            let (air, stone) = (player.default_state("minecraft:air").unwrap(), player.default_state("minecraft:stone").unwrap());
            for x in px - 10..=px + 10 {
                for z in pz - 10..=pz + 10 {
                    for y in y0 + 1..y0 + 6 {
                        let _ = player.world.set(x, y, z, horizon_world::registry::BlockStateId(air));
                    }
                    let _ = player.world.set(x, y0, z, horizon_world::registry::BlockStateId(stone));
                }
            }
            player.motion.position = horizon_core::geometry::Vec3::new(f64::from(px) + 0.5, f64::from(y0 + 1), f64::from(pz) + 0.5);
            if let Some(m) = inter.mobs.as_mut() {
                m.spawning = false;
                m.list.clear();
            }
            let spawn = |inter: &mut hzport::interact::Interact, player: &mut Player, k: &str, dx: i32, dz: i32| -> u32 {
                let at = [f64::from(px + dx) + 0.5, f64::from(y0 + 1), f64::from(pz + dz) + 0.5];
                inter.with_mobs(player, |m, env| {
                    let facts = m.biome_facts(&env.player.world, env.biomes, at[0] as i32, at[1] as i32, at[2] as i32);
                    m.spawn_from_egg(k, at, &facts)
                }).flatten().unwrap()
            };
            let use_on = |inter: &mut hzport::interact::Interact, player: &mut Player, id: u32, item: &str| {
                let r = inter.with_mobs(player, |m, env| {
                    let i = m.list.iter().position(|m| m.id == id)?;
                    let mut out = hzport::mobs::Outcome::default();
                    let used = m.interact(i, item, env, &mut out, false);
                    Some((used, out.items.iter().map(|(i, c, _)| format!("{c} {i}")).collect::<Vec<_>>(), out.particles.len()))
                });
                r.flatten()
            };
            let state = |inter: &hzport::interact::Interact, id: u32| {
                inter.mobs.as_ref().unwrap().list.iter().find(|m| m.id == id).map(|m| format!("tame {} owner {} sitting {} love {} age {} sheared {} health {:.0} color {}", m.extra.tame, m.extra.owner.is_some(), m.extra.sitting, m.extra.in_love, m.extra.age, m.extra.sheared, m.health, m.extra.color))
            };
            let parrot = spawn(&mut inter, &mut player, "parrot", 1, 1);
            for k in 1..=40 {
                let r = use_on(&mut inter, &mut player, parrot, "minecraft:wheat_seeds");
                if inter.mobs.as_ref().unwrap().list.iter().any(|m| m.id == parrot && m.extra.tame) {
                    println!("feed: parrot tamed after {k} seeds ({r:?})");
                    break;
                }
            }
            println!("feed: parrot {:?}", state(&inter, parrot));
            let wolf = spawn(&mut inter, &mut player, "wolf", -1, 1);
            for k in 1..=20 {
                use_on(&mut inter, &mut player, wolf, "minecraft:bone");
                if inter.mobs.as_ref().unwrap().list.iter().any(|m| m.id == wolf && m.extra.tame) {
                    println!("feed: wolf tamed after {k} bones");
                    break;
                }
            }
            println!("feed: wolf {:?}; sit/stand: {:?} -> {:?}", state(&inter, wolf), use_on(&mut inter, &mut player, wolf, "").map(|u| u.0.handled), state(&inter, wolf));
            println!("feed: wolf red dye {:?} -> {:?}", use_on(&mut inter, &mut player, wolf, "minecraft:red_dye").map(|u| u.0), state(&inter, wolf));
            let sheep = spawn(&mut inter, &mut player, "sheep", 3, -2);
            println!("feed: sheep blue dye {:?} -> {:?}", use_on(&mut inter, &mut player, sheep, "minecraft:blue_dye").map(|u| u.0.consume), state(&inter, sheep));
            println!("feed: sheep shears {:?} -> {:?}", use_on(&mut inter, &mut player, sheep, "minecraft:shears"), state(&inter, sheep));
            let golem = spawn(&mut inter, &mut player, "snow_golem", -3, -2);
            println!("feed: snow golem shears {:?} -> {:?}", use_on(&mut inter, &mut player, golem, "minecraft:shears"), state(&inter, golem));
            let iron = spawn(&mut inter, &mut player, "iron_golem", 5, 5);
            if let Some(m) = inter.mobs.as_mut().unwrap().list.iter_mut().find(|m| m.id == iron) {
                m.health = 50.0;
            }
            println!("feed: iron golem ingot {:?} -> {:?}", use_on(&mut inter, &mut player, iron, "minecraft:iron_ingot").map(|u| u.0.consume), state(&inter, iron));
            let cow = spawn(&mut inter, &mut player, "cow", 0, 4);
            println!("feed: cow bucket {:?}", use_on(&mut inter, &mut player, cow, "minecraft:bucket").map(|u| u.0));
            let cow2 = spawn(&mut inter, &mut player, "cow", 1, 4);
            println!("feed: cows wheat {:?} {:?}", use_on(&mut inter, &mut player, cow, "minecraft:wheat").map(|u| (u.0.consume, u.2)), use_on(&mut inter, &mut player, cow2, "minecraft:wheat").map(|u| u.0.consume));
            let cows = |inter: &hzport::interact::Interact| inter.mobs.as_ref().unwrap().list.iter().filter(|m| m.kind.id.as_str() == "minecraft:cow").map(|m| m.extra.age).collect::<Vec<_>>();
            for t in 0..400 {
                player.motion.position = horizon_core::geometry::Vec3::new(f64::from(px) + 0.5, f64::from(y0 + 1), f64::from(pz) + 0.5);
                inter.tick(&mut player, &mut s.meshes, 0, 0, true).unwrap();
                if cows(&inter).len() > 2 {
                    println!("feed: a calf after {t} ticks: cows' ages {:?}", cows(&inter));
                    break;
                }
            }
            println!("feed: cows now {:?}", cows(&inter));
            return;
        }
        // HZ_SHOOT=shooter[,target]: on a platform in the sky, the shooter 8
        // blocks from its target (a mob, or the player when none): the
        // projectiles in flight, the target's health, a picture mid-flight
        if let Ok(spec) = std::env::var("HZ_SHOOT") {
            let mut parts = spec.split(',');
            let shooter = parts.next().unwrap_or("snow_golem").to_string();
            let target = parts.next().map(str::to_string);
            let (px, pz) = (p.x.floor() as i32, p.z.floor() as i32);
            let y0 = 150;
            let (air, stone) = (player.default_state("minecraft:air").unwrap(), player.default_state("minecraft:stone").unwrap());
            for x in px - 8..=px + 8 {
                for z in pz - 4..=pz + 14 {
                    for y in y0 + 1..y0 + 10 {
                        let _ = player.world.set(x, y, z, horizon_world::registry::BlockStateId(air));
                    }
                    let _ = player.world.set(x, y0, z, horizon_world::registry::BlockStateId(stone));
                }
            }
            if let Some(m) = inter.mobs.as_mut() {
                m.spawning = false;
                m.list.clear();
            }
            let spawn = |inter: &mut hzport::interact::Interact, player: &mut Player, k: &str, at: [f64; 3]| {
                inter.with_mobs(player, |m, env| {
                    let facts = m.biome_facts(&env.player.world, env.biomes, at[0] as i32, at[1] as i32, at[2] as i32);
                    m.spawn_from_egg(k, at, &facts)
                }).flatten()
            };
            let s_id = spawn(&mut inter, &mut player, &shooter, [f64::from(px) + 0.5, f64::from(y0 + 1), f64::from(pz) + 10.5]);
            let t_id = target.as_deref().and_then(|t| spawn(&mut inter, &mut player, t, [f64::from(px) + 0.5, f64::from(y0 + 1), f64::from(pz) + 2.5]));
            // the player watches from the side (or is the target, in front)
            player.motion.position = horizon_core::geometry::Vec3::new(f64::from(px) + if t_id.is_some() { 8.5 } else { 0.5 }, f64::from(y0 + 1), f64::from(pz) + if t_id.is_some() { 6.5 } else { 2.5 });
            player.motion.yaw = if t_id.is_some() { 90.0 } else { 0.0 };
            player.motion.pitch = 5.0;
            println!("shoot: {shooter} {s_id:?} at {} {t_id:?}", target.as_deref().unwrap_or("the player"));
            let mut gui = Gui::load(&paths.root).unwrap();
            let mut r = hzport::raster::Raster::new(320, 240, 32);
            let mut frame = vec![0u16; 320 * 240];
            let (mut flown, mut shot_pic, mut since) = (0usize, false, 0);
            let health0 = player.motion.health.health();
            for tick in 0..400 {
                player.tick(keys_from(0)).unwrap();
                inter.tick(&mut player, &mut s.meshes, 0, 0, false).unwrap();
                let ms = inter.mobs.as_ref().unwrap();
                let n = ms.projectiles.len() + ms.fangs.iter().filter(|f| f.started).count();
                flown = flown.max(n);
                let th = t_id.and_then(|id| ms.list.iter().find(|m| m.id == id)).map(|m| (m.health, m.hurt_time));
                if tick % 20 == 0 || (n > 0 && !shot_pic) {
                    println!("shoot: tick {tick}: {n} in flight ({} fangs, {} mobs) {:?}, target {:?}, player {:.1}, arrows {}", ms.fangs.len(), ms.list.len(), ms.projectiles.iter().map(|p| p.kind.id()).collect::<Vec<_>>(), th, player.motion.health.health(), inter.arrows.len());
                }
                since = if n > 0 { since + 1 } else { 0 };
                if since == 5 && !shot_pic {
                    shot_pic = true;
                    if let Some(pr) = inter.mobs.as_ref().unwrap().projectiles.first() {
                        let e = player.eye();
                        let (dx, dy, dz) = (pr.position.x - e[0], pr.position.y - e[1], pr.position.z - e[2]);
                        player.motion.yaw = (-dx.atan2(dz)).to_degrees() as f32;
                        player.motion.pitch = (-dy.atan2((dx * dx + dz * dz).sqrt())).to_degrees() as f32;
                    }
                    let cam = player.camera();
                    s.look_from(player.eye(), 32);
                    r.render(&s, &cam);
                    let ms = inter.mobs.as_mut().unwrap();
                    ms.draw(&mut r, &cam, &player.world, 0.0, false);
                    ms.draw(&mut r, &cam, &player.world, 0.0, true);
                    inter.draw_mob_blocks(&player, &mut r, &s.atlas, &cam, 0.0);
                    inter.draw_thrown(&mut r, &cam, &mut gui, 0.0);
                    r.present(&mut frame, 320, 240);
                    {
                        let mut hud = Hud::default();
                        let ms = inter.mobs.as_ref().unwrap();
                        hud.bosses = ms.list.iter().filter(|w| w.species() == horizon_motion_core::mobs::Species::Wither && w.alive()).map(|w| ("Wither".to_string(), w.health / w.attrs.max_health, "purple")).collect();
                        let batch = hud.batch(&gui, &mut player, 0, false);
                        gui.draw(&batch, &mut frame);
                    }
                    png(&format!("{}/shoot.png", a[4]), &frame, 320, 240);
                }
            }
            println!("shoot: at most {flown} in flight; player health {health0:.1} -> {:.1}", player.motion.health.health());
            return;
        }
        // HZ_WORN: a snow golem, a mooshroom, an iron golem offering its
        // poppy and an enderman with a block, ahead, with what they wear
        if std::env::var_os("HZ_WORN").is_some() {
            let top = |player: &Player, x: i32, z: i32| (-64..320).rev().find(|&y| player.world.block(x, y, z).0 != 0).unwrap_or(64);
            let (px, pz) = (p.x.floor() as i32, p.z.floor() as i32);
            let air = player.default_state("minecraft:air").unwrap();
            let _ = top;
            // a clear floor in the open sky
            let y0 = 150;
            let stone = player.default_state("minecraft:stone").unwrap();
            for x in px - 6..=px + 6 {
                for z in pz - 2..=pz + 10 {
                    for y in y0 + 1..y0 + 8 {
                        let _ = player.world.set(x, y, z, horizon_world::registry::BlockStateId(air));
                    }
                    let _ = player.world.set(x, y0, z, horizon_world::registry::BlockStateId(stone));
                }
            }
            let grass = player.default_state("minecraft:grass_block").unwrap();
            for (i, k) in ["snow_golem", "mooshroom", "iron_golem", "enderman"].iter().enumerate() {
                let x = px - 3 + i as i32 * 2;
                let at = [f64::from(x) + 0.5, f64::from(y0 + 1), f64::from(pz + 7) + 0.5];
                let id = inter.with_mobs(&mut player, |m, env| {
                    let facts = m.biome_facts(&env.player.world, env.biomes, at[0] as i32, at[1] as i32, at[2] as i32);
                    m.spawn_from_egg(k, at, &facts)
                });
                if let (Some(Some(id)), Some(ms)) = (id, inter.mobs.as_mut())
                    && let Some(m) = ms.list.iter_mut().find(|m| m.id == id)
                {
                    m.no_ai = true;
                    for y in [&mut m.yaw, &mut m.previous_yaw, &mut m.body_yaw, &mut m.previous_body_yaw, &mut m.head_yaw, &mut m.previous_head_yaw] {
                        *y = 180.0;
                    }
                    if *k == "enderman" {
                        m.extra.carried = Some(horizon_world::registry::BlockStateId(grass));
                    }
                    if *k == "iron_golem" {
                        m.extra.counter = 400;
                    }
                }
            }
            player.motion.position = horizon_core::geometry::Vec3::new(f64::from(px) + 0.5, f64::from(y0 + 1), f64::from(pz) + 0.5);
            player.motion.yaw = 0.0;
            player.motion.pitch = 10.0;
            // three evoker fangs, a tick apart, in front
            if let Some(ms) = inter.mobs.as_mut() {
                for k in 0..3 {
                    ms.add_fangs([f64::from(px) - 1.0 + f64::from(k), f64::from(y0 + 1), f64::from(pz) + 3.5], 0.0, k, 0);
                }
            }
            for _ in 0..12 {
                inter.tick(&mut player, &mut s.meshes, 0, 0, true).unwrap();
            }
            let mut r = hzport::raster::Raster::new(320, 240, 32);
            let mut frame = vec![0u16; 320 * 240];
            let cam = player.camera();
            s.look_from(player.eye(), 32);
            r.render(&s, &cam);
            let ms = inter.mobs.as_mut().unwrap();
            ms.draw(&mut r, &cam, &player.world, 0.0, false);
            ms.draw(&mut r, &cam, &player.world, 0.0, true);
            inter.draw_mob_blocks(&player, &mut r, &s.atlas, &cam, 0.0);
            r.present(&mut frame, 320, 240);
            png(&format!("{}/worn.png", a[4]), &frame, 320, 240);
            println!("worn: {} blocks drawn", inter.mobs.as_ref().unwrap().worn_blocks(&cam, &player.world, 0.0, 64.0).len());
            return;
        }
        // HZ_WATER=<ticks>: the water around the player before and after that
        // much play, and what each lost water block became
        if let Ok(ticks) = std::env::var("HZ_WATER") {
            let ticks: u32 = ticks.parse().unwrap_or(2000);
            let (px, pz) = (p.x.floor() as i32, p.z.floor() as i32);
            let mut is_water = std::collections::HashMap::<u32, bool>::new();
            let mut scan = |player: &Player| {
                let mut found = Vec::new();
                for x in px - 48..=px + 48 {
                    for z in pz - 48..=pz + 48 {
                        for y in -64..320 {
                            let id = player.world.block(x, y, z).0;
                            if *is_water.entry(id).or_insert_with(|| player.state_name(id) == "minecraft:water") {
                                found.push((x, y, z));
                            }
                        }
                    }
                }
                found
            };
            // HZ_WALK: by the nearest sea, away 200 blocks and back: its water
            // before and after, and the edits the walk left in it
            if std::env::var_os("HZ_WALK").is_some() {
                let g = &s.endless.as_ref().unwrap().generator;
                let water_id = player.default_state("minecraft:water").unwrap();
                let mut sea = None;
                'find: for d in 0..64i32 {
                    for cz in -d..=d {
                        for cx in -d..=d {
                            if cx.abs().max(cz.abs()) != d {
                                continue;
                            }
                            let (x, z) = (px.div_euclid(16) + cx, pz.div_euclid(16) + cz);
                            let c = g.chunk(x, z);
                            let sec = &c.sections[((62 - c.min_y()) >> 4) as usize];
                            let w = (0..256).filter(|i| sec.blocks.get(horizon_render_core::chunk::index(i & 15, 62 & 15, i >> 4)) == water_id).count();
                            if w > 200 {
                                sea = Some((x * 16 + 8, z * 16 + 8));
                                break 'find;
                            }
                        }
                    }
                }
                let (sx, sz) = sea.expect("a sea within 64 chunks");
                let count = |player: &Player| {
                    let mut n = 0;
                    for x in sx - 40..=sx + 40 {
                        for z in sz - 40..=sz + 40 {
                            for y in 40..=62 {
                                if player.world.block(x, y, z).0 == water_id {
                                    n += 1;
                                }
                            }
                        }
                    }
                    n
                };
                let go = |player: &mut Player, s: &mut hzport::scene::Scene, inter: &mut hzport::interact::Interact, x: i32, z: i32, ticks: u32| {
                    player.motion.position = horizon_core::geometry::Vec3::new(f64::from(x) + 0.5, 100.0, f64::from(z) + 0.5);
                    hzport::interact::stream_endless(s, player, inter, true).unwrap();
                    let _ = hzport::interact::stream(s, player, inter);
                    for _ in 0..ticks {
                        player.motion.position = horizon_core::geometry::Vec3::new(f64::from(x) + 0.5, 100.0, f64::from(z) + 0.5);
                        player.motion.velocity = horizon_core::geometry::Vec3::new(0.0, 0.0, 0.0);
                        inter.tick(player, &mut s.meshes, 0, 0, true).unwrap();
                        let _ = hzport::interact::stream(s, player, inter);
                    }
                };
                let mut r = hzport::raster::Raster::new(320, 240, 16);
                let mut frame = vec![0u16; 320 * 240];
                let mut shot = |player: &mut Player, s: &mut hzport::scene::Scene, name: &str| {
                    player.motion.position = horizon_core::geometry::Vec3::new(f64::from(sx) + 0.5, 72.0, f64::from(sz) - 20.5);
                    player.motion.pitch = 25.0;
                    player.motion.yaw = 0.0;
                    let cam = player.camera();
                    s.look_from(player.eye(), 16);
                    r.render(s, &cam);
                    r.present(&mut frame, 320, 240);
                    png(&format!("{}/{name}.png", a[4]), &frame, 320, 240);
                    println!("water: {name}: {} meshes", s.meshes.len());
                };
                go(&mut player, &mut s, &mut inter, sx, sz - 20, 400);
                // HZ_WATER_SAVE: a creative save standing on the shore, facing the sea (+z)
                if std::env::var_os("HZ_WATER_SAVE").is_some() {
                    let (x, z) = (sx, (sz - 60..sz).rev().find(|&z| (-64..320).rev().find(|&y| player.world.block(sx, y, z).0 != 0).unwrap_or(0) > 62).unwrap_or(sz - 20));
                    let y = (-64..320).rev().find(|&y| player.world.block(x, y, z).0 != 0).unwrap_or(70) + 1;
                    let level = hzport::worlds::Level {
                        name: "Sea".into(),
                        seed,
                        mode: hzport::worlds::GameMode::Creative,
                        hardcore: false,
                        difficulty: 2,
                        commands: false,
                        last_played: 4_102_444_800_000,
                        player: Some(hzport::worlds::PlayerData { pos: [f64::from(x) + 0.5, f64::from(y), f64::from(z) - 1.5], yaw: 0.0, pitch: 20.0, health: 20.0, food: 20, saturation: 5.0, ..Default::default() }),
                        area: 0,
                        bonus_chest: false,
                    structures: true,
                    };
                    let dir = std::path::PathBuf::from(&a[4]).join("seasave");
                    std::fs::create_dir_all(&dir).unwrap();
                    level.save(&dir).unwrap();
                    println!("water: saved the shore at {x} {y} {z} into {}", dir.display());
                    return;
                }
                shot(&mut player, &mut s, "walk0");
                let n0 = count(&player);
                let e0 = inter.edits.0.len();
                println!("water: sea at {sx} {sz}: {n0} water blocks within 40, {e0} edits");
                // away, in steps (the ring of loaded chunks passes over it)
                for k in 1..=20 {
                    go(&mut player, &mut s, &mut inter, sx + k * 10, sz, 20);
                }
                for k in (0..20).rev() {
                    go(&mut player, &mut s, &mut inter, sx + k * 10, sz, 20);
                }
                go(&mut player, &mut s, &mut inter, sx, sz - 20, 100);
                shot(&mut player, &mut s, "walk1");
                let n1 = count(&player);
                let mut kinds = std::collections::BTreeMap::<String, usize>::new();
                for (&p, &st) in &inter.edits.0 {
                    if (p[0] - sx).abs() <= 40 && (p[2] - sz).abs() <= 40 && p[1] <= 62 {
                        *kinds.entry(player.state_name(st)).or_default() += 1;
                    }
                }
                println!("water: back: {n1} water blocks; {} edits, at the sea: {kinds:?}", inter.edits.0.len());
                return;
            }
            // a 7x7 pool, two deep, in front of the player
            let top = |player: &Player, x: i32, z: i32| (-64..320).rev().find(|&y| player.world.block(x, y, z).0 != 0).unwrap_or(64);
            let y0 = top(&player, px, pz + 8).min(200);
            let (water, air) = (player.default_state("minecraft:water").unwrap(), player.default_state("minecraft:air").unwrap());
            for x in px - 3..=px + 3 {
                for z in pz + 5..=pz + 11 {
                    for y in y0 - 1..=y0 + 6 {
                        let _ = player.world.set(x, y, z, horizon_world::registry::BlockStateId(if y <= y0 { water } else { air }));
                    }
                }
            }
            player.motion.position = horizon_core::geometry::Vec3::new(f64::from(px) + 0.5, f64::from(y0) + 3.0, f64::from(pz) + 2.5);
            player.motion.pitch = 35.0;
            player.motion.yaw = 0.0;
            let mut r = hzport::raster::Raster::new(320, 240, 16);
            let mut frame = vec![0u16; 320 * 240];
            let mut shot = |player: &Player, s: &mut hzport::scene::Scene, name: &str| {
                let cam = player.camera();
                s.look_from(player.eye(), 16);
                r.render(s, &cam);
                r.present(&mut frame, 320, 240);
                png(&format!("{}/{name}.png", a[4]), &frame, 320, 240);
            };
            shot(&player, &mut s, "w0");
            let before = scan(&player);
            println!("water: {} blocks before (pool at y {y0})", before.len());
            let mut animations = hzport::atlas::Animations::open(&paths.atlas.with_file_name(hzport::atlas::ANIMATIONS));
            println!("water: animations {}", animations.is_some());
            let mut r2 = hzport::raster::Raster::new(320, 240, 16);
            let mut sea = std::collections::BTreeMap::<String, usize>::new();
            for x in px - 48..=px + 48 {
                for z in pz - 48..=pz + 48 {
                    for y in 55..=62 {
                        *sea.entry(player.state_name(player.world.block(x, y, z).0)).or_default() += 1;
                    }
                }
            }
            println!("water: y 55..62 holds {sea:?}; loaded chunks {}", player.world.chunks.len());
            for tick in 0..ticks {
                player.tick(keys_from(0)).unwrap();
                inter.tick(&mut player, &mut s.meshes, 0, 0, false).unwrap();
                if let Some(an) = animations.as_mut() {
                    let cam = player.camera();
                    s.look_from(player.eye(), 16);
                    r2.render(&s, &cam);
                    an.tick(&mut s.atlas, &r2.layers_drawn);
                    r2.layers_drawn.fill(0);
                }
                if tick % 500 == 499 {
                    println!("water: tick {tick}: {} blocks", scan(&player).len());
                }
            }
            let mut became = std::collections::BTreeMap::<String, usize>::new();
            for &(x, y, z) in &before {
                let n = player.state_name(player.world.block(x, y, z).0);
                if n != "minecraft:water" {
                    *became.entry(n).or_default() += 1;
                }
            }
            println!("water: lost blocks became {became:?}");
            shot(&player, &mut s, "w1");
            return;
        }
        if let Ok(ticks) = std::env::var("HZ_USES") {
            let ticks: u32 = ticks.parse().unwrap_or(600);
            let (px, pz) = (p.x.floor() as i32, p.z.floor() as i32);
            let top = |player: &Player, x: i32, z: i32| (-64..320).rev().find(|&y| player.world.block(x, y, z).0 != 0).unwrap_or(64);
            let name = |player: &Player, x: i32, y: i32, z: i32| player.state_name(player.world.block(x, y, z).0);
            // clear a 9x9 pad of whatever grows on the ground, planks on it
            let (dirt, planks, log, air) = (player.default_state("minecraft:grass_block").unwrap(), player.default_state("minecraft:oak_planks").unwrap(), player.default_state("minecraft:oak_log").unwrap(), player.default_state("minecraft:air").unwrap());
            let y0 = top(&player, px, pz + 8).min(200);
            for x in px - 5..=px + 5 {
                for z in pz + 3..=pz + 13 {
                    for y in y0 + 1..y0 + 8 {
                        let _ = player.world.set(x, y, z, horizon_world::registry::BlockStateId(air));
                    }
                    let _ = player.world.set(x, y0, z, horizon_world::registry::BlockStateId(dirt));
                }
            }
            for (item, x) in [("minecraft:iron_hoe", px - 4), ("minecraft:iron_shovel", px - 2), ("minecraft:bone_meal", px)] {
                let used = inter.use_item_at(&mut player, &mut s.meshes, item, [x, y0, pz + 4], [x, y0 + 1, pz + 4], false);
                println!("uses: {item} on grass: used {used} -> {} (above: {}), held {:?}", name(&player, x, y0, pz + 4), name(&player, x, y0 + 1, pz + 4), inter.inv.slots[inter.inv.selected].map(|s| inter.db.stack(s).damage));
            }
            let _ = player.world.set(px + 2, y0 + 1, pz + 4, horizon_world::registry::BlockStateId(log));
            let used = inter.use_item_at(&mut player, &mut s.meshes, "minecraft:iron_axe", [px + 2, y0 + 1, pz + 4], [px + 2, y0 + 1, pz + 3], false);
            println!("uses: iron_axe on a log: used {used} -> {}", name(&player, px + 2, y0 + 1, pz + 4));
            // a 5x5x3 block of planks, fire lit on the ground beside it
            for x in px - 2..=px + 2 {
                for z in pz + 8..=pz + 12 {
                    for y in y0 + 1..=y0 + 3 {
                        let _ = player.world.set(x, y, z, horizon_world::registry::BlockStateId(planks));
                    }
                }
            }
            let lit = inter.use_item_at(&mut player, &mut s.meshes, "minecraft:flint_and_steel", [px, y0, pz + 7], [px, y0 + 1, pz + 7], false);
            println!("uses: flint_and_steel: lit {lit} -> {}, wear {:?}", name(&player, px, y0 + 1, pz + 7), inter.inv.slots[inter.inv.selected].map(|s| inter.db.stack(s).damage));
            let count = |player: &Player, what: &str| {
                let mut n = 0;
                for x in px - 6..=px + 6 {
                    for z in pz + 2..=pz + 14 {
                        for y in y0..=y0 + 6 {
                            if player.state_name(player.world.block(x, y, z).0) == what {
                                n += 1;
                            }
                        }
                    }
                }
                n
            };
            let mut r = hzport::raster::Raster::new(320, 240, 16);
            let mut frame = vec![0u16; 320 * 240];
            player.motion.yaw = 0.0;
            player.motion.pitch = 5.0;
            player.motion.position = horizon_core::geometry::Vec3::new(f64::from(px) + 0.5, f64::from(y0) + 1.0, f64::from(pz) + 4.5);
            let mut animations = hzport::atlas::Animations::open(&paths.atlas.with_file_name(hzport::atlas::ANIMATIONS));
            println!("uses: animations {}", animations.is_some());
            for tick in 0..ticks {
                player.tick(keys_from(0)).unwrap();
                inter.tick(&mut player, &mut s.meshes, 0, 0, false).unwrap();
                if let Some(a) = animations.as_mut() {
                    // (drawn every tick here so the layers count as on screen)
                    let cam = player.camera();
                    s.look_from(player.eye(), 16);
                    r.render(&s, &cam);
                    a.tick(&mut s.atlas, &r.layers_drawn);
                    r.layers_drawn.fill(0);
                }
                if tick % (ticks / 6).max(1) == 0 || tick + 1 == ticks || (200..204).contains(&tick) {
                    println!("uses: tick {tick}: {} fire, {} planks left; player health {:.1}, fire ticks {}", count(&player, "minecraft:fire"), count(&player, "minecraft:oak_planks"), player.motion.health.health(), player.motion.fire_ticks);
                    let cam = player.camera();
                    s.look_from(player.eye(), 16);
                    r.render(&s, &cam);
                    r.present(&mut frame, 320, 240);
                    png(&format!("{}/f{tick:05}.png", a[4]), &frame, 320, 240);
                }
                if tick == ticks / 2 {
                    // into the fire: the player burns
                    if let Some((x, y, z)) = (px - 6..=px + 6).flat_map(|x| (pz + 2..=pz + 14).flat_map(move |z| (y0..=y0 + 6).map(move |y| (x, y, z)))).find(|&(x, y, z)| name(&player, x, y, z) == "minecraft:fire" && name(&player, x, y - 1, z) != "minecraft:fire" && name(&player, x, y - 1, z) != "minecraft:air") {
                        player.motion.position = horizon_core::geometry::Vec3::new(f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5);
                        println!("uses: the player steps into the fire at {x} {y} {z}");
                    }
                }
            }
            return;
        }
        let kinds = ["zombie", "skeleton", "creeper", "spider", "cow", "pig", "sheep", "chicken", "enderman", "wolf", "villager", "witch"];
        let ground = |player: &Player, x: i32, z: i32| (-64..320).rev().find(|&y| player.world.block(x, y, z).0 != 0).unwrap_or(64) + 1;
        let save_only = std::env::var_os("HZ_MOB_SAVE").is_some();
        // HZ_MOB_DRAW: the calculator's scene (the arc ahead, drawn every tick)
        let draw_all = std::env::var_os("HZ_MOB_DRAW").is_some();
        let save_only = save_only || draw_all;
        for (i, k) in kinds.iter().enumerate() {
            // around the player, or (a save to look at) in an arc ahead of it (+z)
            let a = if save_only { (i as f64 / (kinds.len() - 1) as f64 - 0.5) * 2.2 + std::f64::consts::FRAC_PI_2 } else { i as f64 / kinds.len() as f64 * std::f64::consts::TAU };
            let d = if save_only { 4.0 + (i % 3) as f64 * 2.0 } else { 7.0 };
            let (x, z) = ((p.x + d * a.cos()).floor() as i32, (p.z + d * a.sin()).floor() as i32);
            let y = ground(&player, x, z);
            inter.with_mobs(&mut player, |m, env| {
                let facts = m.biome_facts(&env.player.world, env.biomes, x, y, z);
                m.spawn_from_egg(k, [f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5], &facts)
            });
        }
        if save_only && !draw_all {
            // the world to open on the calculator: its level.dat (survival,
            // the player facing the mobs) and its mobs
            let level = hzport::worlds::Level {
                name: "Mobs".into(),
                seed,
                mode: if std::env::var_os("HZ_MOB_CREATIVE").is_some() { hzport::worlds::GameMode::Creative } else { hzport::worlds::GameMode::Survival },
                hardcore: false,
                difficulty: 2,
                commands: false,
                last_played: 4_102_444_800_000,
                player: Some(hzport::worlds::PlayerData { pos: [p.x, p.y, p.z], yaw: 0.0, pitch: 15.0, health: 20.0, food: 20, saturation: 5.0, ..Default::default() }),
                area: 0,
                bonus_chest: false,
                    structures: true,
            };
            let mut level = level;
            // HZ_ENCH: an enchanting table two blocks ahead (an edit), a sword,
            // lapis and books in the hotbar, 30 levels
            if std::env::var_os("HZ_ENCH").is_some() {
                // the player's feet level: a stone floor, the table on it one
                // block ahead, the air between and above cleared
                let (tx, tz) = (p.x.floor() as i32, p.z.floor() as i32 + 2);
                let ty = p.y.floor() as i32;
                let table = player.default_state("minecraft:enchanting_table").unwrap();
                let (stone, air) = (player.default_state("minecraft:stone").unwrap(), player.default_state("minecraft:air").unwrap());
                for (dz, dy, state) in [(-2, -1, stone), (-1, -1, stone), (0, -1, stone), (0, 0, table), (-1, 0, air), (-2, 0, air), (-1, 1, air), (-2, 1, air), (0, 1, air), (-1, 2, air), (-2, 2, air)] {
                    let at = [tx, ty + dy, tz + dz];
                    let _ = player.world.set(at[0], at[1], at[2], horizon_world::registry::BlockStateId(state));
                    inter.edits.0.insert(at, state);
                }
                inter.edits.save(&save).unwrap();
                if let Some(pl) = level.player.as_mut() {
                    pl.pitch = 35.0;
                    pl.xp_level = 30;
                    pl.inventory = vec![(0, "minecraft:diamond_sword".into(), 1, None), (1, "minecraft:lapis_lazuli".into(), 64, None), (2, "minecraft:book".into(), 5, None)];
                }
                println!("saved an enchanting table at {tx} {ty} {tz}");
            }
            level.save(&save).unwrap();
            let registry = player.registry();
            inter.mobs.as_mut().unwrap().save_all(player.world.chunks.keys().copied(), Some(registry));
            println!("saved a world with {} mobs into {}", inter.mobs.as_ref().unwrap().list.len(), save.display());
            return;
        }
        if std::env::var_os("HZ_MOB_SIZE").is_some() {
            // what mobs hold: each kind spawned 8 times, ticked a while, dropped
            println!("size of Mob {} B, of its Ai {} B", std::mem::size_of::<horizon_motion_core::mobs::Mob>(), std::mem::size_of::<horizon_motion_core::mobs::ai::Ai>());
            for k in kinds {
                inter.mobs.as_mut().unwrap().list.clear();
                inter.mobs.as_mut().unwrap().spawning = false;
                let h0 = CUR.load(SeqCst);
                for i in 0..8 {
                    let (x, z) = (p.x.floor() as i32 + i - 4, p.z.floor() as i32 + 5);
                    let y = ground(&player, x, z);
                    inter.with_mobs(&mut player, |m, env| {
                        let facts = m.biome_facts(&env.player.world, env.biomes, x, y, z);
                        m.spawn_from_egg(k, [f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5], &facts)
                    });
                }
                let h1 = CUR.load(SeqCst);
                for _ in 0..200 {
                    player.tick(keys_from(0)).unwrap();
                    inter.tick(&mut player, &mut s.meshes, 0, 0, true).unwrap();
                }
                let n = inter.mobs.as_ref().unwrap().list.len().max(1);
                println!("mobsize {k}: {} KB each when spawned (with its type), {} KB each after 200 ticks ({n} left)", (h1 - h0) / 8 >> 10, (CUR.load(SeqCst) as i64 - h0 as i64) / n as i64 >> 10);
            }
            return;
        }
        let start_heap = CUR.load(SeqCst);
        println!("start: {} mobs ({} types read), heap {} above the start", inter.mobs.as_ref().unwrap().list.len(), inter.mobs.as_ref().unwrap().types.resident(), mib(start_heap - base));
        let mut r = hzport::raster::Raster::new(160, 120, 16);
        let mut frame = vec![0u16; 320 * 240];
        let outdir = a[4].clone();
        let (mut slowest, mut total, mut most) = (0.0f64, 0.0f64, 0usize);
        let health0 = player.motion.health.health();
        let (mut draw_world, mut draw_mobs) = (0.0f64, 0.0f64);
        if draw_all {
            player.motion.yaw = 0.0;
            player.motion.pitch = 15.0;
        }
        if let Ok(v) = std::env::var("HZ_BIG") {
            BIG.store(true, SeqCst);
            BIG_BT.store(v == "bt", SeqCst);
            if let Some(n) = std::env::var("HZ_BIG_MIN").ok().and_then(|n| n.parse().ok()) {
                BIG_MIN.store(n, SeqCst);
            }
        }
        for tick in 0..ticks {
            player.tick(keys_from(0)).unwrap();
            let t = Instant::now();
            let h0 = CUR.load(SeqCst);
            let t0 = Instant::now();
            PEAK.store(h0, SeqCst);
            inter.tick(&mut player, &mut s.meshes, 0, 0, false).unwrap();
            let (h1, hp) = (CUR.load(SeqCst), PEAK.load(SeqCst));
            if let Some(m) = inter.mobs.as_ref() && tick % 100 == 99 {
                println!("tick {tick}: particles asked for: {:?}", m.particle_counts());
            }
            if draw_all {
                let cam = player.camera();
                s.look_from(player.eye(), 16);
                let t = Instant::now();
                r.render(&s, &cam);
                let tw = t.elapsed();
                let t = Instant::now();
                let m = inter.mobs.as_mut().unwrap();
                m.draw(&mut r, &cam, &player.world, 0.5, false);
                m.draw(&mut r, &cam, &player.world, 0.5, true);
                draw_world += tw.as_secs_f64();
                draw_mobs += t.elapsed().as_secs_f64();
                if std::env::var_os("HZ_TRACE").is_some() {
                    eprintln!("tick {tick}: {} ms since the tick began, mobs drawn in {:.1} ms, {} triangles", t0.elapsed().as_millis(), t.elapsed().as_secs_f64() * 1000.0, r.drawn_triangles);
                }
                if tick % 100 == 0 {
                    println!("tick {tick}: heap {} above the start, {} mobs, {} drawn; per frame: world {:.2} ms, mobs {:.2} ms, ticks {:.2} ms", mib(CUR.load(SeqCst) - base), m.list.len(), m.drawn, draw_world * 10.0, draw_mobs * 10.0, total * 1000.0 / f64::from(tick + 1));
                    draw_world = 0.0;
                    draw_mobs = 0.0;
                }
            }
            if hp - h0 > 200 << 10 {
                println!("tick {tick}: heap +{} KB at its peak, +{} KB after", (hp - h0) >> 10, (h1 as i64 - h0 as i64) >> 10);
            }
            let dt = t.elapsed().as_secs_f64();
            slowest = slowest.max(dt);
            total += dt;
            most = most.max(CUR.load(SeqCst) - base);
            if player.motion.health.dead_or_dying() {
                println!("player died at tick {tick}");
                let _ = player.motion.set_health(20.0, false);
            }
            if tick % (ticks / 4).max(1) == 0 || tick + 1 == ticks {
                let m = inter.mobs.as_ref().unwrap();
                let alive: Vec<String> = m.list.iter().map(|m| format!("{}{}", m.kind.id.trim_start_matches("minecraft:"), if m.alive() { "" } else { "(dead)" })).collect();
                println!("tick {tick}: {} mobs {alive:?}; player health {:.1}; {} drops on the ground", m.list.len(), player.motion.health.health(), inter.drops.as_ref().map_or(0, |d| d.items.len()));
                let cam = player.camera();
                s.look_from(player.eye(), 16);
                r.render(&s, &cam);
                let m = inter.mobs.as_mut().unwrap();
                m.draw(&mut r, &cam, &player.world, 0.0, false);
                m.draw(&mut r, &cam, &player.world, 0.0, true);
                r.present(&mut frame, 320, 240);
                png(&format!("{outdir}/m{tick:05}.png"), &frame, 320, 240);
                player.turn(90.0, 0.0);
            }
        }
        println!(
            "mob ticks: {:.2} ms a tick on average, {:.2} ms at worst; heap {} above the start at most; player health {health0:.1} -> {:.1}",
            total * 1000.0 / f64::from(ticks),
            slowest * 1000.0,
            mib(most),
            player.motion.health.health()
        );
        // saved, then read back into fresh mobs
        let n = inter.mobs.as_ref().unwrap().list.len();
        let registry = player.registry();
        inter.mobs.as_mut().unwrap().save_all(player.world.chunks.keys().copied(), Some(registry));
        let mut again = hzport::mobs::Mobs::load(&paths.root, seed, Some(player.registry())).unwrap();
        again.open_store(&save);
        inter.mobs = Some(again);
        let held: Vec<(i32, i32)> = player.world.chunks.keys().copied().collect();
        for (x, z) in held {
            inter.with_mobs(&mut player, |m, env| m.chunk_loaded(env, x, z));
        }
        println!("saved {n} mobs, read back {}", inter.mobs.as_ref().unwrap().list.len());
        return;
    }
    // HZ_NETHER_PLAY=ticks: the Nether as the calculator opens it: arrived
    // through a portal at 0 64 0 (the exit portal built), the land around
    // made and lit, pictures, then walked through with chunks streaming;
    // then into the portal: travel asked for after 80 ticks
    if let Some(ticks) = std::env::var("HZ_NETHER_PLAY").ok().and_then(|s| s.parse::<u32>().ok()) {
        let t = Instant::now();
        let base = CUR.load(SeqCst);
        let dim = std::path::PathBuf::from(&a[4]).join("nether-save").join(hzport::nether::DIR);
        let _ = std::fs::remove_dir_all(&dim);
        let mut s = hzport::scene::build_nether(&paths, seed, &dim, [0, 0], 1, None, &mut |w| println!("nether: {w}")).unwrap();
        println!("nether: scene in {:.2}s, heap {}", t.elapsed().as_secs_f64(), mib(CUR.load(SeqCst) - base));
        if std::env::var_os("HZ_GEN_LEAK").is_some() {
            let n = s.endless.as_mut().unwrap().nether.as_mut().unwrap();
            for k in 0..600 {
                if k % 100 == 0 {
                    println!("nether: gen only, {k} chunks: heap {}", mib(CUR.load(SeqCst) - base));
                }
                let _ = n.chunk(1000 + k, 0).unwrap();
            }
            return;
        }
        let mut player = Player::new(&paths.root, s.assets.clone(), Vec::new(), s.spawn, &mut |_| {}).unwrap();
        player.motion.position = horizon_core::geometry::Vec3::new(8.5, 64.0, 8.5);
        let mut sim = hzport::level::Level::load(&paths.root, s.assets.registry, &player.world, seed).ok();
        if let Some(l) = sim.as_mut() {
            l.nether = true;
        }
        let mut models = hzport::blocks::BlockModels::load(&paths.root).unwrap();
        models.tints = s.tints.clone();
        models.lighting.sky = false;
        models.outside = s.assets.registry.default_state("minecraft:netherrack").map(|x| x.0);
        hzport::scene::set_nether_light(true);
        let db = hzport::items::ItemDb::load(&paths.root).unwrap();
        let drops = hzport::drops::Drops::load(&paths.root, seed).ok();
        let mut inter = hzport::interact::Interact::new(models, Default::default(), db, sim, drops, &player);
        let t1 = Instant::now();
        let before_land = CUR.load(SeqCst);
        if let Ok(v) = std::env::var("HZ_BIG") {
            println!("start");
            BIG.store(true, SeqCst);
            BIG_BT.store(v == "bt", SeqCst);
            if let Some(n) = std::env::var("HZ_BIG_MIN").ok().and_then(|n| n.parse().ok()) {
                BIG_MIN.store(n, SeqCst);
            }
        }
        hzport::interact::stream_endless(&mut s, &mut player, &mut inter, true).unwrap();
        BIG.store(false, SeqCst);
        {
            let (mut full, mut uniform, mut blocks) = (0usize, 0usize, 0usize);
            let held: usize = player.world.chunks.values().flat_map(|c| c.sections.iter()).map(|s| s.heap_bytes()).sum();
            println!("nether: the chunks' sections hold {} KB", held >> 10);
            let mut lh: u64 = 1469598103934665603;
            let mut keys: Vec<&(i32, i32)> = player.world.chunks.keys().collect();
            keys.sort();
            for k in keys {
                for sec in &player.world.chunks[k].sections {
                    for i in 0..4096 {
                        lh = (lh ^ u64::from(sec.light.get(i))).wrapping_mul(1099511628211);
                    }
                }
            }
            println!("nether: light hash {lh:016x}");
            let b = CUR.load(SeqCst);
            hzport::scene::release_scratch();
            println!("nether: release_scratch freed {} KB", (b as i64 - CUR.load(SeqCst) as i64) >> 10);
            for c in player.world.chunks.values() {
                for sec in &c.sections {
                    match &sec.light {
                        horizon_render_core::chunk::Light::Full(l) if l.iter().all(|&v| v == l[0]) => uniform += 1000,
                        horizon_render_core::chunk::Light::Full(_) => full += 1,
                        _ => uniform += 1,
                    }
                    if !sec.is_uniform(0) {
                        blocks += 1;
                    }
                }
            }
            let mesh: usize = s.meshes.iter().map(|m| (m.solid.len() + m.translucent.len()) * 16).sum();
            println!("nether: the land took {} ({} chunks): {full} full light sections ({} KB), {uniform} uniform, {blocks} sections with blocks; meshes {} KB", mib(CUR.load(SeqCst) - before_land), player.world.chunks.len(), full * 4, mesh >> 10);
        }
        println!("nether: land around in {:.0} ms: {} chunks, {} sections meshed; heap {}", t1.elapsed().as_secs_f64() * 1000.0, player.world.chunks.len(), s.endless.as_ref().unwrap().meshed.len(), mib(CUR.load(SeqCst) - base));
        let t2 = Instant::now();
        inter.arrive(&mut player, &mut s.meshes, true, true);
        let q = player.motion.position;
        let (bx, by, bz) = (q.x.floor() as i32, q.y.floor() as i32, q.z.floor() as i32);
        println!("nether: arrived at {:.1} {:.1} {:.1} in {:.0} ms: feet {}, below {}", q.x, q.y, q.z, t2.elapsed().as_secs_f64() * 1000.0, player.state_name(player.world.block(bx, by, bz).0), player.state_name(player.world.block(bx, by - 1, bz).0));
        hzport::interact::stream_endless(&mut s, &mut player, &mut inter, true).unwrap();
        // what the land is made of, around
        let mut names = std::collections::BTreeMap::<String, u32>::new();
        for x in -16..32 {
            for z in -16..32 {
                for y in 0..128 {
                    let n = player.state_name(player.world.block(x, y, z).0);
                    let n = n.split('[').next().unwrap_or("").to_string();
                    *names.entry(n).or_default() += 1;
                }
            }
        }
        println!("nether: blocks {names:?}");
        println!("nether: light at the feet {:#x}, under a lava sea cell {:#x}", player.world.light(bx, by, bz), player.world.light(bx, 32, bz));
        let mut r = hzport::raster::Raster::new(160, 120, 32);
        let mut frame = vec![0u16; 320 * 240];
        r.set_foggy(hzport::nether::fog_colour("minecraft:nether_wastes"));
        for (k, (yaw, pitch)) in [(0.0, 10.0), (90.0, 20.0), (200.0, -10.0)].into_iter().enumerate() {
            player.motion.yaw = yaw;
            player.motion.pitch = pitch;
            let cam = player.camera();
            s.look_from(player.eye(), 32);
            r.render(&s, &cam);
            r.present(&mut frame, 320, 240);
            png(&format!("{}/nether{k}.png", a[4]), &frame, 320, 240);
        }
        // walked off along x: chunks made as it goes
        player.set_creative(true);
        player.motion.flying = true;
        player.motion.yaw = -90.0;
        player.motion.pitch = 0.0;
        let (mut worst, mut made) = (0.0f64, 0usize);
        let back = player.motion.position;
        for tick in 0..ticks {
            if tick % 400 == 0 {
                println!("nether: flight tick {tick}: x {:.0}, heap {}, chunks held {}, meshes {}", player.motion.position.x, mib(CUR.load(SeqCst) - base), player.world.chunks.len(), s.meshes.len());
            }
            // half a block a tick along x (a flight, through the rock too),
            // and back and forth along z every 800 ticks
            player.motion.position.x += 0.5;
            player.motion.position.z += if (tick / 800) % 2 == 0 { 0.2 } else { -0.2 };
            inter.tick(&mut player, &mut s.meshes, 0, 0, true).unwrap();
            let t = Instant::now();
            let st = hzport::interact::stream(&mut s, &mut player, &mut inter).unwrap();
            worst = worst.max(t.elapsed().as_secs_f64());
            made += st.done.len();
        }
        println!("nether: flew to {:.0}, {made} chunks made, slowest streaming frame {:.1} ms; heap {}", player.motion.position.x, worst * 1000.0, mib(CUR.load(SeqCst) - base));
        // back into the portal: the travel after 80 ticks (survival)
        inter.travel = None;
        inter.portal = Default::default();
        player.set_creative(false);
        player.motion.flying = false;
        player.motion.position = back;
        hzport::interact::stream_endless(&mut s, &mut player, &mut inter, true).unwrap();
        for t in 0..100 {
            player.motion.position = back;
            inter.tick(&mut player, &mut s.meshes, 0, 0, false).unwrap();
            if inter.travel.is_some() {
                println!("nether: travel after {} ticks from {:?}", t + 1, inter.travel);
                break;
            }
        }
        println!("nether: chunks kept in the store: {}", std::fs::read(dim.join(hzport::nether::CHUNKS)).map_or(0, |b| b.len()));
        // piglins: one handed a gold ingot, one with an ingot dropped by it;
        // then the Nether's natural spawning for a minute
        inter.travel = None;
        let mut mobs = hzport::mobs::Mobs::load(&paths.root, seed, Some(player.registry())).unwrap();
        mobs.nether = true;
        mobs.spawning = false;
        inter.mobs = Some(mobs);
        if let Ok(a) = hzport::ambient::Ambient::load(&paths.root, player.registry()) {
            inter.set_ambient(a, &player.world);
        }
        player.set_creative(true);
        // a floor of netherrack in the air beside the portal, walled in
        let (px, py, pz) = (back.x.floor() as i32 + 3, back.y.floor() as i32 + 6, back.z.floor() as i32);
        let reg = player.registry();
        let (rack, air) = (reg.default_state("minecraft:netherrack").unwrap(), reg.default_state("minecraft:air").unwrap());
        for x in px - 6..=px + 6 {
            for z in pz - 6..=pz + 6 {
                let _ = player.world.set(x, py - 1, z, rack);
                for y in py..py + 4 {
                    let _ = player.world.set(x, y, z, air);
                }
            }
        }
        player.motion.position = horizon_core::geometry::Vec3::new(f64::from(px) + 0.5, f64::from(py), f64::from(pz) + 0.5);
        let spawn = |inter: &mut hzport::interact::Interact, player: &mut Player, at: [f64; 3]| -> u32 {
            inter.with_mobs(player, |m, env| {
                let facts = m.biome_facts(&env.player.world, env.biomes, at[0] as i32, at[1] as i32, at[2] as i32);
                m.spawn_from_egg("piglin", at, &facts)
            }).flatten().unwrap()
        };
        let a1 = spawn(&mut inter, &mut player, [f64::from(px) + 2.5, f64::from(py), f64::from(pz) + 0.5]);
        let a2 = spawn(&mut inter, &mut player, [f64::from(px) - 3.5, f64::from(py), f64::from(pz) + 3.5]);
        let given = inter.with_mobs(&mut player, |m, env| {
            let i = m.list.iter().position(|x| x.id == a1).unwrap();
            let mut out = hzport::mobs::Outcome::default();
            m.interact(i, "minecraft:gold_ingot", env, &mut out, false).handled
        });
        let p2 = inter.mobs.as_ref().unwrap().list.iter().find(|x| x.id == a2).unwrap().position;
        inter.drops.as_mut().unwrap().spawn(horizon_motion_core::items::ItemStack::new("minecraft:gold_ingot", 1), [p2.x + 2.0, p2.y + 0.2, p2.z], [0.0, 0.0, 0.0]);
        inter.inv = Default::default();
        let before: usize = inter.drops.as_ref().unwrap().items.len();
        for t in 0..400 {
            inter.tick(&mut player, &mut s.meshes, 0, 0, true).unwrap();
            if t == 60 {
                let m = inter.mobs.as_ref().unwrap();
                println!("nether: tick 60: handed piglin holds {:?} ({} left), the other {:?} at {:.1}", m.list.iter().find(|x| x.id == a1).and_then(|x| x.extra.off_hand.clone()), m.list.iter().find(|x| x.id == a1).map_or(0, |x| x.extra.using_item), m.list.iter().find(|x| x.id == a2).and_then(|x| x.extra.off_hand.clone()), m.list.iter().find(|x| x.id == a2).map_or(0.0, |x| x.position.x - p2.x));
            }
        }
        let mut got = std::collections::BTreeMap::<String, u32>::new();
        for e in &inter.drops.as_ref().unwrap().items {
            let mut name = e.stack.item.to_string();
            if !e.stack.enchantments().is_empty() || e.stack.data().is_some_and(|d| !d.stored_enchantments.is_empty()) {
                name.push_str(" (enchanted)");
            }
            if e.stack.potion().is_some() {
                name.push_str(&format!(" ({})", e.stack.potion().unwrap_or_default()));
            }
            *got.entry(name).or_default() += e.stack.count;
        }
        println!("nether: piglin given gold: {given:?}; items on the ground {before} -> {}: {got:?}", inter.drops.as_ref().unwrap().items.len());
        let inv: Vec<String> = inter.inv.slots.iter().flatten().map(|st| {
            let h = inter.db.stack(*st);
            format!("{} {}{}", st.count, h.item, if hzport::tooltip::glint(&inter.db, *st) { " (enchanted)" } else { "" })
        }).collect();
        println!("nether: the player's inventory after the barters: {inv:?}");
        // natural spawning
        if let Some(m) = inter.mobs.as_mut() {
            m.spawning = true;
            m.list.clear();
        }
        player.set_creative(false);
        for _ in 0..1200 {
            inter.tick(&mut player, &mut s.meshes, 0, 0, true).unwrap();
        }
        let mut kinds = std::collections::BTreeMap::<String, u32>::new();
        for m in &inter.mobs.as_ref().unwrap().list {
            *kinds.entry(m.kind.id.to_string()).or_default() += 1;
        }
        println!("nether: after a minute of spawning: {kinds:?}");
        return;
    }
    // HZ_VISIT="x y z yaw pitch [name]": the endless world opened there, the land
    // around streamed in as the game does (structures too), a picture
    if let Some(v) = std::env::var("HZ_VISIT").ok() {
        let f: Vec<&str> = v.split_whitespace().collect();
        let n = |i: usize| f.get(i).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
        let at = [n(0), n(1), n(2)];
        let t = Instant::now();
        let in_end = std::env::var_os("HZ_END").is_some();
        if let Ok(v) = std::env::var("HZ_BIG") {
            BIG.store(true, SeqCst);
            BIG_BT.store(v == "bt", SeqCst);
            if let Some(n) = std::env::var("HZ_BIG_MIN").ok().and_then(|n| n.parse().ok()) {
                BIG_MIN.store(n, SeqCst);
            }
        }
        PEAK.store(CUR.load(SeqCst), SeqCst);
        let mut s = if in_end {
            let dim = std::path::PathBuf::from(&a[4]).join("end-dim");
            let _ = std::fs::remove_dir_all(&dim);
            hzport::scene::set_end_light(true);
            let sc = hzport::scene::build_end(&paths, seed, &dim, [(at[0] as i32).div_euclid(16), (at[2] as i32).div_euclid(16)], 4, None, &mut |l| println!("visit: {l}")).unwrap();
            if let Some(e) = sc.endless.as_ref().and_then(|e| e.end.as_ref()) {
                println!("visit: spikes {:?}", e.spikes().iter().map(|k| (k.center_x, k.center_z, k.height, k.guarded)).collect::<Vec<_>>());
            }
            sc
        } else {
            hzport::scene::build_endless(&paths, seed, Some([(at[0] as i32).div_euclid(16), (at[2] as i32).div_euclid(16)]), 4, None, &mut |_| {}).unwrap()
        };
        let chunks = std::mem::take(&mut s.chunks);
        let mut player = Player::new(&paths.root, s.assets.clone(), chunks, s.spawn, &mut |_| {}).unwrap();
        player.motion.position = horizon_core::geometry::Vec3::new(at[0], at[1], at[2]);
        let sim = hzport::level::Level::load(&paths.root, s.assets.registry, &player.world, seed).ok();
        let mut models = hzport::blocks::BlockModels::load(&paths.root).unwrap();
        models.tints = s.tints.clone();
        let db = hzport::items::ItemDb::load(&paths.root).unwrap();
        let drops = hzport::drops::Drops::load(&paths.root, seed).ok();
        let mut inter = hzport::interact::Interact::new(models, Default::default(), db, sim, drops, &player);
        inter.mobs = hzport::mobs::Mobs::load(&paths.root, seed, Some(player.registry())).ok();
        if let Ok(amb) = hzport::ambient::Ambient::load(&paths.root, player.registry()) {
            inter.set_ambient(amb, &player.world);
        }
        player.set_creative(true);
        player.motion.flying = true;
        for _ in 0..3 {
            hzport::interact::stream_endless(&mut s, &mut player, &mut inter, true).unwrap();
        }
        player.motion.yaw = n(3) as f32;
        player.motion.pitch = n(4) as f32;
        // y 0: above the ground there by 20
        if at[1] == 0.0 {
            let (bx, bz) = (at[0].floor() as i32, at[2].floor() as i32);
            let ground = (-64..320).rev().find(|&y| player.world.block(bx, y, bz).0 != 0).unwrap_or(64);
            player.motion.position.y = f64::from(ground) + 20.0;
            for _ in 0..3 {
                hzport::interact::stream_endless(&mut s, &mut player, &mut inter, true).unwrap();
            }
            println!("visit: ground {ground}");
        }
        let mut tables: std::collections::BTreeMap<String, usize> = Default::default();
        for (t, _) in inter.storage.loot.values() {
            *tables.entry(t.clone()).or_default() += 1;
        }
        println!("visit: loot {tables:?}, spawners {:?}", inter.storage.spawners);
        // a structure chest opened: its loot rolled
        let chests: Vec<([i32; 3], String)> = inter.storage.loot.iter().filter(|(_, (t, _))| t.contains("chests/")).map(|(p, (t, _))| (*p, t.clone())).take(2).collect();
        for (p, t) in chests {
            match inter.open_holder(&player, p) {
                Some(c) => {
                    let items: Vec<String> = c.block_items().iter().flatten().map(|s| format!("{} x{}", inter.db.items[s.item as usize].id, s.count)).collect();
                    println!("visit: opened {t} at {p:?}: {items:?}");
                }
                None => println!("visit: {t} at {p:?} doesn't open ({})", player.state_name(player.world.block(p[0], p[1], p[2]).0)),
            }
        }
        let mobs = inter.mobs.as_ref().map_or(0, |m| m.list.len());
        println!("visit: mobs loaded {}, peopled chunks {}, kinds {:?}", inter.mobs.is_some(), inter.storage.peopled.len(), inter.mobs.as_ref().map(|m| m.list.iter().map(|x| format!("{:?}", x.species())).collect::<Vec<_>>()));
        println!("visit: {:?} in {:.1}s: {} chunks, {} loot containers waiting, {} spawners, {mobs} mobs; heap {} KB, peak {} KB", at, t.elapsed().as_secs_f64(), player.world.chunks.len(), inter.storage.loot.len(), inter.storage.spawners.len(), CUR.load(SeqCst) >> 10, PEAK.load(SeqCst) >> 10);
        // HZ_ADV: advancements: the tree, items in the inventory, ticks, what is awarded
        if std::env::var_os("HZ_ADV").is_some() {
            hzport::lang_files::load(&paths.root);
            let mem0 = CUR.load(SeqCst);
            let dir = std::path::PathBuf::from(&a[4]).join("adv-world");
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            inter.adv = hzport::advance::Advancements::load(&paths.root, &dir);
            println!("adv: {} advancements, tree {} KB", inter.adv.tree.list.len(), (CUR.load(SeqCst) - mem0) >> 10);
            inter.biome_names = s.biome_names();
            player.set_creative(false);
            for (slot, id, n) in [(0, "minecraft:crafting_table", 1), (1, "minecraft:cobblestone", 3), (2, "minecraft:iron_ingot", 2), (3, "minecraft:wooden_pickaxe", 1)] {
                inter.inv.slots[slot] = inter.db.item(id).map(|i| hzport::items::Stack::new(i, n));
            }
            for _ in 0..40 {
                player.tick(keys_from(0)).unwrap();
                inter.tick(&mut player, &mut s.meshes, 0, 0, false).unwrap();
            }
            let done: Vec<String> = (0..inter.adv.tree.list.len()).filter(|&i| inter.adv.done(i)).map(|i| inter.adv.tree.list[i].id.clone()).collect();
            println!("adv: done {done:?}");
            println!("adv: toasts {:?}", inter.adv.toasts.iter().map(|t| t.title.clone()).collect::<Vec<_>>());
            println!("adv: chat {:?}", inter.adv.announced);
            inter.adv.save(&dir);
            let again = hzport::advance::Advancements::load(&paths.root, &dir);
            println!("adv: saved and read back: {} done", (0..again.tree.list.len()).filter(|&i| again.done(i)).count());
            // the screen and a toast, as pictures
            let mut gui = Gui::load(&paths.root).unwrap();
            let mut menu = hzport::menu::Menu::new(&paths.root);
            menu.adv_data = inter.adv.screen();
            println!("adv: screen: {} tabs, {} shown", menu.adv_data.tabs.len(), menu.adv_data.nodes.len());
            menu.open(hzport::menu::Screen::Advancements);
            let settings = hzport::menu::Settings::default();
            for (name, keys) in [("adv-screen", 0), ("adv-screen-moved", 2)] {
                for _ in 0..keys {
                    let nav = hzport::menu::Nav { right: true, ..Default::default() };
                    menu.input(&nav, &mut hzport::menu::Settings::default());
                }
                let mut frame = vec![0u16; 320 * 240];
                let mut batch = gui.batch();
                menu.draw(&gui, &mut batch, &settings);
                gui.draw(&batch, &mut frame);
                png(&format!("{}/{name}.png", a[4]), &frame, 320, 240);
            }
            let mut frame = vec![0x4208u16; 320 * 240];
            let mut batch = gui.batch();
            for t in inter.adv.toasts.iter_mut() {
                t.age = 30;
            }
            hzport::advance::draw_toasts(&gui, &mut batch, &inter.adv.toasts);
            gui.draw(&batch, &mut frame);
            png(&format!("{}/adv-toast.png", a[4]), &frame, 320, 240);
            return;
        }
        // HZ_TRADE: a villager by a lectern takes the job, its trades opened, one made
        if std::env::var_os("HZ_TRADE").is_some() {
            use hzport::container::Container;
            inter.root = paths.root.clone();
            inter.seed = seed;
            hzport::lang_files::load(&paths.root);
            let p = player.motion.position;
            let (bx, by, bz) = (p.x.floor() as i32 + 3, (-64..320).rev().find(|&y| player.world.block(p.x.floor() as i32 + 3, y, p.z.floor() as i32).0 != 0).unwrap_or(64) + 1, p.z.floor() as i32);
            let lectern = player.default_state("minecraft:lectern").unwrap();
            let air = player.default_state("minecraft:air").unwrap();
            let stone = player.default_state("minecraft:stone").unwrap();
            let mut list = Vec::new();
            for x in bx - 3..=bx + 3 {
                for z in bz - 3..=bz + 3 {
                    list.push(([x, by - 1, z], stone));
                    list.push(([x, by, z], air));
                    list.push(([x, by + 1, z], air));
                }
            }
            list.push(([bx + 2, by, bz], lectern));
            inter.set_blocks(&mut player, &mut s.meshes, &list);
            player.set_creative(false);
            player.motion.flying = false;
            player.motion.position = horizon_core::geometry::Vec3::new(f64::from(bx) - 1.5, f64::from(by), f64::from(bz) + 0.5);
            let id = inter.with_mobs(&mut player, |m, env| {
                let facts = m.biome_facts(&env.player.world, env.biomes, bx, by, bz);
                m.spawn("minecraft:villager", [f64::from(bx) + 0.5, f64::from(by), f64::from(bz) + 0.5], true, &facts)
            }).flatten().expect("a villager");
            let prof = |inter: &hzport::interact::Interact| inter.mobs.as_ref().and_then(|m| m.list.iter().find(|x| x.id == id)).map(|x| (x.extra.variant2, x.extra.variant3));
            println!("trade: villager {id} spawned at {bx} {by} {bz}, profession {:?}", prof(&inter));
            let mut took = None;
            for t in 0..2400 {
                player.tick(keys_from(0)).unwrap();
                inter.tick(&mut player, &mut s.meshes, 0, 0, false).unwrap();
                if took.is_none() && prof(&inter).is_some_and(|p| p.0 != 0) {
                    took = Some(t);
                }
            }
            println!("trade: profession after 2400 ticks {:?} (taken at tick {took:?})", prof(&inter));
            // the trades
            let emerald = inter.db.item("minecraft:emerald").unwrap();
            let paper = inter.db.item("minecraft:paper").unwrap();
            let book = inter.db.item("minecraft:book").unwrap();
            inter.inv.slots[0] = Some(hzport::items::Stack::new(emerald, 64));
            inter.inv.slots[1] = Some(hzport::items::Stack::new(paper, 64));
            inter.inv.slots[2] = Some(hzport::items::Stack::new(book, 10));
            let mem0 = CUR.load(SeqCst);
            let Some(mut c) = inter.open_merchant(&mut player, id) else {
                println!("trade: the villager doesn't trade");
                return;
            };
            {
                let m = c.merchant.as_ref().unwrap();
                println!("trade: the screen holds {} KB", (CUR.load(SeqCst) - mem0) >> 10);
                println!("trade: {} level {} xp {}, {} offers", m.name, m.session.level, m.session.xp, m.session.offers.len());
                for o in &m.session.offers {
                    println!("trade:   {} x{} + {:?} -> {} x{} (uses {}/{}, xp {})", o.base_cost_a.stack.item, o.cost_a(&m.data.ench.items).count, o.cost_b().map(|b| (b.item, b.count)), o.result.item, o.result.count, o.uses, o.max_uses, o.xp);
                }
            }
            let mut gui = Gui::load(&paths.root).unwrap();
            let shot = |c: &Container, name: &str, gui: &mut Gui, inv: &hzport::items::Inventory, db: &hzport::items::ItemDb| {
                let mut frame = vec![0x4208u16; 320 * 240];
                let mut batch = gui.batch();
                c.draw(gui, &mut batch, inv, db);
                gui.draw(&batch, &mut frame);
                png(&format!("{}/{name}.png", a[4]), &frame, 320, 240);
            };
            shot(&c, "trade-open", &mut gui, &inter.inv, &inter.db);
            // the first offer pressed, its result taken, until it's out
            let before: Vec<String> = inter.inv.slots.iter().flatten().map(|s| format!("{} x{}", inter.db.items[s.item as usize].id, s.count)).collect();
            for _ in 0..3 {
                c.press(Some(0), &mut inter.inv, &inter.db);
                c.press(None, &mut inter.inv, &inter.db);
                if let Some(got) = c.carried() {
                    let _ = inter.inv.add(&inter.db, got);
                }
                c.drop_carried();
                inter.merchant_events(&mut c, Some(&player));
            }
            // the paper offer, four times: past 10 experience, Apprentice
            inter.inv.slots[5] = Some(hzport::items::Stack::new(paper, 64));
            inter.inv.slots[6] = Some(hzport::items::Stack::new(paper, 64));
            for _ in 0..4 {
                c.press(Some(1), &mut inter.inv, &inter.db);
                c.press(None, &mut inter.inv, &inter.db);
                if let Some(got) = c.carried() {
                    let _ = inter.inv.add(&inter.db, got);
                }
                c.drop_carried();
                inter.merchant_events(&mut c, Some(&player));
            }
            {
                let m = c.merchant.as_ref().unwrap();
                println!("trade: after the paper: xp {} level {}, {} offers now", m.session.xp, m.session.level, m.session.offers.len());
            }
            shot(&c, "trade-after", &mut gui, &inter.inv, &inter.db);
            let after: Vec<String> = inter.inv.slots.iter().flatten().map(|s| format!("{} x{}", inter.db.items[s.item as usize].id, s.count)).collect();
            let m = c.merchant.as_ref().unwrap();
            println!("trade: before {before:?}
trade: after  {after:?}
trade: villager xp {} level {}, first offer uses {}", m.session.xp, m.session.level, m.session.offers[0].uses);
            inter.merchant_closed(&mut c, Some(&player));
            println!("trade: closed, villager keeps level {:?}, orbs {}", prof(&inter), inter.xp.orbs.len());
            return;
        }
        // HZ_WARP: frame generation's quality: a frame drawn, moved to a turned
        // and stepped camera (raster.rs `Warp`), against that camera's real frame
        if std::env::var_os("HZ_WARP").is_some() {
            let mut r = hzport::raster::Raster::new(160, 120, 48);
            let mut wp = hzport::raster::Warp::new(&r);
            let base = player.camera();
            let psnr = |a: &[u16], b: &[u16]| {
                let mut e = 0f64;
                for (&x, &y) in a.iter().zip(b) {
                    for (sh, bits) in [(11, 5), (5, 6), (0, 5)] {
                        let (p, q) = (f64::from((x >> sh) & ((1 << bits) - 1)) / f64::from((1 << bits) - 1), f64::from((y >> sh) & ((1 << bits) - 1)) / f64::from((1 << bits) - 1));
                        e += (p - q) * (p - q);
                    }
                }
                10.0 * (1.0 / (e / (a.len() * 3) as f64).max(1e-12)).log10()
            };
            for (name, dyaw, dpitch, step) in [("turn 3", 10, 0, 0), ("turn 8", 23, 0, 0), ("look up 4", 0, 11, 0), ("walk 0.2", 0, 0, 51), ("walk 0.4 + turn 3", 10, 0, 102)] {
                s.look_from(player.eye(), 48);
                r.render(&s, &base);
                r.keep_frame(&mut wp, base);
                let mut cam = base;
                cam.yaw += dyaw;
                cam.pitch += dpitch;
                // a step forward along the view
                let yr = f64::from(base.yaw) * std::f64::consts::TAU / 1024.0;
                cam.x += (yr.sin() * f64::from(step)) as i32;
                cam.z += (yr.cos() * f64::from(step)) as i32;
                let t = Instant::now();
                for _ in 0..20 {
                    r.warp(&mut wp, &cam);
                }
                let ms = t.elapsed().as_secs_f64() * 1000.0 / 20.0;
                r.render(&s, &cam);
                let real = r.color.clone();
                // the old frame shown as it was (no generation), for comparison
                let mut old = vec![0u16; 160 * 120];
                let mut still = hzport::raster::Warp::new(&r);
                r.render(&s, &base);
                r.keep_frame(&mut still, base);
                r.warp(&mut still, &base);
                old.copy_from_slice(&still.out);
                println!("warp: {name}: generated {:.1} dB, old frame {:.1} dB, {ms:.2} ms (PC)", psnr(&wp.out, &real), psnr(&old, &real));
                let mut frame = vec![0u16; 320 * 240];
                for (img, tag) in [(&wp.out, "gen"), (&real, "real"), (&old, "old")] {
                    r.present_from(img, &mut frame, 320, 240);
                    png(&format!("{}/warp-{}-{tag}.png", a[4], name.replace(' ', "_").replace('+', "")), &frame, 320, 240);
                }
            }
            return;
        }
        // HZ_DRAGON=ticks: the dragon fight: spawned, flown, crystals, killed
        if in_end && let Some(ticks) = std::env::var("HZ_DRAGON").ok().and_then(|v| v.parse::<u32>().ok()) {
            let dim = std::path::PathBuf::from(&a[4]).join("end-dim");
            if let Some(g) = s.endless.as_mut().and_then(|e| e.end.as_mut()) {
                println!("dragon: podium y {}", g.podium_y());
                inter.dragon = Some(hzport::dragon::Fight::open(&dim, seed, g.podium_y(), g.spikes().to_vec()));
            }
            player.set_creative(false);
            player.motion.flying = false;
            inter.models.lighting.sky = false;
            let mem0 = CUR.load(SeqCst);
            // a picture from `eye` looking at `at`, through the player's camera
            let shot = |inter: &mut hzport::interact::Interact, player: &mut Player, s: &mut hzport::scene::Scene, name: &str, eye: [f64; 3], at: [f64; 3]| {
                let keep = (player.motion.position, player.motion.yaw, player.motion.pitch);
                let (dx, dy, dz) = (at[0] - eye[0], at[1] - eye[1], at[2] - eye[2]);
                player.motion.position = horizon_core::geometry::Vec3::new(eye[0], eye[1] - 1.62, eye[2]);
                player.motion.yaw = (-dx).atan2(dz).to_degrees() as f32;
                player.motion.pitch = (-(dy.atan2(dx.hypot(dz)))).to_degrees() as f32;
                let mut r = hzport::raster::Raster::new(320, 240, 96);
                r.set_foggy(0x0018_1318);
                let mut frame = vec![0u16; 320 * 240];
                let cam = player.camera();
                s.look_from(player.eye(), 96);
                r.render(s, &cam);
                if let Some(m) = inter.mobs.as_mut() {
                    m.textures.begin_frame();
                    m.draw(&mut r, &cam, &player.world, 0.0, false);
                }
                inter.draw_mob_blocks(player, &mut r, &s.atlas, &cam, 0.0);
                r.present(&mut frame, 320, 240);
                png(&format!("{}/dragon-{name}.png", a[4]), &frame, 320, 240);
                (player.motion.position, player.motion.yaw, player.motion.pitch) = keep;
            };
            let t = Instant::now();
            for tick in 0..ticks {
                // the player stands on the island, 30 blocks from the podium
                player.motion.position = horizon_core::geometry::Vec3::new(30.5, player.motion.position.y, 0.5);
                let _ = inter.tick(&mut player, &mut s.meshes, 0, 0, false);
                if tick % 100 == 0 || tick + 1 == ticks {
                    let crystals = inter.mobs.as_ref().map_or(0, |m| m.carts.crystals.len());
                    println!("dragon: tick {tick}: {} | crystal entities {crystals} | player health {:.1}", inter.dragon.as_ref().unwrap().status(), player.motion.health.health());
                }
                if tick == 60 || tick == 700 {
                    let d = inter.dragon.as_ref().and_then(|f| f.dragon.as_ref()).map(|d| d.position).unwrap();
                    shot(&mut inter, &mut player, &mut s, &format!("flying{tick}"), [d.x + 22.0, d.y + 8.0, d.z + 22.0], [d.x, d.y + 2.0, d.z]);
                }
            }
            println!("dragon: {} ticks in {:.2}s ({:.2} ms a tick), heap +{} KB", ticks, t.elapsed().as_secs_f64(), t.elapsed().as_secs_f64() * 1000.0 / f64::from(ticks), (CUR.load(SeqCst) - mem0) >> 10);
            // the crystals all destroyed: the dragon hurt by the one healing it
            let before = inter.dragon.as_ref().unwrap().status();
            if let Some(m) = inter.mobs.as_mut() {
                let fx: Vec<_> = (0..m.carts.crystals.len()).flat_map(|_| m.carts.hit_crystal(0)).collect();
                println!("dragon: {} crystal blasts", fx.len());
            }
            let _ = inter.tick(&mut player, &mut s.meshes, 0, 0, false);
            println!("dragon: crystals gone: before {before}\ndragon:                after  {}", inter.dragon.as_ref().unwrap().status());
            // perched on the podium: a picture
            let py = inter.dragon.as_ref().map(|f| f.status()).unwrap_or_default();
            let _ = py;
            // the killing blows, then its death
            let hurt = inter.dragon.as_mut().unwrap().hit(0, 500.0, false);
            println!("dragon: big hit {hurt:?}: {}", inter.dragon.as_ref().unwrap().status());
            let orbs0 = inter.xp.orbs.len();
            for tick in 0..900 {
                player.motion.position = horizon_core::geometry::Vec3::new(30.5, player.motion.position.y, 0.5);
                let _ = inter.tick(&mut player, &mut s.meshes, 0, 0, false);
                let st = inter.dragon.as_ref().unwrap().status();
                if tick % 50 == 0 || st.starts_with("no dragon") {
                    println!("dragon: dying {tick}: {st}");
                }
                if tick % 60 == 30 && let Some(d) = inter.dragon.as_ref().and_then(|f| f.dragon.as_ref()) {
                    let p = d.position;
                    shot(&mut inter, &mut player, &mut s, &format!("dying{tick}"), [p.x + 22.0, p.y + 6.0, p.z + 22.0], [p.x, p.y + 2.0, p.z]);
                }
                if st.starts_with("no dragon") {
                    break;
                }
            }
            let status = inter.dragon.as_ref().unwrap().status();
            let name = |p: [i32; 3]| player.state_name(player.world.block(p[0], p[1], p[2]).0);
            let mut portal = 0;
            for x in -3..=3 {
                for z in -3..=3 {
                    for y in 40..80 {
                        if name([x, y, z]).starts_with("minecraft:end_portal") && !name([x, y, z]).contains("frame") {
                            portal += 1;
                        }
                    }
                }
            }
            let egg = (40..90).find(|&y| name([0, y, 0]) == "minecraft:dragon_egg");
            println!("dragon: after: {status} | portal blocks {portal}, egg at y {egg:?}, orbs {} (from {orbs0}), kills stat {:?}", inter.xp.orbs.len(), inter.stats.get("killed", "minecraft:ender_dragon"));
            shot(&mut inter, &mut player, &mut s, "portal", [7.0, f64::from(egg.unwrap_or(64)) + 4.0, 7.0], [0.5, f64::from(egg.unwrap_or(64)) - 3.0, 0.5]);
            inter.dragon.as_ref().unwrap().save();
            let again = hzport::dragon::Fight::open(&dim, seed, 0, Vec::new());
            println!("dragon: saved and read: {}", again.status());
            // the End poem and the credits after the exit portal (credits.rs)
            let mut gui = Gui::load(&paths.root).unwrap();
            let mut win = hzport::credits::WinScreen::new(true, &paths.root, "Player", &gui.atlas);
            for (i, at) in [0.0f32, 330.0, 1400.0, 3800.0, 9000.0, 30000.0].into_iter().enumerate() {
                win.hold(at);
                let mut frame = vec![0u16; 320 * 240];
                let mut batch = gui.batch();
                win.draw(&mut batch, &gui.atlas, 0.0);
                gui.draw(&batch, &mut frame);
                png(&format!("{}/credits-{i}.png", a[4]), &frame, 320, 240);
            }
            println!("dragon: credits screen drawn");
            return;
        }
        let mut r = hzport::raster::Raster::new(320, 240, 48);
        if in_end {
            r.set_foggy(0x0018_1318);
            println!("visit: crystals waiting {}", inter.end_crystals.len());
        }
        let mut frame = vec![0u16; 320 * 240];
        let cam = player.camera();
        s.look_from(player.eye(), 48);
        r.render(&s, &cam);
        r.present(&mut frame, 320, 240);
        png(&format!("{}/visit-{}.png", a[4], f.get(5).unwrap_or(&"view")), &frame, 320, 240);
        return;
    }
    // HZ_ENDLESS_PLAY=ticks: an endless world as the calculator plays it:
    // opened (the land around made and meshed), then flown far in a
    // straight line with the land streaming in and out; time, heap, chunks
    if let Some(ticks) = std::env::var("HZ_ENDLESS_PLAY").ok().and_then(|s| s.parse::<u32>().ok()) {
        use hzport::keys::{FORWARD, RISE};
        let t = Instant::now();
        let base = CUR.load(SeqCst);
        let mut s = hzport::scene::build_endless(&paths, seed, None, 1, None, &mut |_| {}).unwrap();
        let chunks = std::mem::take(&mut s.chunks);
        let mut player = Player::new(&paths.root, s.assets.clone(), chunks, s.spawn, &mut |_| {}).unwrap();
        player.motion.position = horizon_core::geometry::Vec3::new(f64::from(s.spawn[0]) + 0.5, f64::from(s.spawn[1]), f64::from(s.spawn[2]) + 0.5);
        let sim = hzport::level::Level::load(&paths.root, s.assets.registry, &player.world, seed).ok();
        let mut models = hzport::blocks::BlockModels::load(&paths.root).unwrap();
        models.tints = s.tints.clone();
        let db = hzport::items::ItemDb::load(&paths.root).unwrap();
        let drops = hzport::drops::Drops::load(&paths.root, seed).ok();
        let mut inter = hzport::interact::Interact::new(models, Default::default(), db, sim, drops, &player);
        let t1 = Instant::now();
        hzport::interact::stream_endless(&mut s, &mut player, &mut inter, true).unwrap();
        let quads: usize = s.meshes.iter().map(|m| (m.solid.len() + m.translucent.len()) / 4).sum();
        println!(
            "endless play: opened in {:.2}s (land around in {:.0} ms): {} chunks, {} sections meshed, {quads} quads; heap {} above the start",
            t.elapsed().as_secs_f64(),
            t1.elapsed().as_secs_f64() * 1000.0,
            player.world.chunks.len(),
            s.endless.as_ref().unwrap().meshed.len(),
            mib(CUR.load(SeqCst) - base)
        );
        let mut r = hzport::raster::Raster::new(160, 120, 16);
        let mut frame = vec![0u16; 320 * 240];
        let outdir = a[4].clone();
        player.set_creative(true);
        player.motion.flying = true;
        player.motion.yaw = 30.0;
        player.motion.pitch = 15.0;
        let (mut worst, mut made, mut most) = (0.0f64, 0usize, 0usize);
        // high above the land (the hills here reach past 120)
        player.motion.position.y = 300.0;
        let start = player.motion.position;
        for tick in 0..ticks {
            // up above the trees first, then straight on
            player.tick(keys_from(if tick < 0 { RISE } else { FORWARD })).unwrap();
            inter.tick(&mut player, &mut s.meshes, 0, 0, true).unwrap();
            let t = Instant::now();
            let st = hzport::interact::stream(&mut s, &mut player, &mut inter).unwrap();
            worst = worst.max(t.elapsed().as_secs_f64());
            made += st.done.len();
            if tick % 200 == 0 {
                let q = player.motion.position;
                println!("endless at {tick}: {:.1} {:.1} {:.1} flying {} on ground {} chunk loaded {}", q.x, q.y, q.z, player.motion.flying, player.motion.ground.on_ground, player.world.loaded(q.x.floor() as i32, q.z.floor() as i32));
            }
            most = most.max(CUR.load(SeqCst) - base);
            if tick % (ticks / 3).max(1) == ticks / 3 - 1 {
                // down to just above the ground here, the land around it all
                // in, a picture, then back up
                let q = player.motion.position;
                let (bx, bz) = (q.x.floor() as i32, q.z.floor() as i32);
                let ground = (-64..320).rev().find(|&y| player.world.block(bx, y, bz).0 != 0).unwrap_or(64);
                player.motion.position.y = f64::from(ground) + 3.0;
                hzport::interact::stream(&mut s, &mut player, &mut inter).unwrap();
                hzport::interact::stream_endless(&mut s, &mut player, &mut inter, true).unwrap();
                let pitch = player.motion.pitch;
                player.motion.pitch = 20.0;
                let cam = player.camera();
                s.look_from(player.eye(), 16);
                r.render(&s, &cam);
                r.present(&mut frame, 320, 240);
                png(&format!("{outdir}/n{}-flown.png", tick / (ticks / 3).max(1)), &frame, 320, 240);
                player.motion.pitch = pitch;
                player.motion.position.y = q.y;
            }
        }
        let p = player.motion.position;
        let quads: usize = s.meshes.iter().map(|m| (m.solid.len() + m.translucent.len()) / 4).sum();
        println!(
            "endless play: flew {:.0} blocks in {ticks} ticks; {made} chunks made, slowest frame of streaming {:.1} ms; {} chunks held, {} pieces, {quads} quads; heap {} above the start now, {} at most",
            ((p.x - start.x).powi(2) + (p.z - start.z).powi(2)).sqrt(),
            worst * 1000.0,
            player.world.chunks.len(),
            s.meshes.len(),
            mib(CUR.load(SeqCst) - base),
            mib(most)
        );
        return;
    }
    if let Some(size) = std::env::var("HZ_AREA").ok().and_then(|s| s.parse::<i32>().ok()) {
        // a new world's area made (each pass: time, heap), what it takes on
        // flash, opened again (nothing to make), then walked across with its
        // chunks streaming in and out, an edit kept over an unload
        if let Ok(v) = std::env::var("HZ_BIG") {
            BIG.store(true, SeqCst);
            BIG_BT.store(v == "bt", SeqCst);
            if let Some(n) = std::env::var("HZ_BIG_MIN").ok().and_then(|n| n.parse().ok()) {
                BIG_MIN.store(n, SeqCst);
            }
        }
        let meshes_file = paths.world.with_file_name(hzport::scene::MESHES_FILE);
        let _ = std::fs::remove_file(&paths.world);
        let _ = std::fs::remove_file(&meshes_file);
        let base = CUR.load(SeqCst);
        PEAK.store(base, SeqCst);
        let t = Instant::now();
        let mut last = String::new();
        let s = build(&paths, size, seed, None, None, &mut |l| {
            let pass = l.starts_with("making the world ");
            // HZ_DECO_TRACK: what the first decorations leave allocated
            if std::env::var_os("HZ_DECO_TRACK").is_some() {
                if l == "decoration generator" {
                    TRACK.store(true, SeqCst);
                } else if l.starts_with("TMP deco 7 ") {
                    TRACK.store(false, SeqCst);
                    report_live();
                }
            }
            if !pass {
                println!("{:7.1}s {l}: heap {} above the start, peak {}", t.elapsed().as_secs_f64(), mib(CUR.load(SeqCst) - base), mib(PEAK.swap(CUR.load(SeqCst), SeqCst) - base));
            }
            last = l.to_string();
        })
        .unwrap();
        let fsize = |p: &std::path::Path| std::fs::metadata(p).map_or(0, |m| m.len());
        println!(
            "area {size}x{size}: made in {:.1}s ({last}); chunks {} KB, meshes {} KB",
            t.elapsed().as_secs_f64(),
            fsize(&paths.world) >> 10,
            fsize(&meshes_file) >> 10
        );
        let area = s.stream.as_ref().unwrap().area;
        drop(s);
        if std::env::var_os("HZ_ZBENCH").is_some() {
            // the mesh records at other zlib levels: time and size
            let m = hzport::store::Store::open(&meshes_file).unwrap();
            let recs: Vec<Vec<u8>> = (0..area.size * area.size)
                .map(|i| m.get_bytes(area.min[0] + i % area.size, area.min[1] + i / area.size).unwrap().unwrap())
                .collect();
            let raw: usize = recs.iter().map(Vec::len).sum();
            for level in [1u8, 3, 6, 9, 10] {
                let t = Instant::now();
                let n: usize = recs.iter().map(|r| miniz_oxide::deflate::compress_to_vec_zlib(r, level).len()).sum();
                println!("zlib {level}: {} KB of {} KB raw, {:.2}s", n >> 10, raw >> 10, t.elapsed().as_secs_f64());
            }
            // the chunk records (packed blocks and biomes)
            let c = hzport::store::Store::open(&paths.world).unwrap();
            let recs: Vec<Vec<u8>> = (0..area.size * area.size)
                .map(|i| c.get_bytes(area.min[0] + i % area.size, area.min[1] + i / area.size).unwrap().unwrap())
                .collect();
            let raw: usize = recs.iter().map(Vec::len).sum();
            for level in [1u8, 3, 6, 9, 10] {
                let t = Instant::now();
                let n: usize = recs.iter().map(|r| miniz_oxide::deflate::compress_to_vec_zlib(r, level).len()).sum();
                println!("chunks zlib {level}: {} KB of {} KB raw, {:.2}s", n >> 10, raw >> 10, t.elapsed().as_secs_f64());
            }
        }
        let t = Instant::now();
        let mut steps = Vec::new();
        // HZ_OPEN_TRACK: what opening a made world holds, by who allocated it
        let open_track = std::env::var_os("HZ_OPEN_TRACK").is_some();
        let before_open = CUR.load(SeqCst);
        TRACK.store(open_track, SeqCst);
        let mut s = build(&paths, size, seed, None, None, &mut |l| steps.push(l.to_string())).unwrap();
        TRACK.store(false, SeqCst);
        println!("opened again in {:.2}s: {}", t.elapsed().as_secs_f64(), steps.join(", "));
        let quads_held: usize = s.meshes.iter().map(|m| (m.solid.len() + m.translucent.len()) / 4).sum();
        let cap: usize = s.meshes.iter().map(|m| (m.solid.capacity() + m.translucent.capacity()) * 14).sum();
        println!(
            "opened world holds {}: {} chunks, {} sections, {quads_held} quads = {} KB of vertices ({} KB allocated)",
            mib(CUR.load(SeqCst) - before_open),
            s.chunks.len(),
            s.meshes.len(),
            quads_held * 56 >> 10,
            cap >> 10
        );
        if open_track {
            report_live();
        }
        let quads = |m: &[hzport::scene::SectionMesh], c: (i32, i32)| {
            m.iter().filter(|m| (m.origin[0].div_euclid(16), m.origin[2].div_euclid(16)) == c).map(|m| (m.solid.len() + m.translucent.len()) / 4).sum::<usize>()
        };
        let assets = s.assets.clone();
        let chunks = std::mem::take(&mut s.chunks);
        // HZ_PLAY_TRACK: what the player, the block simulation, models, items,
        // dropped items, particles and ambient effects hold, by who allocated it
        let play_track = std::env::var_os("HZ_PLAY_TRACK").is_some();
        TRACK.store(play_track, SeqCst);
        let mut player = Player::new(&paths.root, assets.clone(), chunks, s.spawn, &mut |_| {}).unwrap();
        let sim = hzport::level::Level::load(&paths.root, assets.registry, &player.world, seed).ok();
        let mut models = hzport::blocks::BlockModels::load(&paths.root).unwrap();
        models.tints = s.tints.clone();
        let db = hzport::items::ItemDb::load(&paths.root).unwrap();
        let mut inter = hzport::interact::Interact::new(models, Default::default(), db, sim, None, &player);
        if play_track {
            inter.drops = hzport::drops::Drops::load(&paths.root, seed).ok();
            let gui = Gui::load(&paths.root).unwrap();
            inter.particles = Some(hzport::particles::Particles::new(&paths.root, &gui.atlas.sprites, 0));
            drop(gui);
            TRACK.store(false, SeqCst);
            report_live();
            return;
        }
        // an edit at the spawn: a planks block above the ground
        let home = (s.spawn[0].div_euclid(16), s.spawn[2].div_euclid(16));
        let planks = player.default_state("minecraft:oak_planks").unwrap();
        let at = [s.spawn[0], s.spawn[1] + 2, s.spawn[2]];
        inter.models.set_block(&mut player.world, &mut s.meshes, at, planks).unwrap();
        inter.edits.0.insert(at, planks);
        let home_quads = quads(&s.meshes, home);
        // the water of the chunks around home, and the translucent quads there
        let water_id = player.default_state("minecraft:water").unwrap();
        let water_near = |player: &Player| {
            let mut n = 0;
            for x in (home.0 - 2) * 16..(home.0 + 3) * 16 {
                for z in (home.1 - 2) * 16..(home.1 + 3) * 16 {
                    for y in -64..320 {
                        if player.world.block(x, y, z).0 == water_id {
                            n += 1;
                        }
                    }
                }
            }
            n
        };
        let see_through = |m: &[hzport::scene::SectionMesh]| m.iter().filter(|m| (m.origin[0].div_euclid(16) - home.0).abs() <= 2 && (m.origin[2].div_euclid(16) - home.1).abs() <= 2).map(|m| m.translucent.len() / 4).sum::<usize>();
        let (water0, glass0) = (water_near(&player), see_through(&s.meshes));
        let ticking = std::env::var_os("HZ_WATER").is_some();
        let walk_base = CUR.load(SeqCst);
        let (mut loads, mut worst, mut most) = (0, 0.0f64, 0);
        let mut go = |player: &mut Player, s: &mut hzport::scene::Scene, inter: &mut hzport::interact::Interact, x: f64, z: f64| {
            player.motion.position.x = x;
            player.motion.position.z = z;
            for _ in 0..9 {
                let before = player.world.chunks.len();
                let t = Instant::now();
                hzport::interact::stream(s, player, inter).unwrap();
                if ticking {
                    inter.tick(player, &mut s.meshes, 0, 0, true).unwrap();
                }
                let held = player.world.chunks.len();
                most = most.max(held);
                if held > before || t.elapsed().as_secs_f64() > 0.0005 {
                    loads += 1;
                    worst = worst.max(t.elapsed().as_secs_f64());
                }
            }
        };
        let [x0, z0, x1, z1] = area.bounds();
        let (sx, sz) = (player.motion.position.x, player.motion.position.z);
        // east to the edge, then the whole area row by row, then home
        let mut x = sx;
        while x < x1 {
            go(&mut player, &mut s, &mut inter, x, sz);
            x += 8.0;
        }
        let mut z = z0 + 1.0;
        let mut east = false;
        while z < z1 {
            let mut x = if east { x0 + 1.0 } else { x1 - 1.0 };
            while (x0..x1).contains(&x) {
                go(&mut player, &mut s, &mut inter, x, z);
                x += if east { 8.0 } else { -8.0 };
            }
            east = !east;
            z += 16.0;
        }
        let after_walk = CUR.load(SeqCst);
        go(&mut player, &mut s, &mut inter, sx, sz);
        let back = player.world.block(at[0], at[1], at[2]).0;
        let mut kinds = std::collections::BTreeMap::<String, usize>::new();
        for (p, &st) in &inter.edits.0 {
            if player.state_name(st) != "minecraft:water" {
                *kinds.entry(player.state_name(st)).or_default() += 1;
            }
            let _ = p;
        }
        println!("water: around home {} blocks now vs {water0} before, translucent quads {} vs {glass0}; edits {} ({kinds:?})", water_near(&player), see_through(&s.meshes), inter.edits.0.len());
        println!(
            "walk: {loads} chunk loads, slowest {:.1} ms, at most {most} chunks held; heap {} after the walk vs {} before it",
            worst * 1000.0,
            mib(after_walk - base),
            mib(walk_base - base)
        );
        println!(
            "home again: planks kept {} ({back} vs {planks}), its chunk {} quads now vs {home_quads} before, {} meshes held",
            back == planks,
            quads(&s.meshes, home),
            s.meshes.len()
        );
        // HZ_ENDLESS=seed: the endless worlds' generator: chunks around its
        // spawn made, lit and meshed (timed), and views of them
        if let Some(gseed) = std::env::var("HZ_ENDLESS").ok().and_then(|v| v.parse::<i64>().ok()) {
            use hzport::endless::{BIOME_NAMES, BiomeIds, Generator};
            let biomes = horizon_render_core::biome::Biomes::load(&paths.root).unwrap();
            let ids: Vec<u16> = BIOME_NAMES.iter().map(|n| biomes.id(n)).collect();
            let bio = BiomeIds { plains: ids[0], forest: ids[1], birch_forest: ids[2], desert: ids[3], taiga: ids[4], snowy_plains: ids[5], ocean: ids[6], beach: ids[7], stony_peaks: ids[8] };
            let mut tints = hzport::blocks::Tints::default();
            tints.plains = Some(bio.plains);
            for &id in &ids {
                let c = biomes.get(id);
                let modifier = match c.modifier {
                    horizon_render_core::biome::GrassModifier::None => 0,
                    horizon_render_core::biome::GrassModifier::DarkForest => 1,
                    horizon_render_core::biome::GrassModifier::Swamp => 2,
                };
                tints.of.insert(id, hzport::blocks::Colours { grass: c.grass & 0xFF_FFFF, foliage: c.foliage & 0xFF_FFFF, dry: c.dry_foliage & 0xFF_FFFF, water: c.water & 0xFF_FFFF, modifier });
            }
            drop(biomes);
            inter.models.tints = tints;
            let blocks = Generator::blocks(&|n| player.default_state(n), &|id, k, v| player.state_with(id, k, v)).expect("a block the generator places is missing");
            let g = Generator::new(gseed, blocks, bio);
            let spawn = g.spawn();
            println!("endless: seed {gseed}, spawn {spawn:?}");
            player.world.chunks.clear();
            s.meshes.clear();
            let (scx, scz) = (spawn[0].div_euclid(16), spawn[2].div_euclid(16));
            let r = 3;
            let t = Instant::now();
            let before = CUR.load(SeqCst);
            for cz in scz - r..=scz + r {
                for cx in scx - r..=scx + r {
                    let c = g.chunk(cx, cz);
                    player.world.chunks.insert((cx, cz), std::sync::Arc::new(c));
                }
            }
            let n = ((2 * r + 1) * (2 * r + 1)) as f64;
            let st: Vec<String> = ["columns", "caves", "fill", "ores", "plants", "sections", "light"].iter().zip(&hzport::endless::STAGES).map(|(k, v)| format!("{k} {:.2}", v.load(SeqCst) as f64 / n / 1000.0)).collect();
            println!("endless: ms a chunk by stage: {}", st.join(", "));
            println!("endless: {n} chunks made in {:.1} ms each, {} a chunk held", t.elapsed().as_secs_f64() * 1000.0 / n, mib(((CUR.load(SeqCst) - before) as f64 / n) as usize));
            // the sections from 2 below the spawn's to 2 above, in the 5x5 around it
            let sy = spawn[1].div_euclid(16);
            let mut origins = Vec::new();
            for cz in scz - 2..=scz + 2 {
                for cx in scx - 2..=scx + 2 {
                    for y in sy - 2..=sy + 2 {
                        origins.push([cx * 16, y * 16, cz * 16]);
                    }
                }
            }
            let t = Instant::now();
            let mut worst = 0.0f64;
            for o in &origins {
                let t1 = Instant::now();
                inter.models.mesh_sections(&player.world, &mut s.meshes, &[*o]);
                worst = worst.max(t1.elapsed().as_secs_f64());
            }
            let quads: usize = s.meshes.iter().map(|m| (m.solid.len() + m.translucent.len()) / 4).sum();
            println!("endless: {} sections meshed, {:.1} ms each, slowest {:.1} ms; {quads} quads in {} pieces", origins.len(), t.elapsed().as_secs_f64() * 1000.0 / origins.len() as f64, worst * 1000.0, s.meshes.len());
            for m in &s.meshes {
                s.occlusion.set(hzport::scene::section_key(m.origin), horizon_render_core::mesher::ALL_VISIBLE);
            }
            let mut r = hzport::raster::Raster::new(160, 120, 40);
            let mut frame = vec![0u16; 320 * 240];
            let gui = Gui::load(&paths.root).unwrap();
            let _ = gui;
            for (k, (yaw, pitch, up)) in [(0.0f32, 15.0f32, 2.0f64), (120.0, 25.0, 12.0), (240.0, 35.0, 30.0)].into_iter().enumerate() {
                player.motion.position = horizon_core::geometry::Vec3::new(f64::from(spawn[0]) + 0.5, f64::from(spawn[1]) + up, f64::from(spawn[2]) + 0.5);
                player.motion.yaw = yaw;
                player.motion.pitch = pitch;
                let cam = player.camera();
                s.look_from(player.eye(), 40);
                r.render(&s, &cam);
                r.present(&mut frame, 320, 240);
                png(&format!("{}/e{k}-endless.png", std::env::var("HZ_OUT").unwrap_or("/tmp".into())), &frame, 320, 240);
            }
            // a map of the land around (biome colours, darker lower)
            let mut map = vec![0u16; 320 * 240];
            for py in 0..240 {
                for px in 0..320 {
                    let (x, z) = (spawn[0] + (px - 160) * 8, spawn[2] + (py - 120) * 8);
                    let c = g.map_colour(x, z);
                    map[(py * 320 + px) as usize] = c;
                }
            }
            png(&format!("{}/e3-map.png", std::env::var("HZ_OUT").unwrap_or("/tmp".into())), &map, 320, 240);
            return;
        }
        // HZ_FLY=ticks: the calculator's play loop (player, block simulation,
        // dropped items, particles, streaming, the world drawn) flying across
        // the area in squares, creative
        if let Some(ticks) = std::env::var("HZ_FLY").ok().and_then(|v| v.parse::<u32>().ok()) {
            use hzport::keys::FORWARD;
            let mut gui = Gui::load(&paths.root).unwrap();
            inter.drops = hzport::drops::Drops::load(&paths.root, seed).ok();
            inter.particles = Some(hzport::particles::Particles::new(&paths.root, &gui.atlas.sprites, 0));
            if let Ok(a) = hzport::ambient::Ambient::load(&paths.root, player.registry()) {
                inter.set_ambient(a, &player.world);
            }
            let mut r = hzport::raster::Raster::new(160, 120, 16);
            let mut frame = vec![0u16; 320 * 240];
            player.set_creative(true);
            player.motion.flying = true;
            player.motion.pitch = 10.0;
            let start = CUR.load(SeqCst);
            PEAK.store(start, SeqCst);
            println!("fly start: heap {}", mib(start));
            let (mut most, mut loads) = (0usize, 0usize);
            for t in 0..ticks {
                if t % 240 == 0 {
                    player.motion.yaw += 90.0;
                }
                player.tick(keys_from(FORWARD)).unwrap();
                let m = &mut player.motion;
                m.position.x = m.position.x.clamp(f64::from(x0) + 0.3, f64::from(x1) - 0.3);
                m.position.z = m.position.z.clamp(f64::from(z0) + 0.3, f64::from(z1) - 0.3);
                inter.aim(&player, player.eye(), true);
                inter.tick(&mut player, &mut s.meshes, 0, 0, true).unwrap();
                loads += hzport::interact::stream(&mut s, &mut player, &mut inter).unwrap().done.len();
                let cam = player.camera();
                s.look_from(player.eye(), 16);
                r.render(&s, &cam);
                if let Some(d) = inter.drops.as_mut() {
                    d.draw(&mut r, &cam, &mut gui, 0.5);
                }
                inter.draw_particles(&player, &mut r, &cam, &mut gui, player.eye(), 0.5);
                r.present(&mut frame, 320, 240);
                most = most.max(CUR.load(SeqCst));
            }
            println!("fly: {ticks} ticks, {loads} chunks read; heap {} at the start, {} at most, {} at the end", mib(start), mib(most), mib(CUR.load(SeqCst)));
        }
        return;
    }
    if std::env::var_os("HZ_WORLDS").is_some() {
        // worlds one after another as the calculator opens them from the
        // title: built, played (walking, breaking, placing, the simulation),
        // closed and its assets released; the heap after each
        let base = CUR.load(SeqCst);
        let seed: i64 = seed;
        TRACK.store(true, SeqCst);
        for (round, seed) in [seed, seed ^ 0x5555, seed.wrapping_add(7)].into_iter().enumerate() {
            let _ = std::fs::remove_file(&paths.world);
            let _ = std::fs::remove_file(paths.world.with_file_name(hzport::scene::MESHES_FILE));
            let scene = build(&paths, radius, seed, None, None, &mut |_| {}).unwrap();
            let assets = scene.assets.clone();
            let mut scene = scene;
            let chunks = std::mem::take(&mut scene.chunks);
            let mut player = Player::new(&paths.root, assets.clone(), chunks, scene.spawn, &mut |_| {}).unwrap();
            let sim = hzport::level::Level::load(&paths.root, assets.registry, &player.world, seed).ok();
            let drops = hzport::drops::Drops::load(&paths.root, seed).ok();
            let mut models = hzport::blocks::BlockModels::load(&paths.root).unwrap();
            models.tints = scene.tints.clone();
            let db = hzport::items::ItemDb::load(&paths.root).unwrap();
            let mut inter = hzport::interact::Interact::new(models, Default::default(), db, sim, drops, &player);
            inter.creative_hotbar();
            use hzport::keys::{BREAK, FORWARD, PLACE};
            for t in 0..400u32 {
                player.motion.pitch = 40.0;
                player.tick(keys_from(if t % 3 == 0 { FORWARD } else { 0 })).unwrap();
                inter.aim(&player, player.eye(), t % 2 == 0);
                let act = if t % 40 < 20 { BREAK } else { PLACE };
                inter.tick(&mut player, &mut scene.meshes, act, act, t % 2 == 0).unwrap();
            }
            let peak = PEAK.swap(0, SeqCst);
            drop(inter);
            drop(player);
            drop(scene);
            let released = hzport::scene::release_assets(assets).is_ok();
            hzport::scene::release_scratch();
            println!(
                "world {round}: peak {}, after closing {} above the start (assets released: {released})",
                mib(peak - base),
                mib(CUR.load(SeqCst).saturating_sub(base))
            );
            if round == 0 {
                TRACK.store(false, SeqCst);
                report_live();
            }
        }
        // the program's end on the calculator: the interned names freed too
        let before = CUR.load(SeqCst);
        let (strings, lists) = horizon_world::intern::nspire_take_all();
        let n = (strings.len(), lists.len());
        for s in strings {
            drop(unsafe { Box::from_raw(s as *const str as *mut str) });
        }
        for l in lists {
            drop(unsafe { Box::from_raw(l as *const [_] as *mut [(horizon_world::intern::Sym, horizon_world::intern::Sym)]) });
        }
        println!("interned names freed: {} strings, {} lists, {} given back; {} above the start", n.0, n.1, mib(before - CUR.load(SeqCst)), mib(CUR.load(SeqCst).saturating_sub(base)));
        return;
    }
    let mut scene = build(&paths, radius, seed, None, None, &mut |l| {
        if !l.starts_with("chunk ") {
            println!("{:.2}s {l}", t0.elapsed().as_secs_f64());
        }
    })
    .unwrap();
    let quads: usize = scene.meshes.iter().map(|m| (m.solid.len() + m.translucent.len()) / 4).sum();
    println!("{} sections, {quads} quads; heap {} now, peak {}", scene.meshes.len(), mib(CUR.load(SeqCst)), mib(PEAK.swap(0, SeqCst)));
    let mut r = Raster::new(160, 120, 40);
    let mut screen = vec![0u16; 320 * 240];
    let mut shot = |r: &mut Raster, scene: &hzport::scene::Scene, cam: &Camera, name: &str| {
        let t = Instant::now();
        r.render(scene, cam);
        println!("{name}: {} triangles, {:.1} ms", r.drawn_triangles, t.elapsed().as_secs_f64() * 1000.0);
        r.present(&mut screen, 320, 240);
        png(&format!("{out}/{name}.png"), &screen, 320, 240);
    };

    if a.get(6).map(String::as_str) == Some("--fly") {
        let mut cam = Camera {
            x: scene.spawn[0] * 256 + 128,
            y: (scene.spawn[1] + 7) * 256,
            z: scene.spawn[2] * 256 + 128,
            yaw: 128,
            pitch: -60,
            roll: 0,
        };
        let moves: &[(&str, u32, usize)] = &[
            ("view0", 0, 0),
            ("view1", keys::TURN_RIGHT, 16),
            ("view2", keys::TURN_RIGHT, 16),
            ("view3", keys::LOOK_DOWN | keys::FORWARD, 6),
        ];
        for (name, input, steps) in moves {
            for _ in 0..*steps {
                fly(&mut cam, &r, *input);
            }
            shot(&mut r, &scene, &cam, name);
        }
        return;
    }

    // Horizon's player, walking
    let t = Instant::now();
    BIG.store(std::env::var_os("HZ_BIG").is_some(), SeqCst);
    let chunks = std::mem::take(&mut scene.chunks);
    let mut player = Player::new(&paths.root, scene.assets.clone(), chunks, scene.spawn, &mut |l| {
        println!("{:.2}s {l}", t.elapsed().as_secs_f64())
    })
    .unwrap();
    println!("player ready: heap {} now, peak {}; blocks live {}, most {}", mib(CUR.load(SeqCst)), mib(PEAK.load(SeqCst)), LIVE.load(SeqCst), LIVE_PEAK.load(SeqCst));
    let gui_track = std::env::var_os("HZ_GUI_MEM").is_some();
    TRACK.store(gui_track, SeqCst);
    let gui_before = CUR.load(SeqCst);
    let mut gui = Gui::load(&paths.root).unwrap();
    if gui_track {
        TRACK.store(false, SeqCst);
        println!("gui load holds {}", mib(CUR.load(SeqCst) - gui_before));
        report_live();
        return;
    }
    let mut hud = Hud::default();
    let mut frame = vec![0u16; 320 * 240];
    println!("gui ready: heap {} now, peak {}; blocks live {}, most {}", mib(CUR.load(SeqCst)), mib(PEAK.load(SeqCst)), LIVE.load(SeqCst), LIVE_PEAK.load(SeqCst));
    use hzport::keys::*;
    let moves: &[(&str, u32, usize)] = &[
        ("p0-spawn", 0, 40),
        ("p1-walk", FORWARD, 30),
        ("p2-turn", TURN_RIGHT, 10),
        ("p3-jump", FORWARD | RISE, 30),
        ("p4-sneak", BACK | SINK, 20),
        ("p5-look", LOOK_DOWN, 8),
    ];
    let t = Instant::now();
    let mut ticks = 0;
    for (name, input, n) in moves {
        for _ in 0..*n {
            let (yaw, pitch) = look_from(*input, 0.05);
            player.turn(yaw, pitch);
            player.tick(keys_from(*input)).unwrap();
            ticks += 1;
        }
        let m = &player.motion;
        println!(
            "{name}: at {:.3} {:.3} {:.3}, on ground {}, yaw {:.0}",
            m.position.x, m.position.y, m.position.z, m.ground.on_ground, m.yaw
        );
        // the world, then Horizon's HUD over it
        let t = Instant::now();
        scene.look_from(player.eye(), 40);
        r.render(&scene, &player.camera());
        r.present(&mut frame, 320, 240);
        let batch = hud.batch(&gui, &mut player, 0, false);
        gui.draw(&batch, &mut frame);
        println!(
            "{name}: {} triangles, {} HUD vertices, {:.1} ms; sections in view {}, {} culled as unseen",
            r.drawn_triangles,
            batch.vertices.len(),
            t.elapsed().as_secs_f64() * 1000.0,
            r.sections.0,
            r.sections.1
        );
        png(&format!("{out}/{name}.png"), &frame, 320, 240);
    }
    println!("{ticks} ticks, {:.2} ms per tick (with the frames)", t.elapsed().as_secs_f64() * 1000.0 / ticks as f64);

    // breaking and placing: the block ahead and below goes, planks go back
    {
        use hzport::interact::Interact;
        use hzport::keys::{BREAK, PLACE};
        let m0 = CUR.load(SeqCst);
        let mut models = hzport::blocks::BlockModels::load(&paths.root).unwrap();
        models.tints = scene.tints.clone();
        let m1 = CUR.load(SeqCst);
        let db = hzport::items::ItemDb::load(&paths.root).unwrap();
        let m2 = CUR.load(SeqCst);
        println!("memsteps: gui {} (before it {}), block models {}, items {}", mib(m0 - gui_before), mib(gui_before), mib(m1 - m0), mib(m2 - m1));
        let sim = hzport::level::Level::load(&paths.root, scene.assets.registry, &player.world, seed).ok();
        println!("block simulation: {}; heap {} now", sim.is_some(), mib(CUR.load(SeqCst)));
        let drops = hzport::drops::Drops::load(&paths.root, seed).ok();
        println!("dropped items: {}; heap {} now", drops.is_some(), mib(CUR.load(SeqCst)));
        let mut inter = Interact::new(models, Default::default(), db, sim, drops, &player);
        let m3 = CUR.load(SeqCst);
        inter.particles = Some(hzport::particles::Particles::new(&paths.root, &gui.atlas.sprites, 0));
        let m4 = CUR.load(SeqCst);
        match hzport::ambient::Ambient::load(&paths.root, player.registry()) {
            Ok(a) => inter.set_ambient(a, &player.world),
            Err(e) => println!("ambient: {e}"),
        }
        println!("memsteps: particles {}, ambient {}", mib(m4 - m3), mib(CUR.load(SeqCst) - m4));
        eprintln!("--- loaded for play");
        println!("loaded for play: heap {}; blocks live {}, most {}", mib(CUR.load(SeqCst)), LIVE.load(SeqCst), LIVE_PEAK.load(SeqCst));
        hud.creative = true;
        inter.creative_hotbar();
        for (shown, s) in hud.slots.iter_mut().zip(&inter.inv.slots) {
            *shown = s.map(|s| hzport::hud::Slot { state: u32::from(s.item), count: s.count, icon: hzport::hud::icon_for(&gui, &inter.db.items[s.item as usize].id), glint: hzport::tooltip::glint(&inter.db, s) });
        }
        for (name, key, slot, pitch) in [("b0-aim", 0, 0, 50.0), ("b1-broken", BREAK, 0, 50.0), ("b2-aim-low", 0, 4, 75.0), ("b3-placed", PLACE, 4, 75.0)] {
            hud.selected = slot;
            inter.inv.selected = slot as usize;
            player.motion.pitch = pitch;
            inter.aim(&player, player.eye(), true);
            let before = inter.target;
            if key != 0 {
                inter.tick(&mut player, &mut scene.meshes, key, key, true).unwrap();
                inter.aim(&player, player.eye(), true);
            }
            let cam = player.camera();
            scene.look_from(player.eye(), 40);
            r.render(&scene, &cam);
            r.present(&mut frame, 320, 240);
            if let Some((b, shape)) = inter.outline(&player) {
                r.outline(&cam, b, &shape.edges, &mut frame);
            }
            let batch = hud.batch(&gui, &mut player, 0, false);
            gui.draw(&batch, &mut frame);
            println!("{name}: target before {before:?}, after {:?}, {} triangles", inter.target, r.drawn_triangles);
            if name == "b1-broken" {
                // new particles join at the next tick (`ParticleEngine.tick`'s pending list)
                inter.tick(&mut player, &mut scene.meshes, 0, 0, true).unwrap();
                let n = inter.particles.as_ref().map_or(0, |p| p.len());
                let cam = player.camera();
                r.render(&scene, &cam);
                let before = r.color_hash();
                inter.draw_particles(&player, &mut r, &cam, &mut gui, player.eye(), 0.5);
                println!("particles: {n} after breaking a block; drawn: {}", before != r.color_hash());
                r.present(&mut frame, 320, 240);
                png(&format!("{out}/b1-crumbs.png"), &frame, 320, 240);
                for _ in 0..40 {
                    inter.tick(&mut player, &mut scene.meshes, 0, 0, true).unwrap();
                }
                println!("particles: {} two seconds later", inter.particles.as_ref().map_or(0, |p| p.len()));
            }
            png(&format!("{out}/{name}.png"), &frame, 320, 240);
        }
        // a planks block placed in the open, two blocks ahead at eye height, seen level
        let p = player.motion.position;
        let at = [p.x.floor() as i32, p.y.floor() as i32 + 1, p.z.floor() as i32 + 2];
        let planks = player.default_state("minecraft:oak_planks").unwrap();
        inter.models.set_block(&mut player.world, &mut scene.meshes, at, planks).unwrap();
        player.motion.pitch = 10.0;
        player.motion.yaw = 0.0;
        let cam = player.camera();
        scene.look_from(player.eye(), 40);
        r.render(&scene, &cam);
        r.present(&mut frame, 320, 240);
        let cube = inter.models.shape(planks);
        r.outline(&cam, at, &cube.edges, &mut frame);
        png(&format!("{out}/b4-planks.png"), &frame, 320, 240);
        println!("b4-planks at {at:?}");
        // Horizon's block simulation: a torch on the planks' side, a door
        // on the ground behind (both halves), then opened by a right click
        let registry = scene.assets.registry;
        let describe = |player: &Player, p: [i32; 3]| {
            let s = player.world.block(p[0], p[1], p[2]);
            registry.state(s).map(|st| format!("{} {:?}", st.name.as_str(), st.properties)).unwrap_or_default()
        };
        for (name, slot, yaw, pitch) in [("b5-torch", 7usize, 0.0f32, 10.0f32), ("b6-door", 8, 180.0, 60.0), ("b7-door-open", 8, 180.0, 40.0)] {
            hud.selected = slot as i32;
            inter.inv.selected = slot;
            player.motion.yaw = yaw;
            player.motion.pitch = pitch;
            inter.aim(&player, player.eye(), true);
            let target = inter.target;
            inter.tick(&mut player, &mut scene.meshes, PLACE, PLACE, true).unwrap();
            for _ in 0..5 {
                inter.tick(&mut player, &mut scene.meshes, 0, 0, true).unwrap();
            }
            if let Some((b, before)) = target {
                println!("{name}: clicked {b:?} = {}; in front {before:?} = {}; above that = {}", describe(&player, b), describe(&player, before), describe(&player, [before[0], before[1] + 1, before[2]]));
            } else {
                println!("{name}: no target");
            }
            let cam = player.camera();
            scene.look_from(player.eye(), 40);
            r.render(&scene, &cam);
            r.present(&mut frame, 320, 240);
            // the selection box on what is now under the crosshair (its own shape)
            inter.aim(&player, player.eye(), true);
            if let Some((b, shape)) = inter.outline(&player) {
                println!("{name}: outline on {b:?} = {}: {} boxes, {} edges", describe(&player, b), shape.boxes.len(), shape.edges.len());
                r.outline(&cam, b, &shape.edges, &mut frame);
            }
            let batch = hud.batch(&gui, &mut player, 0, false);
            gui.draw(&batch, &mut frame);
            png(&format!("{out}/{name}.png"), &frame, 320, 240);
        }
        // breaking in survival: the crack at stages along the way
        player.motion.yaw = 30.0;
        player.motion.pitch = 45.0;
        inter.inv.selected = 0;
        inter.inv.slots[0] = None;
        inter.aim(&player, player.eye(), false);
        if let Some((b, _)) = inter.target {
            for (name, ticks) in [("c0-crack", 6), ("c1-crack", 10)] {
                for _ in 0..ticks {
                    inter.aim(&player, player.eye(), false);
                    inter.tick(&mut player, &mut scene.meshes, BREAK, 0, false).unwrap();
                }
                let cam = player.camera();
                scene.look_from(player.eye(), 40);
                r.render(&scene, &cam);
                inter.draw_crack(&player, &mut r, &scene.atlas, &cam);
                r.present(&mut frame, 320, 240);
                if let Some((t, shape)) = inter.outline(&player) {
                    r.outline(&cam, t, &shape.edges, &mut frame);
                }
                println!("{name}: breaking {b:?} = {}, progress {:?}", describe(&player, b), inter.progress());
                png(&format!("{out}/{name}.png"), &frame, 320, 240);
            }
        }
        // a dropped item (Horizon's ItemEntity): popped two blocks ahead, falls
        // and settles, drawn, then picked up when the player walks onto it
        if inter.drops.is_some() {
            player.motion.yaw = 0.0;
            player.motion.pitch = 30.0;
            let p = player.motion.position;
            let at = [p.x.floor() as i32, p.y.floor() as i32 + 1, p.z.floor() as i32 + 2];
            inter.drops.as_mut().unwrap().pop(at, "minecraft:dirt", 3);
            for _ in 0..30 {
                inter.tick(&mut player, &mut scene.meshes, 0, 0, false).unwrap();
            }
            let drops = inter.drops.as_mut().unwrap();
            println!("b8-drop: {:?}", drops.items.iter().map(|i| (i.stack.item.clone(), i.stack.count, i.position, i.on_ground)).collect::<Vec<_>>());
            let cam = player.camera();
            scene.look_from(player.eye(), 40);
            r.render(&scene, &cam);
            drops.draw(&mut r, &cam, &mut gui, 0.0);
            r.present(&mut frame, 320, 240);
            png(&format!("{out}/b8-drop.png"), &frame, 320, 240);
            let dirt = inter.db.item("minecraft:dirt").unwrap();
            let had: u32 = inter.inv.slots.iter().flatten().filter(|s| s.item == dirt).map(|s| u32::from(s.count)).sum();
            let item_at = inter.drops.as_ref().unwrap().items.iter().find(|i| &*i.stack.item == "minecraft:dirt").map(|i| i.position);
            if let Some(q) = item_at {
                player.motion.position = q;
            }
            for _ in 0..3 {
                inter.tick(&mut player, &mut scene.meshes, 0, 0, false).unwrap();
            }
            let has: u32 = inter.inv.slots.iter().flatten().filter(|s| s.item == dirt).map(|s| u32::from(s.count)).sum();
            println!("b9-pickup: dirt {had} -> {has}, items left {}", inter.drops.as_ref().unwrap().items.len());
        }
        // buckets (survival): a water bucket poured on the ground ahead, the
        // water flowing for a second, then the source scooped up again
        {
            let water_bucket = inter.db.item("minecraft:water_bucket").unwrap();
            inter.inv.selected = 2;
            inter.inv.slots[2] = Some(hzport::items::Stack::new(water_bucket, 1));
            player.motion.yaw = 0.0;
            player.motion.pitch = 60.0;
            inter.aim(&player, player.eye(), false);
            let target = inter.target;
            inter.tick(&mut player, &mut scene.meshes, PLACE, PLACE, false).unwrap();
            let held = |inter: &hzport::interact::Interact| inter.inv.selected().map(|s| inter.db.items[s.item as usize].id.clone());
            let source = target.map(|(_, before)| before).unwrap_or([0; 3]);
            let at = |player: &Player, p: [i32; 3]| describe(player, p);
            println!("bucket: aimed {target:?}; poured -> hand {:?}, {:?} = {}", held(&inter), source, at(&player, source));
            for _ in 0..20 {
                inter.tick(&mut player, &mut scene.meshes, 0, 0, false).unwrap();
            }
            let flowed = (-3..=3).flat_map(|dz| (-3..=3).map(move |dx| (dx, dz))).filter(|&(dx, dz)| player.state_name(player.world.block(source[0] + dx, source[1], source[2] + dz).0) == "minecraft:water").count();
            println!("bucket: after 20 ticks, {flowed} water blocks around the source");
            let cam = player.camera();
            scene.look_from(player.eye(), 40);
            r.render(&scene, &cam);
            r.present(&mut frame, 320, 240);
            png(&format!("{out}/b10-water.png"), &frame, 320, 240);
            for _ in 0..5 {
                inter.tick(&mut player, &mut scene.meshes, 0, 0, false).unwrap();
            }
            inter.aim(&player, player.eye(), false);
            inter.tick(&mut player, &mut scene.meshes, PLACE, PLACE, false).unwrap();
            println!("bucket: scooped -> hand {:?}, source now {}", held(&inter), at(&player, source));
        }
        // pistons: one facing up (placed looking down), stone on it, a
        // redstone block beside it; it pushes the stone up and stays extended
        {
            use horizon_core::geometry::{Direction, Vec3};
            let p = player.motion.position;
            let (x, z) = (p.x.floor() as i32 + 3, p.z.floor() as i32);
            let y = (-64..320).rev().find(|&y| player.world.block(x, y, z).0 != 0 && player.state_name(player.world.block(x, y, z).0) != "minecraft:water").unwrap();
            for dx in [0, 1] {
                for dy in 1..5 {
                    let _ = inter.models.set_block(&mut player.world, &mut scene.meshes, [x + dx, y + dy, z], 0);
                }
            }
            player.motion.pitch = 80.0;
            let who = player.who(false, false);
            let level = inter.level.as_mut().unwrap();
            let (mut ch, mut ev) = (Vec::new(), Vec::new());
            let top = |b: [i32; 3]| Vec3 { x: b[0] as f64 + 0.5, y: b[1] as f64 + 1.0, z: b[2] as f64 + 0.5 };
            let place = |level: &mut hzport::level::Level, world: &mut _, on: [i32; 3], item: &str, ch: &mut Vec<[i32; 3]>, ev: &mut Vec<_>| {
                level.use_or_place(world, &who, on, Direction::Up, top(on), Some(item), ch, ev).1.is_some()
            };
            let a = place(level, &mut player.world, [x, y, z], "minecraft:piston", &mut ch, &mut ev);
            let b = place(level, &mut player.world, [x, y + 1, z], "minecraft:stone", &mut ch, &mut ev);
            let c = place(level, &mut player.world, [x + 1, y, z], "minecraft:redstone_block", &mut ch, &mut ev);
            let show = |player: &Player| [1, 2, 3].map(|dy| describe(player, [x, y + dy, z]));
            println!("piston: placed {a} {b} {c}; at once {:?}", show(&player));
            // frames while it pushes, looking at it from the side
            let (yaw0, pitch0, pos0) = (player.motion.yaw, player.motion.pitch, player.motion.position);
            for dz in 1..6 {
                for dx in -1..3 {
                    for dy in 1..5 {
                        let _ = inter.models.set_block(&mut player.world, &mut scene.meshes, [x + dx, y + dy, z + dz], 0);
                    }
                }
            }
            player.motion.position = horizon_core::geometry::Vec3::new(f64::from(x) + 0.5, f64::from(y) + 1.0, f64::from(z) + 4.5);
            player.motion.yaw = 180.0;
            player.motion.pitch = 15.0;
            for t in 0..10 {
                inter.level.as_mut().unwrap().tick(&mut player.world, &[], &mut ch, &mut ev);
                if t < 3 {
                    let moving = inter.level.as_ref().unwrap().moving_pistons().len();
                    let cam = player.camera();
                    scene.look_from(player.eye(), 40);
                    r.render(&scene, &cam);
                    inter.draw_pistons(&player, &mut r, &scene.atlas, &cam, 0.5);
                    r.present(&mut frame, 320, 240);
                    png(&format!("{out}/b13-piston{t}.png"), &frame, 320, 240);
                    println!("piston: tick {t}: {moving} moving");
                }
            }
            player.motion.yaw = yaw0;
            player.motion.pitch = pitch0;
            player.motion.position = pos0;
            let level = inter.level.as_mut().unwrap();
            println!("piston: after 10 ticks {:?}", show(&player));
            // TNT: on the ground two blocks further, lit by a redstone block
            // beside it; it falls, swells, explodes
            let (tx, tz) = (x - 6, z);
            let ty = (-64..320).rev().find(|&y| player.world.block(tx, y, tz).0 != 0).unwrap();
            for (dx, dy) in [(0, 1), (0, 2), (1, 1), (1, 2)] {
                let _ = inter.models.set_block(&mut player.world, &mut scene.meshes, [tx + dx, ty + dy, tz], 0);
            }
            let stone = player.default_state("minecraft:stone").unwrap();
            let _ = inter.models.set_block(&mut player.world, &mut scene.meshes, [tx + 1, ty, tz], stone);
            let solid_around = |player: &Player| (-4..=4).flat_map(|dx| (-4..=1).flat_map(move |dy| (-4..=4).map(move |dz| (dx, dy, dz)))).filter(|&(dx, dy, dz)| player.world.block(tx + dx, ty + dy, tz + dz).0 != 0).count();
            let before = solid_around(&player);
            let level = inter.level.as_mut().unwrap();
            let mut ev = Vec::new();
            let a = place(level, &mut player.world, [tx, ty, tz], "minecraft:tnt", &mut ch, &mut ev);
            let b = place(level, &mut player.world, [tx + 1, ty, tz], "minecraft:redstone_block", &mut ch, &mut ev);
            println!(
                "tnt: beside it {}, under it {}; events {:?}",
                describe(&player, [tx + 1, ty + 1, tz]),
                describe(&player, [tx, ty, tz]),
                ev.iter().map(|e| format!("{e:?}").chars().take(40).collect::<String>()).collect::<Vec<_>>()
            );
            for e in ev {
                if let horizon_world::level::LevelEvent::PrimeTnt { pos, rot } = e {
                    inter.tnt.push(hzport::tnt::PrimedTnt::new([pos.x, pos.y, pos.z], rot, 80));
                }
            }
            println!("tnt: placed {a} {b}; primed {}, block now {}", inter.tnt.len(), describe(&player, [tx, ty + 1, tz]));
            let health = player.motion.health.health();
            // looking west, towards it
            player.motion.yaw = 90.0;
            player.motion.pitch = 0.0;
            let (mut swelled, mut lit) = (0, 0);
            for t in 0..90 {
                if let Some(p) = inter.tnt.first() {
                    let (_, scale, white) = p.look(0.5);
                    swelled += usize::from(scale > 1.0);
                    lit += usize::from(white);
                    if t == 70 {
                        let state = player.default_state("minecraft:tnt").unwrap();
                        let (c, s, _) = p.look(0.5);
                        let m = inter.models.entity_mesh(state, c, s, 240, false);
                        let e = player.eye();
                        println!("tnt: at {c:?} ({} quads), eye {e:?}, yaw {}", m.solid.len() / 4, player.motion.yaw);
                        let cam = player.camera();
                        scene.look_from(player.eye(), 40);
                        r.render(&scene, &cam);
                        inter.draw_tnt(&player, &mut r, &scene.atlas, &cam, 0.5);
                        r.present(&mut frame, 320, 240);
                        png(&format!("{out}/b11-tnt.png"), &frame, 320, 240);
                    }
                }
                let primed = inter.tnt.len();
                inter.tick(&mut player, &mut scene.meshes, 0, 0, false).unwrap();
                if primed > 0 && inter.tnt.is_empty() {
                    let cam = player.camera();
                    scene.look_from(player.eye(), 40);
                    r.render(&scene, &cam);
                    inter.draw_particles(&player, &mut r, &cam, &mut gui, player.eye(), 0.5);
                    r.present(&mut frame, 320, 240);
                    png(&format!("{out}/b17-blast.png"), &frame, 320, 240);
                    println!("particles: {} as it blows up", inter.particles.as_ref().map_or(0, |p| p.len()));
                }
            }
            let after = solid_around(&player);
            println!(
                "tnt: after 90 ticks {} primed left; {before} -> {after} blocks around; ticks swelled {swelled}, white {lit}; health {health} -> {}; dropped items {}",
                inter.tnt.len(),
                player.motion.health.health(),
                inter.drops.as_ref().map_or(0, |d| d.items.len())
            );
            let cam = player.camera();
            scene.look_from(player.eye(), 40);
            r.render(&scene, &cam);
            r.present(&mut frame, 320, 240);
            png(&format!("{out}/b12-crater.png"), &frame, 320, 240);
        }
        // the bow (survival): 4 arrows, drawn for 25 ticks, let go; the arrow
        // flies and sticks; walked into, it comes back
        {
            let bow = inter.db.item("minecraft:bow").unwrap();
            let arrow = inter.db.item("minecraft:arrow").unwrap();
            inter.inv.selected = 3;
            inter.inv.slots[3] = Some(hzport::items::Stack::new(bow, 1));
            inter.inv.slots[20] = Some(hzport::items::Stack::new(arrow, 4));
            let count = |inter: &hzport::interact::Interact| inter.inv.slots.iter().flatten().filter(|s| s.item == arrow).map(|s| u32::from(s.count)).sum::<u32>();
            player.motion.yaw = 30.0;
            player.motion.pitch = -10.0;
            inter.tick(&mut player, &mut scene.meshes, PLACE, PLACE, false).unwrap();
            for _ in 0..25 {
                inter.tick(&mut player, &mut scene.meshes, PLACE, 0, false).unwrap();
            }
            println!("bow: drawn {:?} ticks (pose {:?}), arrows {}", inter.drawing, inter.bow_pose(0.5), count(&inter));
            inter.tick(&mut player, &mut scene.meshes, 0, 0, false).unwrap();
            println!("bow: shot: {} arrows flying, {} left in the inventory", inter.arrows.len(), count(&inter));
            let mut hand = hzport::hand::FirstPerson::load(&paths.root).unwrap();
            let mut stuck_at = None;
            for t in 0..80 {
                if t == 3 {
                    let cam = player.camera();
                    scene.look_from(player.eye(), 40);
                    r.render(&scene, &cam);
                    inter.draw_arrows(&player, &mut hand, &mut r, &cam, &mut gui, 0.5);
                    r.present(&mut frame, 320, 240);
                    png(&format!("{out}/b14-arrow-flying.png"), &frame, 320, 240);
                }
                inter.tick(&mut player, &mut scene.meshes, 0, 0, false).unwrap();
                if stuck_at.is_none() && let Some(a) = inter.arrows.first() && a.stuck {
                    stuck_at = Some((t, a.position));
                }
            }
            println!("bow: stuck {stuck_at:?}");
            if let Some((_, p)) = stuck_at {
                // looking at it from 2 blocks off
                player.motion.position = horizon_core::geometry::Vec3::new(p.x - 2.0, p.y.floor(), p.z);
                let to = [p.x - player.eye()[0], p.y - player.eye()[1], p.z - player.eye()[2]];
                player.motion.yaw = (-to[0].atan2(to[2])).to_degrees() as f32;
                player.motion.pitch = (-to[1].atan2((to[0] * to[0] + to[2] * to[2]).sqrt())).to_degrees() as f32;
                let cam = player.camera();
                scene.look_from(player.eye(), 40);
                r.render(&scene, &cam);
                inter.draw_arrows(&player, &mut hand, &mut r, &cam, &mut gui, 0.5);
                r.present(&mut frame, 320, 240);
                png(&format!("{out}/b15-arrow-stuck.png"), &frame, 320, 240);
                // an arrow 2 blocks before the eyes, alone: what it draws
                let saved = std::mem::take(&mut inter.arrows);
                let e = player.eye();
                let look = player.look();
                let mut test = horizon_motion_core::projectiles::Projectile::new(
                    horizon_motion_core::projectiles::ProjectileKind::Arrow { base_damage: 2.0, critical: false, effect: None },
                    horizon_core::geometry::Vec3::new(e[0] + look[0] * 2.0, e[1] + look[1] * 2.0, e[2] + look[2] * 2.0),
                    None,
                );
                test.previous = test.position;
                test.yaw = player.motion.yaw + 90.0;
                inter.arrows.push(test);
                let cam = player.camera();
                r.render(&scene, &cam);
                let before = r.color_hash();
                inter.draw_arrows(&player, &mut hand, &mut r, &cam, &mut gui, 0.5);
                println!("bow: an arrow before the eyes changes the image: {}", before != r.color_hash());
                r.present(&mut frame, 320, 240);
                png(&format!("{out}/b16-arrow-near.png"), &frame, 320, 240);
                inter.arrows = saved;
                player.motion.position = horizon_core::geometry::Vec3::new(p.x, p.y.floor(), p.z);
                inter.tick(&mut player, &mut scene.meshes, 0, 0, false).unwrap();
                println!("bow: walked to it: {} arrows left in the world, {} in the inventory", inter.arrows.len(), count(&inter));
            }
        }
        // light after edits: a tunnel dug sideways from a hole in the ground
        // (under a roof: the sky's light comes in from the hole, one less a
        // block), seen from inside; then a torch at its end
        {
            let (x, z) = (scene.spawn[0] - 6, scene.spawn[2] - 6);
            let air = player.default_state("minecraft:air").unwrap();
            let h = (-64..320).rev().find(|&y| inter.models.flags.get(player.world.block(x, y, z).0 as usize).is_some_and(|f| f & hzport::blocks::OCCLUDES != 0)).unwrap();
            // parity: the section there remeshed block by block (lone-block
            // quads lit as Horizon's mesher lights them) against the mesh
            // Horizon made; each face's vertex colours by where it lies
            // ... and a section with natural water (below sea level, away from the bucket test)
            let water_at = (-40..40).flat_map(|dz| (-40..40).map(move |dx| (dx, dz))).find_map(|(dx, dz)| {
                let (wx, wz) = (scene.spawn[0] + dx, scene.spawn[2] + dz);
                if !player.world.loaded(wx, wz) {
                    return None;
                }
                (40..=62).rev().find(|&y| player.state_name(player.world.block(wx, y, wz).0) == "minecraft:water").map(|y| [wx, y, wz])
            });
            println!("light parity: water at {water_at:?}");
            let origins = [Some([x.div_euclid(16) * 16, h.div_euclid(16) * 16, z.div_euclid(16) * 16]), water_at.map(|w| w.map(|v| v.div_euclid(16) * 16))];
            for origin in origins.into_iter().flatten() {
                type Faces = std::collections::HashMap<([i32; 3], [i16; 3]), Vec<[u8; 3]>>;
                let held: std::collections::HashSet<(i32, i32)> = player.world.chunks.keys().copied().collect();
                let loaded = |x: i32, z: i32| held.contains(&(x >> 4, z >> 4));
                let faces = |meshes: &[hzport::scene::SectionMesh]| -> Faces {
                    let mut f: Faces = Faces::new();
                    for m in meshes.iter().filter(|m| m.origin == origin) {
                        for q in m.solid.chunks_exact(4).chain(m.translucent.chunks_exact(4)) {
                            let c = [0, 1, 2].map(|a| q.iter().map(|v| i32::from(v.p[a])).sum::<i32>());
                            // within two blocks of a chunk this test doesn't hold:
                            // Horizon meshed it with that chunk there
                            let (bx, bz) = (origin[0] + c[0].div_euclid(4096), origin[2] + c[2].div_euclid(4096));
                            if (-2..=2).any(|d: i32| !loaded(bx + d, bz) || !loaded(bx, bz + d) || !loaded(bx + d, bz + d) || !loaded(bx + d, bz - d)) {
                                continue;
                            }
                            for v in q {
                                f.entry((c, v.p)).or_default().push(v.rgb);
                            }
                        }
                    }
                    f.values_mut().for_each(|v| v.sort_unstable());
                    f
                };
                let before = faces(&scene.meshes);
                let all: Vec<[i32; 3]> = (0..4096).map(|i| [origin[0] + (i & 15), origin[1] + (i >> 8), origin[2] + (i >> 4 & 15)]).collect();
                let t = Instant::now();
                inter.models.remesh(&mut player.world, &mut scene.meshes, &all);
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                let after = faces(&scene.meshes);
                let (mut same, mut off, mut worst, mut missing) = (0, 0, 0i32, 0);
                let debug = std::env::var_os("HZ_PARITY").is_some();
                let at = |c: &[i32; 3]| {
                    let p = [0, 1, 2].map(|a| origin[a] as f64 + c[a] as f64 / 4096.0);
                    let b = |d: [f64; 3]| {
                        let q = [0, 1, 2].map(|a| (p[a] + d[a]).floor() as i32);
                        player.state_name(player.world.block(q[0], q[1], q[2]).0).trim_start_matches("minecraft:").to_string()
                    };
                    format!("{:.2?} {}/{}/{}", p, b([0.0; 3]), b([-0.01, -0.01, -0.01]), b([0.01, 0.01, 0.01]))
                };
                let mut shown = 0;
                for (k, a) in &before {
                    match after.get(k) {
                        Some(b) if b.len() == a.len() => {
                            for (p, q) in a.iter().zip(b) {
                                let d = (0..3).map(|i| (i32::from(p[i]) - i32::from(q[i])).abs()).max().unwrap();
                                if d <= 1 {
                                    same += 1;
                                } else {
                                    off += 1;
                                    let name = at(&k.0);
                                    let tinted = ["leaves", "grass", "litter", "vine", "fern"].iter().any(|t| name.contains(t));
                                    if debug && shown < 25 && !tinted {
                                        shown += 1;
                                        println!("light parity off: {} vertex {:?}: horizon {a:?} remesh {b:?}", at(&k.0), k.1);
                                    }
                                }
                                worst = worst.max(d);
                            }
                        }
                        _ => {
                            missing += 1;
                            if debug && shown < 40 {
                                shown += 1;
                                println!("light parity missing: {}", at(&k.0));
                            }
                        }
                    }
                }
                if debug {
                    let mut only: Vec<_> = after.iter().filter(|(k, _)| !before.contains_key(k)).collect();
                    only.sort_by_key(|(k, _)| *k);
                    for (k, v) in only.iter().filter(|(k, _)| !at(&k.0).contains("vine")).take(12) {
                        println!("light parity only remesh: {} vertex {:?} {v:?}", at(&k.0), k.1);
                    }
                    let mut miss: Vec<_> = before.iter().filter(|(k, _)| !after.contains_key(k)).collect();
                    miss.sort_by_key(|(k, _)| *k);
                    for (k, v) in miss.iter().filter(|(k, _)| !at(&k.0).contains("vine")).take(12) {
                        println!("light parity only horizon: {} vertex {:?} {v:?}", at(&k.0), k.1);
                    }
                }
                println!("light parity: section {origin:?} remeshed in {ms:.0} ms; vertices within 1: {same}, further off: {off} (worst {worst}); faces only in Horizon's: {missing}, only in the remesh: {}", after.keys().filter(|k| !before.contains_key(k)).count());
            }
            let mut dig = vec![[x, h, z], [x, h - 1, z], [x, h - 2, z]];
            for k in 1..=5 {
                dig.extend([[x, h - 1, z + k], [x, h - 2, z + k]]);
            }
            let t = Instant::now();
            for &p in &dig {
                inter.models.set_block(&mut player.world, &mut scene.meshes, p, air).unwrap();
            }
            let ms = t.elapsed().as_secs_f64() * 1000.0 / dig.len() as f64;
            let row = |player: &Player, y: i32| (0..=5).map(|k| format!("{:02x}", player.world.light(x, y, z + k))).collect::<Vec<_>>().join(" ");
            println!("light: tunnel at {x} {h} {z}: {ms:.1} ms an edit; sky<<4|block along it: {}", row(&player, h - 1));
            let torch = player.default_state("minecraft:torch").unwrap();
            let t = Instant::now();
            inter.models.set_block(&mut player.world, &mut scene.meshes, [x, h - 2, z + 5], torch).unwrap();
            println!("light: torch placed in {:.1} ms; along the tunnel now: {}", t.elapsed().as_secs_f64() * 1000.0, row(&player, h - 1));
            let saved = (player.motion.position, player.motion.yaw, player.motion.pitch);
            player.motion.position = horizon_core::geometry::Vec3::new(x as f64 + 0.5, (h - 2) as f64, z as f64 + 0.5);
            player.motion.yaw = 0.0;
            player.motion.pitch = 10.0;
            let cam = player.camera();
            scene.look_from(player.eye(), 40);
            r.render(&scene, &cam);
            r.present(&mut frame, 320, 240);
            png(&format!("{out}/l1-tunnel-torch.png"), &frame, 320, 240);
            inter.models.set_block(&mut player.world, &mut scene.meshes, [x, h - 2, z + 5], air).unwrap();
            println!("light: torch gone: {}", row(&player, h - 1));
            let cam = player.camera();
            r.render(&scene, &cam);
            r.present(&mut frame, 320, 240);
            png(&format!("{out}/l0-tunnel.png"), &frame, 320, 240);
            // looking back up at the hole
            player.motion.yaw = 180.0;
            player.motion.pitch = -40.0;
            let cam = player.camera();
            r.render(&scene, &cam);
            r.present(&mut frame, 320, 240);
            png(&format!("{out}/l2-hole.png"), &frame, 320, 240);
            (player.motion.position, player.motion.yaw, player.motion.pitch) = saved;
        }
        // blocks' ambient effects: a torch, a lit campfire, a lit furnace and
        // lava in a row before the player, two seconds of ticks, then a frame
        {
            player.motion.position = horizon_core::geometry::Vec3::new(scene.spawn[0] as f64 + 0.5, scene.spawn[1] as f64, scene.spawn[2] as f64 + 0.5);
            let p = player.motion.position;
            let (x, y, z) = (p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32);
            println!("ambient: row at {x} {y} {}", z + 3);
            let place =|inter: &mut hzport::interact::Interact, player: &mut Player, meshes: &mut Vec<_>, at: [i32; 3], name: &str, props: &[(&str, &str)]| {
                let mut s = player.default_state(name).unwrap();
                for (k, v) in props {
                    s = player.state_with(s, k, v).unwrap_or(s);
                }
                if let Err(e) = inter.models.set_block(&mut player.world, meshes, at, s) { println!("ambient: {name} at {at:?}: {e}"); }
            };
            for dx in -2..=2 {
                for dy in 0..3 {
                    place(&mut inter, &mut player, &mut scene.meshes, [x + dx, y + dy, z + 3], "minecraft:air", &[]);
                }
                place(&mut inter, &mut player, &mut scene.meshes, [x + dx, y - 1, z + 3], "minecraft:stone", &[]);
            }
            place(&mut inter, &mut player, &mut scene.meshes, [x - 2, y, z + 3], "minecraft:torch", &[]);
            place(&mut inter, &mut player, &mut scene.meshes, [x - 1, y, z + 3], "minecraft:campfire", &[("lit", "true")]);
            place(&mut inter, &mut player, &mut scene.meshes, [x + 1, y, z + 3], "minecraft:furnace", &[("lit", "true"), ("facing", "north")]);
            place(&mut inter, &mut player, &mut scene.meshes, [x + 2, y - 1, z + 3], "minecraft:lava", &[]);
            let before = inter.particles.as_ref().map_or(0, |q| q.len());
            let t = Instant::now();
            for _ in 0..40 {
                inter.tick(&mut player, &mut scene.meshes, 0, 0, false).unwrap();
            }
            let ms = t.elapsed().as_secs_f64() * 1000.0 / 40.0;
            println!("ambient: {} particles before, {} after 40 ticks ({ms:.2} ms a tick with everything)", before, inter.particles.as_ref().map_or(0, |q| q.len()));
            let saved = (player.motion.yaw, player.motion.pitch);
            player.motion.yaw = 0.0;
            player.motion.pitch = 15.0;
            let cam = player.camera();
            scene.look_from(player.eye(), 40);
            r.render(&scene, &cam);
            inter.draw_particles(&player, &mut r, &cam, &mut gui, player.eye(), 0.5);
            r.present(&mut frame, 320, 240);
            png(&format!("{out}/a0-ambient.png"), &frame, 320, 240);
            (player.motion.yaw, player.motion.pitch) = saved;
        }
        // fishing: on a stone block by the lake, a rod cast at the water, the
        // bobber and line drawn, then reeled in at each bite
        // a pond dug by the spawn: 7 x 7, 3 deep, water sources; the player
        // on a stone block at its east edge, facing it
        {
            use hzport::keys::PLACE;
            inter.fishing = hzport::fishing::Fishing::new(&paths.root);
            inter.fishing.biome_names = scene.biome_names();
            let (sx, sz) = (scene.spawn[0] + 2, scene.spawn[2] + 2);
            let h = (-64..320).rev().find(|&y| inter.models.flags.get(player.world.block(sx, y, sz).0 as usize).is_some_and(|f| f & hzport::blocks::OCCLUDES != 0)).unwrap();
            let stone = player.default_state("minecraft:stone").unwrap();
            let air = player.default_state("minecraft:air").unwrap();
            let water = player.default_state("minecraft:water").unwrap();
            for x in sx - 8..=sx {
                for z in sz - 4..=sz + 4 {
                    for y in h - 3..=h + 4 {
                        let pond = x < sx && x > sx - 8 && (z - sz).abs() <= 3 && y > h - 3 && y <= h;
                        let state = if pond { water } else if y <= h { stone } else { air };
                        inter.models.set_block(&mut player.world, &mut scene.meshes, [x, y, z], state).unwrap();
                    }
                }
            }
            for _ in 0..10 {
                inter.tick(&mut player, &mut scene.meshes, 0, 0, false).unwrap();
            }
            println!("fishing: pond at {} {h} {sz}", sx - 4);
            player.motion.position = horizon_core::geometry::Vec3::new(sx as f64 + 0.5, h as f64 + 1.0, sz as f64 + 0.5);
            player.motion.velocity = horizon_core::geometry::Vec3::ZERO;
            // facing west, down at the water
            player.motion.yaw = 90.0;
            player.motion.pitch = 35.0;
            println!("fishing: heap before casting {}", mib(CUR.load(SeqCst)));
            PEAK.store(CUR.load(SeqCst), SeqCst);
            let rod = inter.db.item("minecraft:fishing_rod").unwrap();
            inter.inv.selected = 4;
            inter.inv.slots[4] = Some(hzport::items::Stack::new(rod, 1));
            let before = inter.drops.as_ref().map_or(0, |d| d.items.len());
            let (mut catches, mut casts, mut drawn) = (0, 0, false);
            for t in 0..6000 {
                let press = if inter.fishing.hook.is_none() || inter.fishing.status().is_some_and(|s| s.0) { PLACE } else { 0 };
                if press != 0 {
                    if inter.fishing.hook.is_some() {
                        catches += 1;
                        println!("fishing: tick {t}: bite, reeled in");
                    } else {
                        casts += 1;
                    }
                }
                let last = inter.fishing.status();
                let pos = inter.fishing.hook.as_ref().map(|h| h.position);
                inter.tick(&mut player, &mut scene.meshes, press, press, false).unwrap();
                if press == 0 && inter.fishing.hook.is_none() && casts < 4 {
                    println!("fishing: tick {t}: hook gone; was {last:?} at {pos:?}, player at {:?}, held {:?}", player.motion.position, inter.inv.selected());
                }
                if !drawn && t > 40 && inter.fishing.hook.is_some() {
                    drawn = true;
                    println!("fishing: heap with the loot read {} (peak {})", mib(CUR.load(SeqCst)), mib(PEAK.load(SeqCst)));
                    println!("fishing: hook {:?}", inter.fishing.status());
                    let cam = player.camera();
                    scene.look_from(player.eye(), 40);
                    r.render(&scene, &cam);
                    inter.draw_fishing(&mut r, &cam, &mut gui, 0.0);
                    inter.draw_particles(&player, &mut r, &cam, &mut gui, player.eye(), 0.0);
                    r.present(&mut frame, 320, 240);
                    let rodp = hzport::fishing::Fishing::rod_hand_position(player.eye(), player.motion.yaw, player.motion.pitch, 70.0, 320.0 / 240.0, 0.0);
                    r.lines(&cam, &inter.fishing.line(0.0, rodp), &mut frame);
                    png(&format!("{out}/f0-fishing.png"), &frame, 320, 240);
                }
                if catches >= 3 {
                    break;
                }
            }
            for _ in 0..30 {
                inter.tick(&mut player, &mut scene.meshes, 0, 0, false).unwrap();
            }
            let got: Vec<String> = inter.inv.slots.iter().flatten().map(|s| {
                let st = inter.db.stack(*s);
                format!("{} x{} dmg {} {:?}", st.item, st.count, st.damage, st.extra.as_ref().map(|e| (e.enchantments.len(), e.stored_enchantments.len(), e.potion.clone())))
            }).collect();
            println!("fishing: {casts} casts, {catches} catches; dropped items {} -> {}; inventory {got:?}", before, inter.drops.as_ref().map_or(0, |d| d.items.len()));
        }
        // potions: the creative tabs' potions; a potion of swiftness drunk
        // (32 ticks of the use key), splash potions of harming and healing
        // thrown at the feet, a lingering potion of poison's cloud; the HUD
        {
            use hzport::keys::PLACE;
            use horizon_motion_core::items::ItemStack;
            let potions: Vec<String> = inter.db.tabs.iter().flat_map(|t| t.items.iter()).filter_map(|s| inter.db.stack(*s).potion().map(|p| format!("{}#{p}", inter.db.items[s.item as usize].id))).collect();
            println!("potions: {} creative entries with a potion, e.g. {:?}", potions.len(), &potions[..potions.len().min(4)]);
            player.set_creative(false);
            let mut give = |inter: &mut hzport::interact::Interact, item: &str, potion: &str| {
                let stack = inter.db.from_stack(&ItemStack::new(item, 1).with_potion(potion)).unwrap();
                inter.inv.selected = 6;
                inter.inv.slots[6] = Some(stack);
            };
            let speed0 = player.motion.attribute("minecraft:movement_speed").unwrap_or(0.0);
            give(&mut inter, "minecraft:potion", "minecraft:swiftness");
            player.motion.pitch = 0.0;
            for t in 0..34 {
                inter.tick(&mut player, &mut scene.meshes, PLACE, if t == 0 { PLACE } else { 0 }, false).unwrap();
            }
            let held = inter.inv.slots[6].map(|s| inter.db.items[s.item as usize].id.clone());
            println!("potions: drank swiftness: effects {:?}; movement speed {speed0:.3} -> {:.3}; slot now {held:?}", inter.potions.effects.list.iter().map(|e| (e.id, e.duration, e.amplifier)).collect::<Vec<_>>(), player.motion.attribute("minecraft:movement_speed").unwrap_or(0.0));
            // splash: thrown straight down
            player.motion.pitch = 90.0;
            let h0 = player.motion.health.health();
            give(&mut inter, "minecraft:splash_potion", "minecraft:harming");
            inter.tick(&mut player, &mut scene.meshes, PLACE, PLACE, false).unwrap();
            let thrown = inter.potions.thrown.len();
            for _ in 0..20 {
                inter.tick(&mut player, &mut scene.meshes, 0, 0, false).unwrap();
            }
            let h1 = player.motion.health.health();
            let parts = inter.particles.as_ref().map_or(0, |q| q.len());
            give(&mut inter, "minecraft:splash_potion", "minecraft:healing");
            inter.tick(&mut player, &mut scene.meshes, PLACE, PLACE, false).unwrap();
            for _ in 0..20 {
                inter.tick(&mut player, &mut scene.meshes, 0, 0, false).unwrap();
            }
            println!("potions: splash harming thrown ({thrown} in flight): health {h0} -> {h1}, {parts} particles; then healing: {}", player.motion.health.health());
            // lingering poison: the cloud at the feet
            give(&mut inter, "minecraft:lingering_potion", "minecraft:poison");
            inter.tick(&mut player, &mut scene.meshes, PLACE, PLACE, false).unwrap();
            for _ in 0..40 {
                inter.tick(&mut player, &mut scene.meshes, 0, 0, false).unwrap();
            }
            println!("potions: lingering poison: effects {:?}, health {}", inter.potions.effects.list.iter().map(|e| (e.id, e.duration, e.amplifier)).collect::<Vec<_>>(), player.motion.health.health());
            player.motion.pitch = 60.0;
            let cam = player.camera();
            scene.look_from(player.eye(), 40);
            r.render(&scene, &cam);
            inter.draw_particles(&player, &mut r, &cam, &mut gui, player.eye(), 0.5);
            r.present(&mut frame, 320, 240);
            hud.effects = inter.potions.icons();
            hud.creative = false;
            let batch = hud.batch(&gui, &mut player, 0, false);
            gui.draw(&batch, &mut frame);
            png(&format!("{out}/p0-potions.png"), &frame, 320, 240);
            // a creative inventory page with potions
            player.motion.pitch = 10.0;
        }
        // the first-person hand: the bare arm, then held items, one mid-swing
        match hzport::hand::FirstPerson::load(&paths.root) {
            Ok(mut h) => {
                player.motion.pitch = 10.0;
                for (name, item, swing) in [
                    ("h0-arm", None, false),
                    ("h1-grass", Some("minecraft:grass_block"), false),
                    ("h2-torch", Some("minecraft:torch"), false),
                    ("h3-sword", Some("minecraft:diamond_sword"), false),
                    ("h4-sword-swing", Some("minecraft:diamond_sword"), true),
                ] {
                    // settle the equip animation, then swing if asked
                    for _ in 0..10 {
                        h.tick(item, 10.0, 0.0);
                    }
                    let mut partial = 0.0;
                    if swing {
                        h.swing();
                        for _ in 0..3 {
                            h.tick(item, 10.0, 0.0);
                        }
                        partial = 1.0;
                    }
                    let cam = player.camera();
                    scene.look_from(player.eye(), 40);
                    r.render(&scene, &cam);
                    r.present(&mut frame, 320, 240);
                    let t = Instant::now();
                    let px = h.draw(&mut frame, 320, 240, &mut gui, item, 0xF0, partial, glam::Mat4::IDENTITY, 10.0, 0.0, None);
                    let ms = t.elapsed().as_secs_f64() * 1000.0;
                    println!("{name}: {px} hand pixels");
                    let batch = hud.batch(&gui, &mut player, 0, false);
                    gui.draw(&batch, &mut frame);
                    png(&format!("{out}/{name}.png"), &frame, 320, 240);
                    println!("{name}: hand drawn in {ms:.2} ms");
                }
                // walking with a sword: the view bob (camera and hand) at
                // two points of the step, and a pickaxe thrown with Q
                use hzport::keys::FORWARD;
                let item = Some("minecraft:diamond_sword");
                // back at the spawn, facing open ground
                player.motion.position = horizon_core::geometry::Vec3::new(scene.spawn[0] as f64 + 0.5, scene.spawn[1] as f64, scene.spawn[2] as f64 + 0.5);
                player.motion.yaw = 180.0;
                player.motion.pitch = 10.0;
                for t in 0..14 {
                    player.tick(keys_from(FORWARD)).unwrap();
                    h.tick(item, player.motion.pitch, player.motion.yaw);
                    if t == 9 || t == 13 {
                        let bob = player.bob(0.5);
                        let cam = player.camera_bobbed(player.motion.position, bob);
                        println!("walk{t}: at {:?} velocity {:?}, avatar {:?}, bob {:?}, camera pitch {} roll {}", player.motion.position, player.motion.velocity, (player.avatar.walk_dist, player.avatar.bob), bob.w_axis, cam.pitch, cam.roll);
                        scene.look_from(player.eye(), 40);
                        r.render(&scene, &cam);
                        r.present(&mut frame, 320, 240);
                        h.draw(&mut frame, 320, 240, &mut gui, item, 0xF0, 0.5, bob, player.motion.pitch, player.motion.yaw, None);
                        png(&format!("{out}/h5-walk{t}.png"), &frame, 320, 240);
                    }
                }
                if let Some(d) = inter.drops.as_mut() {
                    let before = d.items.len();
                    d.throw(player.eye(), player.motion.yaw, player.motion.pitch, horizon_motion_core::items::ItemStack::new("minecraft:diamond_pickaxe", 1));
                    let i = d.items.last().unwrap();
                    println!("q-drop: {} -> {} items, thrown at {:?} moving {:?}, pickup delay {}", before, d.items.len(), i.position, i.velocity, i.pickup_delay);
                }
            }
            Err(e) => println!("hand: {e}"),
        }
        // a long survival session (HZ_SOAK ticks): walking in circles, jumping,
        // breaking and placing, a frame with the HUD every tick; the heap and
        // everything that can grow, every minute of game time
        if let Some(ticks) = std::env::var("HZ_SOAK").ok().and_then(|s| s.parse::<u32>().ok()) {
            use hzport::keys::{FORWARD, RISE, TURN_LEFT};
            player.set_creative(false);
            hud.creative = false;
            let grass = inter.db.item("minecraft:dirt").unwrap();
            for t in 0..ticks {
                let mut input = FORWARD;
                if t % 7 < 3 {
                    input |= TURN_LEFT;
                }
                if t % 50 == 0 {
                    input |= RISE;
                }
                // break for a while, then place
                let phase = t % 200;
                let act = if phase < 120 { BREAK } else if phase % 10 == 0 { PLACE } else { 0 };
                player.motion.pitch = 35.0;
                inter.inv.slots[0] = Some(hzport::items::Stack::new(grass, 64));
                inter.inv.selected = 0;
                let skip = std::env::var("HZ_SOAK_SKIP").unwrap_or_default();
                if !skip.contains("player") {
                    player.tick(keys_from(input)).unwrap();
                }
                if !skip.contains("inter") {
                    inter.aim(&player, player.eye(), false);
                    inter.tick(&mut player, &mut scene.meshes, act, if phase == 0 || phase % 10 == 0 { act } else { 0 }, false).unwrap();
                }
                let cam = player.camera();
                if !skip.contains("render") {
                    scene.look_from(player.eye(), 40);
                    r.render(&scene, &cam);
                    if let Some(d) = inter.drops.as_mut() {
                        d.draw(&mut r, &cam, &mut gui, 0.5);
                    }
                    r.present(&mut frame, 320, 240);
                }
                if !skip.contains("hud") {
                    let batch = hud.batch(&gui, &mut player, i64::from(t) * 50, false);
                    gui.draw(&batch, &mut frame);
                }
                if t % 1200 == 0 || t + 1 == ticks {
                    let quads: usize = scene.meshes.iter().map(|m| (m.solid.len() + m.translucent.len()) / 4).sum();
                    let w = &player.world;
                    println!(
                        "soak {:>3} min: heap {} (peak {}), light_edits {}, dirty_sections {}, dirty_light {}, modified {}, watched {}, edits {}, drops {}, quads {}, sections {}",
                        t / 1200,
                        mib(CUR.load(SeqCst)),
                        mib(PEAK.swap(CUR.load(SeqCst), SeqCst)),
                        w.light_edits.len(),
                        w.dirty_sections.len(),
                        w.dirty_light.len(),
                        w.modified.len(),
                        w.watched_writes.len(),
                        inter.edits.0.len(),
                        inter.drops.as_ref().map_or(0, |d| d.items.len()),
                        quads,
                        scene.meshes.len(),
                    );
                }
            }
            png(&format!("{out}/soak.png"), &frame, 320, 240);
        }
        hud.creative = false;

        // the container screens, driven by keys as on the calculator
        hzport::lang_files::load(&paths.root);
        use hzport::container::{Container, Kind};
        use hzport::menu::Nav;
        let mut inv = hzport::items::Inventory::default();
        let log = inter.db.item("minecraft:oak_log").unwrap();
        let planks_item = inter.db.item("minecraft:oak_planks").unwrap();
        inv.add(&inter.db, hzport::items::Stack::new(log, 5));
        inv.add(&inter.db, hzport::items::Stack::new(planks_item, 12));
        let key = |f: &dyn Fn(&mut Nav)| {
            let mut n = Nav::default();
            f(&mut n);
            n
        };
        let mut shot = |c: &Container, inv: &hzport::items::Inventory, name: &str, frame: &mut Vec<u16>, r: &mut Raster, player: &mut Player, hud: &mut Hud| {
            scene.look_from(player.eye(), 40);
            r.render(&scene, &player.camera());
            r.present(frame, 320, 240);
            let mut batch = hud.batch(&gui, player, 0, true);
            c.draw(&gui, &mut batch, inv, &inter.db);
            gui.draw(&batch, frame);
            // (no picture for the heap measurement: the PNG's buffers would count)
            if name != "c4-paging" {
                png(&format!("{out}/{name}.png"), frame, 320, 240);
            }
        };
        // inventory: take the logs from the first inventory slot to the 2x2 grid
        let mut c = Container::open(Kind::Inventory, &inter.db);
        let mut moves: Vec<Nav> = Vec::new();
        // focus starts at the result; down/left to the grid, then the hotbar
        for _ in 0..6 {
            moves.push(key(&|n| n.down = true));
        }
        for _ in 0..8 {
            moves.push(key(&|n| n.left = true));
        }
        moves.push(key(&|n| n.select = true)); // pick up the hotbar's first stack (logs)
        for _ in 0..6 {
            moves.push(key(&|n| n.up = true));
        }
        moves.push(key(&|n| n.text = vec!['\u{8}'])); // right click: one log into the grid
        for m in &moves {
            c.input(m, &mut inv, &inter.db);
        }
        shot(&c, &inv, "c0-inventory", &mut frame, &mut r, &mut player, &mut hud);
        println!("c0: grid gives {:?}", inter.db.craft(&[inv.slots[0].map(|_| hzport::items::Stack::new(log, 1)), None, None, None], 2).map(|s| (&inter.db.items[s.item as usize].id, s.count)));
        // crafting table: planks in a column of two make sticks
        let mut c = Container::open(Kind::Crafting, &inter.db);
        shot(&c, &inv, "c1-crafting", &mut frame, &mut r, &mut player, &mut hud);
        let grid = [Some(hzport::items::Stack::new(planks_item, 1)), None, None, Some(hzport::items::Stack::new(planks_item, 1)), None, None, None, None, None];
        println!("c1: planks over planks give {:?}", inter.db.craft(&grid, 3).map(|s| (&inter.db.items[s.item as usize].id, s.count)));
        let table = [planks_item, planks_item, 0xFFFF, planks_item, planks_item].map(|i| (i != 0xFFFF).then_some(hzport::items::Stack::new(i, 1)));
        let table = [table[0], table[1], None, table[3], table[4], None, None, None, None];
        println!("c1: 2x2 planks give {:?}", inter.db.craft(&table, 3).map(|s| (&inter.db.items[s.item as usize].id, s.count)));
        c.input(&key(&|n| n.back = true), &mut inv, &inter.db);
        let mut c = Container::open(Kind::Creative, &inter.db);
        println!("c2: open {:?}", c.state());
        for (what, m) in [("tab", key(&|n| n.tab = true)), ("down", key(&|n| n.down = true)), ("enter", key(&|n| n.select = true)), ("e", key(&|n| n.text = vec!['e']))] {
            let open = c.input(&m, &mut inv, &inter.db);
            println!("c2: after {what}: {:?}, open {open}", c.state());
        }
        shot(&c, &inv, "c2-creative", &mut frame, &mut r, &mut player, &mut hud);
        // a tab's tooltip (the nine-sliced tooltip background, wider than its sprite's centre)
        let mut c = Container::open(Kind::Creative, &inter.db);
        for _ in 0..8 {
            c.input(&key(&|n| n.up = true), &mut inv, &inter.db);
        }
        for _ in 0..12 {
            c.input(&key(&|n| n.right = true), &mut inv, &inter.db);
        }
        println!("c3: {:?}", c.state());
        shot(&c, &inv, "c3-tab-tooltip", &mut frame, &mut r, &mut player, &mut hud);
        // every tab paged through, three times over: what the heap does
        let mut c = Container::open(Kind::Creative, &inter.db);
        let h0 = CUR.load(SeqCst);
        for round in 0..3 {
            PEAK.store(CUR.load(SeqCst), SeqCst);
            for _ in 0..14 {
                c.input(&key(&|n| n.text = vec!['3']), &mut inv, &inter.db);
                for _ in 0..3 {
                    c.input(&key(&|n| n.down = true), &mut inv, &inter.db);
                    shot(&c, &inv, "c4-paging", &mut frame, &mut r, &mut player, &mut hud);
                }
            }
            println!("c4: round {round}: heap {} KB above the first open, peak {} KB", (CUR.load(SeqCst) as i64 - h0 as i64) >> 10, (PEAK.load(SeqCst) as i64 - h0 as i64) >> 10);
        }
    }

    // Horizon's menus: title over the panorama, Options, the pause menu over the game
    use hzport::menu::{Menu, Screen, Settings};
    hzport::lang_files::load(&paths.root);
    let mut menu = Menu::new(&paths.root);
    let settings = Settings::default();
    // a save for Select World to list
    for (name, mode) in [("New World", hzport::worlds::GameMode::Survival), ("Creative Test", hzport::worlds::GameMode::Creative)] {
        let dir = hzport::worlds::saves(&paths.root).join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let level = hzport::worlds::Level { name: name.into(), mode, last_played: hzport::worlds::now_ms(), ..Default::default() };
        level.save(&dir).unwrap();
        assert_eq!(hzport::worlds::Level::load(&dir).unwrap().name, name);
    }
    let pano = hzport::panorama::Panorama::load(&paths.root).unwrap();
    for (name, screen) in [
        ("m0-title", Screen::Title),
        ("m1-options", Screen::Options(false)),
        ("m2-pause", Screen::Pause),
        ("m3-select", Screen::SelectWorld),
        ("m4-create", Screen::CreateWorld),
        ("m5-edit", Screen::SelectWorld),
        ("m6-multiplayer", Screen::Info(0)),
        ("m7-worldoptions", Screen::WorldOptions),
        ("m8-credits", Screen::Info(10)),
        ("m9-controls", Screen::Controls(false)),
        ("m10-gamerules", Screen::GameRules(false)),
        ("m11-stats", Screen::Stats),
        ("m12-stats-items", Screen::Stats),
        ("m13-stats-mobs", Screen::Stats),
        ("m14-video", Screen::Video(false)),
    ] {
        if name == "m11-stats" {
            let st = &mut menu.stat_values;
            st.custom("play_time", 20 * 60 * 47);
            st.custom("walk_one_cm", 123_456);
            st.custom("jump", 312);
            st.custom("deaths", 3);
            st.custom("mob_kills", 18);
            st.custom("damage_taken", 875);
            st.add("mined", "minecraft:stone", 1204);
            st.add("mined", "minecraft:oak_log", 64);
            st.add("picked_up", "minecraft:cobblestone", 1180);
            st.add("crafted", "minecraft:crafting_table", 2);
            st.add("used", "minecraft:torch", 40);
            st.add("broken", "minecraft:wooden_pickaxe", 1);
            st.add("dropped", "minecraft:dirt", 12);
            st.add("killed", "minecraft:zombie", 14);
            st.add("killed", "minecraft:skeleton", 4);
            st.add("killed_by", "minecraft:creeper", 2);
        }
        let t = Instant::now();
        menu.open(screen);
        if name == "m5-edit" {
            menu.open(Screen::EditWorld);
        }
        if let Some(t) = [("m12-stats-items", 1), ("m13-stats-mobs", 2)].iter().find(|(n, _)| *n == name).map(|x| x.1) {
            menu.set_stat_tab(t);
        }
        if screen == Screen::Pause {
            scene.look_from(player.eye(), 40);
            r.render(&scene, &player.camera());
            r.present(&mut frame, 320, 240);
        } else {
            pano.draw(&mut frame);
        }
        let mut batch = if screen == Screen::Pause { hud.batch(&gui, &mut player, 0, true) } else { gui.batch() };
        menu.draw(&gui, &mut batch, &settings);
        gui.draw(&batch, &mut frame);
        println!("{name}: {} vertices, {:.1} ms", batch.vertices.len(), t.elapsed().as_secs_f64() * 1000.0);
        png(&format!("{out}/{name}.png"), &frame, 320, 240);
    }
}

use hzport::gui::Gui;
use hzport::hud::Hud;
use hzport::player::{Player, keys_from, look_from};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

/// Counts the heap, to see what the calculator will need.
struct Count;
static CUR: AtomicUsize = AtomicUsize::new(0);
/// log big allocations (HZ_BIG, after the world is built)
static BIG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static BIG_BT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PEAK: AtomicUsize = AtomicUsize::new(0);
/// the smallest block HZ_BIG logs (HZ_BIG_MIN, bytes; 256 KB by default)
static BIG_MIN: AtomicUsize = AtomicUsize::new(256 << 10);
/// live blocks now and at most (what tracking every block would cost)
static LIVE: AtomicUsize = AtomicUsize::new(0);
static LIVE_PEAK: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if BIG.load(SeqCst) && l.size() >= BIG_MIN.load(SeqCst) {
            // a big single block (what a fragmented calculator heap can't give): its size
            let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("BIG alloc {} bytes\n", l.size()).as_bytes());
            // HZ_BIG=bt: where from (the port's and Horizon's frames)
            if BIG_BT.load(SeqCst) && !IN_TRACK.with(|t| t.replace(true)) {
                let bt = std::backtrace::Backtrace::force_capture().to_string();
                let frames: Vec<&str> = bt.lines().filter(|l| (l.contains("horizon") || l.contains("hzport")) && !l.contains("at /")).take(6).map(str::trim).collect();
                let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("  from {}\n", frames.join(" <- ")).as_bytes());
                IN_TRACK.with(|t| t.set(false));
            }
        }
        if !p.is_null() && TRACK.load(SeqCst) {
            track(p as usize, l.size(), true);
        }
        if !p.is_null() {
            let now = CUR.fetch_add(l.size(), SeqCst) + l.size();
            PEAK.fetch_max(now, SeqCst);
            let live = LIVE.fetch_add(1, SeqCst) + 1;
            LIVE_PEAK.fetch_max(live, SeqCst);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        if TRACK.load(SeqCst) {
            track(p as usize, l.size(), false);
        }
        unsafe { System.dealloc(p, l) };
        CUR.fetch_sub(l.size(), SeqCst);
        LIVE.fetch_sub(1, SeqCst);
    }
}
#[global_allocator]
static ALLOC: Count = Count;

/// HZ_WORLDS' leak finder: every live block (address -> size and, for big
/// ones, who allocated it), while TRACK is on.
static TRACK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static LIVE_MAP: std::sync::Mutex<Option<std::collections::HashMap<usize, (usize, Option<String>)>>> = std::sync::Mutex::new(None);
thread_local!(static IN_TRACK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
static TRACK_CALLS: AtomicUsize = AtomicUsize::new(0);
static TRACK_ADDS: AtomicUsize = AtomicUsize::new(0);
fn track(p: usize, size: usize, add: bool) {
    TRACK_CALLS.fetch_add(1, SeqCst);
    // the map's own allocations are not tracked
    if IN_TRACK.with(|t| t.replace(true)) {
        return;
    }
    if let Ok(mut m) = LIVE_MAP.lock() {
        let m = m.get_or_insert_with(Default::default);
        if add {
            let who = (size >= 16 << 10).then(|| {
                let bt = std::backtrace::Backtrace::force_capture().to_string();
                // the frames in Horizon's and the port's own code
                bt.lines()
                    .filter(|l| l.contains("horizon") || l.contains("hzport"))
                    .filter(|l| !l.contains("at /") && !l.contains("alloc::"))
                    .take(4)
                    .map(str::trim)
                    .collect::<Vec<_>>()
                    .join(" <- ")
            });
            m.insert(p, (size, who));
            TRACK_ADDS.fetch_add(1, SeqCst);
        } else {
            m.remove(&p);
        }
    }
    IN_TRACK.with(|t| t.set(false));
}
/// What is still allocated of what was tracked: totals and the biggest blocks.
fn report_live() {
    IN_TRACK.with(|t| t.set(true));
    println!("track calls {}, adds {}", TRACK_CALLS.load(SeqCst), TRACK_ADDS.load(SeqCst));
    let map = LIVE_MAP.lock().unwrap().take().unwrap_or_default();
    let total: usize = map.values().map(|v| v.0).sum();
    let small: usize = map.values().filter(|v| v.1.is_none()).map(|v| v.0).sum();
    println!("still allocated: {} in {} blocks ({} in blocks under 16 KB)", mib(total), map.len(), mib(small));
    let mut by_who: std::collections::HashMap<String, (usize, usize)> = Default::default();
    for (size, who) in map.values() {
        if let Some(w) = who {
            let e = by_who.entry(w.clone()).or_default();
            e.0 += size;
            e.1 += 1;
        }
    }
    let mut list: Vec<_> = by_who.into_iter().collect();
    list.sort_by(|a, b| b.1.0.cmp(&a.1.0));
    for (who, (bytes, n)) in list.into_iter().take(30) {
        println!("  {} in {n}: {who}", mib(bytes));
    }
    IN_TRACK.with(|t| t.set(false));
}

/// What decorating costs: Horizon's generator with its placed features over
/// the 3x3 world (5x5 chunks of terrain), heap and time per step.
fn decorate_probe(root: &std::path::Path, worldgen: &std::path::Path) {
    use horizon_core::position::ChunkPos;
    use horizon_world::registry::BlockStateId;
    use horizon_world::worldgen::generator::{GeneratorData, OverworldGenerator};
    let mark = |what: &str, t: Instant| {
        println!("{what}: {:.2}s, heap {} now, peak {}", t.elapsed().as_secs_f64(), mib(CUR.load(SeqCst)), mib(PEAK.swap(CUR.load(SeqCst), SeqCst)));
    };
    horizon_world::nspire::set_trace(|l| println!("  {l}: heap {} now, peak {}", mib(CUR.load(SeqCst)), mib(PEAK.swap(CUR.load(SeqCst), SeqCst))));
    let t = Instant::now();
    let registry: &'static _ = Box::leak(Box::new(horizon_world::level::data::load_registry(root).unwrap()));
    mark("registry", t);
    let t = Instant::now();
    let data = if std::env::var_os("HZ_TERRAIN").is_some() {
        GeneratorData::load_terrain(worldgen, registry)
    } else {
        GeneratorData::load_decoration(worldgen, registry)
    }
    .unwrap();
    mark("data", t);
    let t = Instant::now();
    let seed = std::env::var("HZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    let generator = OverworldGenerator::without_structures(data, seed).unwrap();
    mark("generator", t);
    let [sx, sz] = generator.spawn_position().unwrap();
    let (cx, cz) = (sx.div_euclid(16), sz.div_euclid(16));
    let mut worker = generator.worker();
    let t = Instant::now();
    let mut protos = Vec::new();
    for z in cz - 2..=cz + 2 {
        for x in cx - 2..=cx + 2 {
            protos.push(Some(worker.generate_proto(ChunkPos::new(x, z)).unwrap()));
        }
    }
    mark("25 terrain chunks", t);
    let t = Instant::now();
    worker.release();
    mark("worker caches released", t);
    if std::env::var_os("HZ_ROUNDTRIP").is_some() {
        // every chunk saved and read back (what the calculator does between its two generators)
        for p in protos.iter_mut() {
            let mut bytes = Vec::new();
            p.as_ref().unwrap().nspire_save(&mut bytes).unwrap();
            *p = Some(horizon_world::worldgen::generator::ProtoChunk::nspire_load(generator.data(), &mut &bytes[..]).unwrap());
        }
        println!("round trip: 25 chunks saved and restored");
    }
    let t = Instant::now();
    for z in 1..4 {
        for x in 1..4 {
            let idx = |dx: i32, dz: i32| ((z as i32 + dz) * 5 + x as i32 + dx) as usize;
            let mut region: [_; 9] = std::array::from_fn(|i| protos[idx(i as i32 % 3 - 1, i as i32 / 3 - 1)].take().unwrap());
            let stats = worker.decorate(&mut region).unwrap();
            println!("decorate ({x},{z}): {} placed, {} unsupported, {} failed {:?}", stats.placed, stats.unsupported, stats.failed, stats.skipped.iter().take(8).collect::<Vec<_>>());
            for (i, p) in region.into_iter().enumerate() {
                protos[idx(i as i32 % 3 - 1, i as i32 / 3 - 1)] = Some(p);
            }
        }
    }
    mark("9 decorations", t);
    let mut counts = std::collections::BTreeMap::<&str, usize>::new();
    let mut buf = Box::new([0u32; 4096]);
    for z in 1..4 {
        for x in 1..4 {
            let p = protos[z * 5 + x].as_ref().unwrap();
            for s in 0..24 {
                if p.terrain.section_states(-64 + s * 16, &mut buf) {
                    for id in buf.iter() {
                        let name = registry.state(BlockStateId(*id)).unwrap().name.as_str();
                        if name.ends_with("_log") || name.ends_with("_leaves") || name.ends_with("_ore") || name.contains("grass") || name.contains("flower") {
                            *counts.entry(name).or_default() += 1;
                        }
                    }
                }
            }
        }
    }
    println!("{counts:?}");
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for z in 1..4 {
        for x in 1..4 {
            let p = protos[z * 5 + x].as_ref().unwrap();
            for s in 0..24 {
                p.terrain.section_states(-64 + s * 16, &mut buf);
                for id in buf.iter() {
                    hash = (hash ^ u64::from(*id)).wrapping_mul(0x100_0000_01b3);
                }
            }
        }
    }
    println!("decorated blocks hash {hash:016x}");
}

fn mib(b: usize) -> String {
    format!("{:.2} MiB", b as f64 / (1 << 20) as f64)
}
