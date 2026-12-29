//! A Minecraft Java world (a map: Skyblock, a parkour, a city...) made into
//! a calculator save, on the PC (`hzport-pc --import-java`).
//!
//! 1. The world is copied and brought to this version by Horizon's own
//!    DataFixer (`datafix::files::upgrade_world_with`: every version, numeric
//!    ids and all, as vanilla upgrades an old world when it opens it).
//! 2. Each chunk of the overworld's region files (`RegionFile`) is read from
//!    its NBT: the sections' block palettes and packed indices, their biomes.
//! 3. The chunks around the player become a fixed-area world (scene.rs
//!    `Area`, `chunks.tns`): a decorated proto chunk record each (the layout
//!    `convert_legacy` writes), air around the map so nothing is generated.
//! 4. `level.dat` keeps the map's name, mode, difficulty, the player where
//!    they stood with their inventory (worlds.rs reads vanilla's keys).
//!
//! The light and meshes are made afterwards (`scene::build`), on the PC.
//! Not carried over: block entities' contents (chests' items, signs' text),
//! entities, the Nether and the End.
use crate::scene::{Area, Error};
use crate::store::Store;
use horizon_world::nbt::{self, Limits, Tag};
use horizon_world::registry::BlockRegistry;
use std::collections::HashMap;
use std::path::Path;

/// gzip's member (level.dat): its header skipped, the deflate stream inflated.
fn gunzip(b: &[u8]) -> Option<Vec<u8>> {
    if b.len() < 18 || b[0] != 0x1F || b[1] != 0x8B {
        return Some(b.to_vec());
    }
    let flags = b[3];
    let mut i = 10;
    if flags & 4 != 0 {
        let n = u16::from_le_bytes([b[i], b[i + 1]]) as usize;
        i += 2 + n;
    }
    for bit in [8u8, 16] {
        if flags & bit != 0 {
            while *b.get(i)? != 0 {
                i += 1;
            }
            i += 1;
        }
    }
    if flags & 2 != 0 {
        i += 2;
    }
    miniz_oxide::inflate::decompress_to_vec(b.get(i..)?).ok()
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let p = e.path();
        if p.is_dir() {
            copy_dir(&p, &to.join(e.file_name()))?;
        } else {
            std::fs::copy(&p, to.join(e.file_name()))?;
        }
    }
    Ok(())
}

fn ceil_log2(n: usize) -> u32 {
    if n <= 1 { 0 } else { usize::BITS - (n - 1).leading_zeros() }
}

/// A paletted container's indices (`SimpleBitStorage`: no entry spans two
/// longs), `count` of them.
fn unpack(data: &[i64], bits: u32, count: usize) -> Vec<usize> {
    if bits == 0 {
        return vec![0; count];
    }
    let per = (64 / bits) as usize;
    let mask = (1u64 << bits) - 1;
    (0..count).map(|i| data.get(i / per).map_or(0, |&l| ((l as u64) >> ((i % per) as u32 * bits) & mask) as usize)).collect()
}

/// One chunk read from the region: its position and per section (y) the
/// 4096 block states and 64 biome names.
struct JavaChunk {
    x: i32,
    z: i32,
    sections: HashMap<i32, (Vec<u32>, Vec<u16>)>,
}

pub struct Imported {
    pub name: String,
    pub size: i32,
    pub chunks: usize,
    pub blocks_unknown: Vec<String>,
}

/// `world` (the folder with level.dat) into `out` (a save folder for
/// `saves/`), its area at most `max_size` chunks a side around the player.
pub fn import_java(world: &Path, out: &Path, registry: &BlockRegistry, max_size: i32, log: &mut dyn FnMut(&str)) -> Result<Imported, Error> {
    // 1. a copy, upgraded
    let work = out.join("java-upgraded");
    let _ = std::fs::remove_dir_all(&work);
    copy_dir(world, &work)?;
    log("copied");
    let progress = horizon_world::datafix::progress::UpgradeProgress::new();
    horizon_world::datafix::files::upgrade_world_with(&work, &progress).map_err(|e| format!("upgrading the world: {e}"))?;
    log("upgraded");

    // the level and its player
    let dat = gunzip(&std::fs::read(work.join("level.dat"))?).ok_or("level.dat isn't gzip")?;
    let (mut named, _) = nbt::read_named(&dat, Limits::default()).map_err(|e| format!("level.dat: {e:?}"))?;
    // since 26.1 the singleplayer player is kept in players/data/<uuid>.dat,
    // not in level.dat's Data.Player: put it back there for worlds.rs
    let has_player = named.tag.get("Data").is_some_and(|d| d.get("Player").is_some());
    if !has_player
        && let Ok(dir) = std::fs::read_dir(work.join("players/data"))
        && let Some(file) = dir.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "dat"))
        && let Some(raw) = std::fs::read(&file).ok().and_then(|b| gunzip(&b))
        && let Ok((player, _)) = nbt::read_named(&raw, Limits::default())
        && let Tag::Compound(root) = &mut named.tag
        && let Some(Tag::Compound(data)) = root.get_mut(&horizon_world::nbt::JavaString::from("Data"))
    {
        data.insert(horizon_world::nbt::JavaString::from("Player"), player.tag);
    }
    let mut level = crate::worlds::Level::from_java(&named.tag).ok_or("level.dat has no Data")?;
    // the seed: data/minecraft/world_gen_settings.dat since 26.1
    if level.seed == 0
        && let Some(raw) = std::fs::read(work.join("data/minecraft/world_gen_settings.dat")).ok().and_then(|b| gunzip(&b))
        && let Ok((settings, _)) = nbt::read_named(&raw, Limits::default())
    {
        let t = &settings.tag;
        if let Some(Tag::Long(seed)) = t.get("data").and_then(|d| d.get("seed")).or(t.get("seed")) {
            level.seed = *seed;
        }
    }
    let data = named.tag.get("Data");
    // the spawn, where the player is when level.dat keeps no player
    let spawn = data.and_then(|d| {
        let n = |k: &str| match d.get(k) {
            Some(Tag::Int(v)) => Some(*v),
            _ => None,
        };
        match d.get("spawn").and_then(|s| s.get("pos")) {
            Some(Tag::IntArray(p)) if p.len() == 3 => Some([p[0], p[1], p[2]]),
            _ => Some([n("SpawnX")?, n("SpawnY")?, n("SpawnZ")?]),
        }
    });
    let at = match level.player.as_ref() {
        Some(p) if !p.nether => [p.pos[0].floor() as i32, p.pos[1].floor() as i32, p.pos[2].floor() as i32],
        _ => spawn.unwrap_or([0, 64, 0]),
    };

    // 2. the overworld's chunks
    // the overworld's regions: dimensions/minecraft/overworld/region since 26.1
    let region = [work.join("dimensions/minecraft/overworld/region"), work.join("region")].into_iter().find(|p| p.is_dir()).ok_or("no region folder in the world")?;
    let mut chunks: Vec<JavaChunk> = Vec::new();
    let mut biome_names: Vec<String> = Vec::new();
    let mut biome_ids: HashMap<String, u16> = HashMap::new();
    let mut states: HashMap<String, u32> = HashMap::new();
    let mut unknown: std::collections::BTreeSet<String> = Default::default();
    let air = registry.default_state("minecraft:air").map_or(0, |s| s.0);
    for e in std::fs::read_dir(&region)? {
        let p = e?.path();
        if p.extension().is_none_or(|x| x != "mca") {
            continue;
        }
        let mut file = horizon_world::region::RegionFile::open(&p)?;
        let positions: Vec<_> = file.chunks().map(|(c, _)| c).collect();
        for pos in positions {
            let Some(record) = file.read(pos)? else { continue };
            let tag = record.nbt(Limits::default())?.tag;
            let mut c = JavaChunk { x: pos.x, z: pos.z, sections: HashMap::new() };
            if chunks.is_empty() && std::env::var_os("HZ_IMPORT_DEBUG").is_some() {
                if let Tag::Compound(c) = &tag {
                    log(&format!("first chunk keys: {:?}", c.keys().map(|k| k.to_string_lossy()).collect::<Vec<_>>()));
                }
            }
            let Some(Tag::List(sections)) = tag.get("sections") else { continue };
            for s in sections {
                let y = match s.get("Y") {
                    Some(Tag::Byte(v)) => i32::from(*v),
                    Some(Tag::Int(v)) => *v,
                    _ => continue,
                };
                let Some(bs) = s.get("block_states") else { continue };
                let Some(Tag::List(palette)) = bs.get("palette") else { continue };
                if std::env::var_os("HZ_IMPORT_DEBUG").is_some() && chunks.is_empty() && y == 0 {
                    log(&format!("section 0 palette: {:?}", palette.iter().take(3).collect::<Vec<_>>()));
                    log(&format!("section 0 data: {:?}", bs.get("data").map(|d| format!("{:?}", d).chars().take(120).collect::<String>())));
                }
                let ids: Vec<u32> = palette
                    .iter()
                    .map(|entry| {
                        // `Name` / `Properties` until 26.1, `id` / `properties` since
                        let name = match entry.get("Name").or(entry.get("id")) {
                            Some(Tag::String(n)) => n.to_string_lossy(),
                            _ => "minecraft:air".into(),
                        };
                        let mut props: Vec<(String, String)> = Vec::new();
                        if let Some(Tag::Compound(p)) = entry.get("Properties").or(entry.get("properties")) {
                            for (k, v) in p.iter() {
                                if let Tag::String(v) = v {
                                    props.push((k.to_string_lossy(), v.to_string_lossy()));
                                }
                            }
                        }
                        props.sort();
                        let key = format!("{name}{props:?}");
                        *states.entry(key).or_insert_with(|| {
                            let Some(base) = registry.default_state(&name) else {
                                unknown.insert(name.clone());
                                return air;
                            };
                            let Some(mut st) = registry.state(base).cloned() else { return base.0 };
                            for (k, v) in &props {
                                if st.properties.get(k.as_str()).is_some() {
                                    st.properties.insert(k.as_str().into(), v.as_str().into());
                                }
                            }
                            registry.id(&st).map_or(base.0, |i| i.0)
                        })
                    })
                    .collect();
                let data = match bs.get("data") {
                    Some(Tag::LongArray(d)) => d.as_slice(),
                    _ => &[],
                };
                let bits = if ids.len() <= 1 { 0 } else { ceil_log2(ids.len()).max(4) };
                let blocks: Vec<u32> = unpack(data, bits, 4096).into_iter().map(|i| ids.get(i).copied().unwrap_or(air)).collect();
                // the biomes: names into the world's list
                let mut cells = vec![0u16; 64];
                if let Some(b) = s.get("biomes")
                    && let Some(Tag::List(palette)) = b.get("palette")
                {
                    let names: Vec<u16> = palette
                        .iter()
                        .map(|t| {
                            let n = if let Tag::String(s) = t { s.to_string_lossy() } else { "minecraft:plains".into() };
                            *biome_ids.entry(n.clone()).or_insert_with(|| {
                                biome_names.push(n);
                                (biome_names.len() - 1) as u16
                            })
                        })
                        .collect();
                    let data = match b.get("data") {
                        Some(Tag::LongArray(d)) => d.as_slice(),
                        _ => &[],
                    };
                    cells = unpack(data, ceil_log2(names.len()), 64).into_iter().map(|i| names.get(i).copied().unwrap_or(0)).collect();
                }
                c.sections.insert(y, (blocks, cells));
            }
            chunks.push(c);
        }
    }
    if chunks.is_empty() {
        // a world from before 1.2 (McRegion, .mcr): vanilla converts it to Anvil
        // when it opens the world; Horizon's upgrader doesn't
        let mcr = std::fs::read_dir(&region).into_iter().flatten().flatten().any(|e| e.path().extension().is_some_and(|x| x == "mcr"));
        if mcr {
            return Err("this world is from before Minecraft 1.2 (.mcr region files): open it once in Minecraft Java and quit, then import it again".into());
        }
        return Err("no chunks in region/ (an overworld is needed)".into());
    }
    if biome_names.is_empty() {
        biome_names.push("minecraft:plains".into());
    }
    let solid: usize = chunks.iter().map(|c| c.sections.values().map(|(b, _)| b.iter().filter(|&&s| s != air).count()).sum::<usize>()).sum();
    let (xs, zs) = (chunks.iter().map(|c| c.x), chunks.iter().map(|c| c.z));
    log(&format!("{} chunks read ({} sections, {solid} blocks not air; chunks x {}..{}, z {}..{}); the player at {:?}", chunks.len(), chunks.iter().map(|c| c.sections.len()).sum::<usize>(), xs.clone().min().unwrap_or(0), xs.max().unwrap_or(0), zs.clone().min().unwrap_or(0), zs.max().unwrap_or(0), at));

    // 3. the area: around the player, wide enough for the map (at most max_size)
    let (cx, cz) = (at[0].div_euclid(16), at[2].div_euclid(16));
    let reach = chunks.iter().map(|c| (c.x - cx).abs().max((c.z - cz).abs())).max().unwrap_or(0);
    let size = (reach * 2 + 1).clamp(1, max_size.max(1));
    let area = Area::around([at[0], at[2]], size);
    let path = out.join(crate::worlds::CHUNKS_FILE);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(out.join(crate::worlds::MESHES_FILE));
    let mut store = Store::create(&path, [at[0], at[2]], biome_names)?;
    let empty = horizon_render_core::chunk::Chunk::empty(0, 0);
    let (min_y, sections) = (empty.min_y(), empty.sections.len() as i32);
    let record = |x: i32, z: i32, c: Option<&JavaChunk>| {
        let mut raw = Vec::with_capacity(16 + sections as usize * (8192 + 128) + 13);
        for v in [x, z, min_y, sections * 16] {
            raw.extend(v.to_le_bytes());
        }
        let mut cells = Vec::with_capacity(sections as usize * 128);
        for s in 0..sections {
            let y = min_y / 16 + s;
            match c.and_then(|c| c.sections.get(&y)) {
                Some((blocks, biomes)) => {
                    for b in blocks {
                        raw.extend((*b as u16).to_le_bytes());
                    }
                    for b in biomes {
                        cells.extend(b.to_le_bytes());
                    }
                }
                None => {
                    raw.extend(std::iter::repeat_n(0u8, 8192));
                    cells.extend(std::iter::repeat_n(0u8, 128));
                }
            }
        }
        raw.extend(cells);
        // no heightmaps (made again when loaded), decorated
        for _ in 0..6 {
            raw.extend(u16::MAX.to_le_bytes());
        }
        raw.push(horizon_world::worldgen::terrain::PreLightChunkStage::Features as u8);
        raw
    };
    let by_pos: HashMap<(i32, i32), &JavaChunk> = chunks.iter().map(|c| ((c.x, c.z), c)).collect();
    let mut kept = 0;
    // the area and a border of 3 (the decoration's reach): air where the map has nothing
    for z in area.min[1] - 3..area.min[1] + area.size + 3 {
        for x in area.min[0] - 3..area.min[0] + area.size + 3 {
            let inside = area.contains(x, z);
            let c = by_pos.get(&(x, z)).copied().filter(|_| inside);
            if c.is_some() {
                kept += 1;
            }
            store.put(x, z, &record(x, z, c))?;
        }
    }
    drop(store);
    log(&format!("{kept} chunks in a {size}x{size} area"));

    // 4. level.dat for the calculator
    level.area = size;
    level.last_played = crate::worlds::now_ms();
    if level.player.is_none() {
        level.player = Some(crate::worlds::PlayerData { pos: [f64::from(at[0]) + 0.5, f64::from(at[1]), f64::from(at[2]) + 0.5], health: 20.0, food: 20, saturation: 5.0, ..Default::default() });
    }
    if let Some(p) = level.player.as_mut() {
        // a player in the Nether or the End comes back at the world spawn
        // (only the overworld is imported)
        if p.nether || p.pos[1] < -64.0 {
            p.pos = [f64::from(at[0]) + 0.5, f64::from(at[1]), f64::from(at[2]) + 0.5];
        }
        p.nether = false;
        p.arriving = 0;
    }
    level.save(out)?;
    let _ = std::fs::remove_dir_all(&work);
    Ok(Imported { name: level.name.clone(), size, chunks: kept, blocks_unknown: unknown.into_iter().collect() })
}
