//! Mobs: Horizon's own mob code (horizon-client's mobs/, compiled in
//! horizon-motion-core: every species' AI, model, animation, layers and
//! armour) driven the way Horizon's game drives it (game/creatures.rs,
//! game/natural_spawning.rs), drawn by `Raster::mob_quads`.
//!
//! The tables are made on the PC (`make`): `nspire-mobs.pack` holds each
//! mob type (attributes, flags, model and every layer of it) as its own
//! record, read the first time a mob of the type appears, and the mob data
//! (path types per block state, placements, keyframe animations, villager
//! hats, biome and entity tags) with the block tags; `nspire-entity-textures.pack`
//! holds the textures under `textures/entity` (RGB565 and alpha), read when
//! drawn and kept while there is room.
use horizon_core::pack::{Reader, Writer};
use horizon_motion_core::mobs::{MobData, MobType, nspire_pack::{nspire_pack_tags, nspire_unpack_tags}};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use crate::mob_driver::*;

pub const MOBS_PACK: &str = "nspire-mobs.pack";
pub const TEXTURES_PACK: &str = "nspire-entity-textures.pack";
/// The block tags horizon-client's mob code names (every `has_tag` /
/// `block_tag` / `block_tags.get` there takes one of these literals): the
/// block tags the mob pack keeps.
const MOB_BLOCK_TAGS: [&str; 70] = [
    "minecraft:dragon_immune", "minecraft:dragon_transparent",
    // (and those the item uses read: lighting candles and campfires, the
    // hoe's and the shovel's transformers)
    "minecraft:air", "minecraft:turns_into_farmland", "minecraft:turns_into_dirt_path", "minecraft:campfires", "minecraft:candles",
    "minecraft:candle_cakes",
    "minecraft:animals_spawnable_on", "minecraft:armadillo_spawnable_on", "minecraft:axolotls_spawnable_on", "minecraft:bats_spawnable_on",
    "minecraft:bee_attractive", "minecraft:bee_growables", "minecraft:beehives", "minecraft:blocks_dolphin_jump",
    "minecraft:blocks_motion_in_heightmap", "minecraft:blocks_motion_in_heightmap_no_leaves", "minecraft:camel_sand_step_sound_blocks",
    "minecraft:camels_spawnable_on", "minecraft:cats_can_lie_on", "minecraft:cats_can_sit_on", "minecraft:cave_vines", "minecraft:climbable",
    "minecraft:copper_chests", "minecraft:dampens_vibrations", "minecraft:dangerous_for_teleportation", "minecraft:dirt",
    "minecraft:edible_for_sheep", "minecraft:enderman_holdable", "minecraft:entities_can_teleport_to", "minecraft:fence_gates",
    "minecraft:fences", "minecraft:fire", "minecraft:fox_immune_to", "minecraft:foxes_spawnable_on", "minecraft:frog_prefer_jump_to",
    "minecraft:frogs_spawnable_on", "minecraft:goats_spawnable_on", "minecraft:happy_ghast_avoids", "minecraft:hoglin_repellents",
    "minecraft:ice", "minecraft:leaves", "minecraft:logs", "minecraft:mob_interactable_doors", "minecraft:mooshrooms_spawnable_on",
    "minecraft:occludes_vibration_signals", "minecraft:pale_oak_logs", "minecraft:parrots_spawnable_on", "minecraft:piglin_repellents",
    "minecraft:polar_bear_immune_to", "minecraft:polar_bears_spawnable_on_alternate", "minecraft:prevent_mob_spawning_inside",
    "minecraft:rabbits_spawnable_on", "minecraft:sand", "minecraft:shulker_does_not_teleport_to", "minecraft:snaps_goat_horn",
    "minecraft:sniffer_diggable_block", "minecraft:snow", "minecraft:snow_golem_immune_to", "minecraft:speeds_up_zombie_villager_curing",
    "minecraft:stone_bricks", "minecraft:stray_immune_to", "minecraft:strider_warm_blocks", "minecraft:supports_frogspawn",
    "minecraft:walls", "minecraft:wither_immune", "minecraft:wither_immune_to", "minecraft:wither_skeleton_immune_to",
    "minecraft:wolves_spawnable_on",
];
/// How much decoded texture the calculator keeps (bytes).
const TEXTURE_BUDGET: usize = 320 << 10;

type Error = crate::scene::Error;

/// A record: its unpacked length (u32), then the zlib stream, so it is read
/// back into one block of exactly that size (no buffer grown by doubling).
pub(crate) fn deflate(bytes: &[u8]) -> Vec<u8> {
    let mut out = (bytes.len() as u32).to_le_bytes().to_vec();
    out.extend(miniz_oxide::deflate::compress_to_vec_zlib(bytes, 9));
    out
}
fn inflate(record: &[u8]) -> Result<Vec<u8>, Error> {
    let n = u32::from_le_bytes(record.get(..4).ok_or("short record")?.try_into().unwrap()) as usize;
    // a record unpacks to at most a few hundred KB (a stale pack of the older
    // format reads a nonsense size here)
    if n > 4 << 20 {
        return Err("mob pack record of the wrong format".into());
    }
    let mut out = Vec::new();
    out.try_reserve_exact(n).map_err(|_| "out of memory reading the mobs")?;
    out.resize(n, 0);
    horizon_core::nspire_fs::Inflate::new(&record[4..]).read_exact(&mut out)?;
    Ok(out)
}
/// A file of records: u32 header length, the header, then the records it
/// points into (offsets from the end of the header).
pub(crate) fn write_records(out: &Path, header: Writer, records: &[Vec<u8>]) -> Result<usize, Error> {
    let mut bytes = (header.bytes.len() as u32).to_le_bytes().to_vec();
    bytes.extend_from_slice(&header.bytes);
    for r in records {
        bytes.extend_from_slice(r);
    }
    std::fs::write(out, &bytes)?;
    Ok(bytes.len())
}
/// The header of a records file, and where its records start.
pub(crate) fn read_header(path: &Path) -> Result<(Vec<u8>, u64), Error> {
    let mut f = open(path)?;
    let mut n = [0u8; 4];
    f.read_exact(&mut n)?;
    let n = u32::from_le_bytes(n) as usize;
    let mut header = vec![0u8; n];
    f.read_exact(&mut header)?;
    Ok((header, 4 + n as u64))
}
fn open(path: &Path) -> Result<std::fs::File, Error> {
    Ok(std::fs::File::open(path)?)
}
/// A record read as it inflates: no buffer of the whole record (a mob type's
/// is ~70 KB, asked for mid-play when a new kind spawns).
fn stream_record(path: &Path, base: u64, off: u32, len: u32) -> Result<Reader<'static>, Error> {
    Ok(Reader::from_read(inflate_record(path, base, off, len)?.1))
}
/// A record's unpacked length, and its bytes as they inflate.
fn inflate_record(path: &Path, base: u64, off: u32, len: u32) -> Result<(usize, horizon_core::nspire_fs::Inflate<std::io::Take<std::fs::File>>), Error> {
    let mut f = open(path)?;
    f.seek(SeekFrom::Start(base + u64::from(off)))?;
    let mut n = [0u8; 4];
    f.read_exact(&mut n)?;
    let n = u32::from_le_bytes(n) as usize;
    if n > 4 << 20 {
        return Err("mob pack record of the wrong format".into());
    }
    Ok((n, horizon_core::nspire_fs::Inflate::new(f.take(u64::from(len.saturating_sub(4))))))
}
pub(crate) fn read_record(path: &Path, base: u64, off: u32, len: u32) -> Result<Vec<u8>, Error> {
    let mut f = open(path)?;
    f.seek(SeekFrom::Start(base + u64::from(off)))?;
    let mut z = vec![0u8; len as usize];
    f.read_exact(&mut z)?;
    inflate(&z)
}

/// PC side: the mob pack and the entity texture pack into `dir`.
pub fn make(root: &Path, dir: &Path) -> Result<String, Error> {
    use horizon_motion_core::blocks::BlockFacts;
    let assets = horizon_render_core::assets::Assets::load(root)?;
    let facts = BlockFacts::load(root, assets.registry)?;
    let types = horizon_motion_core::mobs::MobTypes::load(root)?;
    let data = MobData::load(root, &facts);
    let mut block_tags = horizon_motion_core::items::load_tags(root, "block", &horizon_world::loot::PackOverlay::NONE)?;
    // only the tags the mob code asks for (all 300 would take ~0.6 MiB)
    block_tags.retain(|k, _| MOB_BLOCK_TAGS.contains(&k.as_str()));
    let mut ids: Vec<&String> = types.types.keys().collect();
    ids.sort();
    let mut header = Writer::new();
    header.tag("HZMOBS01");
    header.len(ids.len());
    let mut records = Vec::new();
    let mut off = 0u32;
    let mut biggest = (0, String::new());
    for id in ids {
        let t = &types.types[id];
        let mut w = Writer::new();
        t.nspire_pack(&mut w);
        if w.bytes.len() > biggest.0 {
            biggest = (w.bytes.len(), id.clone());
        }
        let z = deflate(&w.bytes);
        header.str(id);
        header.str(&t.category);
        header.f64(t.width);
        header.f64(t.height);
        header.u32(off);
        header.u32(z.len() as u32);
        off += z.len() as u32;
        records.push(z);
    }
    let mut common = Writer::new();
    data.nspire_pack(&mut common);
    nspire_pack_tags(&mut common, &block_tags);
    // each weapon's attack damage and speed modifiers (`Player.attack` reads
    // the attributes they give)
    let items = horizon_motion_core::items::Items::load(root, assets.registry, &facts, &horizon_world::loot::PackOverlay::NONE)?;
    let mut weapons: Vec<(&str, f32, f32)> = items.items.iter().filter(|(_, i)| i.attack_damage != 0.0 || i.attack_speed != 0.0).map(|(k, i)| (&**k, i.attack_damage, i.attack_speed)).collect();
    weapons.sort_by(|a, b| a.0.cmp(b.0));
    common.len(weapons.len());
    for (id, d, s) in &weapons {
        common.str(id);
        common.f32(*d);
        common.f32(*s);
    }
    // the head and skull models (heads.rs: placed heads)
    let doc = horizon_motion_core::mobs::EntityModelDocument::load(root)?;
    for name in crate::heads::MODELS.iter().chain(&EXTRA_MODELS) {
        let key = if name.contains('#') { format!("minecraft:{name}") } else { format!("minecraft:{name}#main") };
        let part = doc.model(&key).ok_or_else(|| format!("no model {name}"))?;
        part.nspire_pack(&mut common);
    }
    drop(doc);
    // the item uses' tables: each tool's `block_transformer` (axe, hoe,
    // shovel), and the damageable items' durability
    let mut tools: Vec<(&str, &str)> = items.items.iter().filter_map(|(k, i)| Some((&**k, i.block_transformer.as_deref()?))).collect();
    tools.sort();
    common.len(tools.len());
    for (item, id) in &tools {
        common.str(item);
        common.str(id);
    }
    let mut durability: Vec<(&str, u32)> = items.items.iter().filter(|(_, i)| i.max_damage > 0).map(|(k, i)| (&**k, i.max_damage)).collect();
    durability.sort();
    common.len(durability.len());
    for (item, d) in &durability {
        common.str(item);
        common.u32(*d);
    }
    // what feeding reads: nutrition, and a few item tags
    let mut foods: Vec<(&str, i32)> = items.items.iter().filter_map(|(k, i)| Some((&**k, i.food.as_ref()?.0 as i32))).collect();
    foods.sort();
    common.len(foods.len());
    for (item, n) in &foods {
        common.str(item);
        common.i32(*n);
    }
    common.len(USE_TAGS.len());
    for tag in USE_TAGS {
        let mut list: Vec<&str> = items.item_tags.get(tag).map(|t| t.iter().map(|s| &**s).collect()).unwrap_or_default();
        list.sort();
        common.str(tag);
        common.len(list.len());
        for i in list {
            common.str(i);
        }
    }
    let mut equip: Vec<(&str, &str)> = items.items.iter().filter_map(|(k, i)| Some((&**k, i.equip_slot.as_deref()?))).collect();
    equip.sort();
    common.len(equip.len());
    for (item, slot) in &equip {
        common.str(item);
        common.str(slot);
    }
    // what wearing an item does: its attribute modifiers outside the hands
    // (armour, toughness, knockback resistance...), whether it glides
    // (elytra), whether using it puts it on (`equippable.swappable`)
    let mut worn: Vec<(&str, &horizon_motion_core::items::ItemInfo)> = items.items.iter().filter(|(_, i)| i.equip_slot.is_some()).map(|(k, i)| (&**k, i)).collect();
    worn.sort_by(|a, b| a.0.cmp(b.0));
    common.len(worn.len());
    for (item, info) in &worn {
        common.str(item);
        common.u8(u8::from(info.glider) | u8::from(info.swappable) << 1);
        let mods: Vec<&(String, String, f64, String, String)> = info.modifiers.iter().filter(|m| !matches!(m.4.as_str(), "mainhand" | "hand")).collect();
        common.len(mods.len());
        for (attribute, id, amount, op, group) in mods {
            common.str(attribute);
            common.str(id);
            common.f64(*amount);
            common.str(op);
            common.str(group);
        }
    }
    let common_raw = common.bytes.len();
    let z = deflate(&common.bytes);
    header.u32(off);
    header.u32(z.len() as u32);
    records.push(z);
    let types_bytes = write_records(&dir.join(MOBS_PACK), header, &records)?;
    // the mob loot tables (what `drops::die` reads), as the fishing loot
    let mut loot = horizon_world::loot::LootData::nspire_subset(root, &["minecraft:entities/", "minecraft:charged_creeper", "minecraft:equipment/", "minecraft:shearing/", "minecraft:gameplay/piglin_bartering", "minecraft:chests/", "minecraft:pots/", "minecraft:dispensers/"])?;
    trim_loot(&mut loot);
    // a record for the shared part, one for each table
    let mut header = Writer::new();
    header.tag("HZLOOT01");
    let tables = loot["tables"].take();
    let mut records = vec![deflate(&serde_json::to_vec(&loot)?)];
    let tables = tables.as_object().cloned().unwrap_or_default();
    header.len(tables.len());
    for (name, t) in &tables {
        header.str(name);
        records.push(deflate(&serde_json::to_vec(t)?));
    }
    let mut off = 0u32;
    header.len(records.len());
    for r in &records {
        header.u32(off);
        header.u32(r.len() as u32);
        off += r.len() as u32;
    }
    let loot_bytes = write_records(&dir.join(crate::mob_driver::MOB_LOOT), header, &records)?;
    // the blocks' loot tables (block_loot.rs)
    let (n_block, block_bytes) = crate::block_loot::make(&items, &dir.join(crate::block_loot::FILE))?;
    println!("block loot: {n_block} tables, {:.2} MB", block_bytes as f64 / 1e6);
    let textures = make_textures(root, &dir.join(TEXTURES_PACK))?;
    Ok(format!(
        "{} types, mob pack {:.2} MB (common {:.2} MB raw; biggest type {} {} KB raw), loot {:.2} MB, textures {}",
        types.types.len(),
        types_bytes as f64 / 1e6,
        common_raw as f64 / 1e6,
        biggest.1,
        biggest.0 / 1024,
        loot_bytes as f64 / 1e6,
        textures
    ))
}

/// `nspire-mobloot.pack`: the shared loot record (0) and one record per table.
pub struct LootRecords {
    path: PathBuf,
    base: u64,
    spans: Vec<(u32, u32)>,
}
impl LootRecords {
    /// The records, and each table's record number by name.
    pub fn open(root: &Path) -> Result<(Self, HashMap<String, usize>), Error> {
        let path = root.join(crate::mob_driver::MOB_LOOT);
        let (header, base) = read_header(&path)?;
        let mut r = Reader::new(&header);
        r.tag("HZLOOT01")?;
        let n = r.len()?;
        let mut index = HashMap::with_capacity(n);
        for i in 0..n {
            index.insert(r.str()?, i + 1);
        }
        let m = r.len()?;
        let mut spans = Vec::with_capacity(m);
        for _ in 0..m {
            spans.push((r.u32()?, r.u32()?));
        }
        Ok((Self { path, base, spans }, index))
    }
    pub fn text(&self, k: usize) -> Result<String, Error> {
        let (off, len) = *self.spans.get(k).ok_or("no loot record")?;
        Ok(String::from_utf8(read_record(&self.path, self.base, off, len)?).map_err(|_| "loot record")?)
    }
}

/// The loot subset cut to what mob loot can reach (it is held while mobs
/// die: all 1,658 items' facts and every tag took ~1 MiB on the calculator):
/// the items the tables, predicates and enchantments name, and those with
/// durability or enchantability (worn and held gear that drops); the tags
/// named there, and those the kept tags name in turn.
fn trim_loot(v: &mut serde_json::Value) {
    let mut text = String::new();
    for k in ["tables", "enchantments", "predicates", "modifiers"] {
        text.push_str(&v[k].to_string());
    }
    // the smelting recipes a dropped item can go through (a burning mob's
    // `furnace_smelt`): those whose ingredient a table drops
    let tables_text = v["tables"].to_string();
    if let Some(list) = v["smelting"].as_array_mut() {
        list.retain(|r| {
            let ids: Vec<&str> = match &r[0] {
                serde_json::Value::String(s) => vec![s.as_str()],
                serde_json::Value::Array(a) => a.iter().filter_map(|s| s.as_str()).collect(),
                _ => Vec::new(),
            };
            ids.iter().any(|id| !id.starts_with('#') && tables_text.contains(&format!("\"{id}\"")))
        });
        text.push_str(&serde_json::Value::Array(list.clone()).to_string());
    }
    if let Some(items) = v["items"].as_object_mut() {
        items.retain(|id, facts| {
            text.contains(&format!("\"{id}\"")) || facts.get("minecraft:max_damage").is_some() || facts.get("minecraft:enchantable").is_some()
        });
    }
    let Some(tags) = v["tags"].as_object_mut() else { return };
    let mut kept: HashSet<(String, String)> = HashSet::new();
    loop {
        let mut more = false;
        for (registry, list) in tags.iter() {
            let Some(list) = list.as_object() else { continue };
            for (name, values) in list {
                let key = (registry.clone(), name.clone());
                if !kept.contains(&key) && text.contains(name.as_str()) {
                    text.push_str(&values.to_string());
                    kept.insert(key);
                    more = true;
                }
            }
        }
        if !more {
            break;
        }
    }
    for (registry, list) in tags.iter_mut() {
        if let Some(list) = list.as_object_mut() {
            list.retain(|name, _| kept.contains(&(registry.clone(), name.clone())));
        }
    }
}

/// Every texture under `textures/entity` as RGB565 (and alpha when any
/// texel is not opaque), zlib'd, by name (`entity/zombie/zombie`).
fn make_textures(root: &Path, out: &Path) -> Result<String, Error> {
    let base = root.join("assets/minecraft/textures");
    let mut files = Vec::new();
    // the entities' textures, and the paintings' (`painting/<asset>`)
    let mut stack = vec![base.join("entity"), base.join("painting")];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir)? {
            let p = e?.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "png") {
                files.push(p);
            }
        }
    }
    files.sort();
    let mut header = Writer::new();
    header.tag("HZENTEX1");
    header.len(files.len());
    let mut records = Vec::new();
    let (mut off, mut raw) = (0u32, 0usize);
    for p in &files {
        let rel = p.strip_prefix(&base).map_err(|_| "texture path")?;
        let name = rel.with_extension("").to_string_lossy().replace('\\', "/");
        let (w, h, rgba) = horizon_render_core::hud::decode_bytes(&std::fs::read(p)?)?;
        let mut bytes = Vec::with_capacity((w * h * 3) as usize);
        let mut alpha = Vec::with_capacity((w * h) as usize);
        for px in rgba.chunks_exact(4) {
            let c = (u16::from(px[0] >> 3) << 11) | (u16::from(px[1] >> 2) << 5) | u16::from(px[2] >> 3);
            bytes.extend_from_slice(&c.to_le_bytes());
            alpha.push(px[3]);
        }
        let has_alpha = alpha.iter().any(|&a| a != 255);
        if has_alpha {
            bytes.extend_from_slice(&alpha);
        }
        raw += bytes.len();
        let z = deflate(&bytes);
        header.str(&name);
        header.u16(w as u16);
        header.u16(h as u16);
        header.bool(has_alpha);
        header.u32(off);
        header.u32(z.len() as u32);
        off += z.len() as u32;
        records.push(z);
    }
    let n = write_records(out, header, &records)?;
    Ok(format!("{} textures {:.2} MB ({:.2} MB raw)", files.len(), n as f64 / 1e6, raw as f64 / 1e6))
}

/// What the item uses read of Horizon's items: each tool's block transformer
/// (`minecraft:axe`...), each damageable item's durability (`max_damage`).
#[derive(Default)]
pub struct ItemUses {
    pub transformers: HashMap<String, String>,
    pub durability: HashMap<String, u32>,
    /// each food's nutrition (a pet fed heals by it)
    pub nutrition: HashMap<String, i32>,
    /// the item tags using an item on a mob reads (`USE_TAGS`)
    pub tags: HashMap<String, HashSet<String>>,
    /// `equippable.slot` (head, chest, legs, feet, offhand, body...)
    pub equip: HashMap<String, String>,
    /// what wearing each equippable item does
    pub worn: HashMap<String, Worn>,
}
/// What wearing an item does (`ItemInfo`'s equipment part).
#[derive(Clone, Debug, Default)]
pub struct Worn {
    /// `glider`: worn on the chest, the player can glide (elytra)
    pub glider: bool,
    /// `equippable.swappable`: using it puts it on
    pub swappable: bool,
    /// its attribute modifiers: (attribute, id, amount, operation, slot group)
    pub modifiers: Vec<(String, String, f64, String, String)>,
}
/// The item tags `Mobs::interact` asks about.
pub const USE_TAGS: [&str; 4] = ["minecraft:creeper_igniters", "minecraft:fishes", "minecraft:parrot_poisonous_food", "minecraft:piglin_loved"];

/// A mob type as the pack's header lists it (what spawning reads of every
/// type), and its record.
pub struct TypeEntry {
    pub id: String,
    pub category: String,
    pub width: f64,
    pub height: f64,
    off: u32,
    len: u32,
}

/// The mob types, each read from the pack the first time it is asked for.
pub struct MobTypes {
    path: PathBuf,
    base: u64,
    pub list: Vec<TypeEntry>,
    pub by_id: HashMap<String, usize>,
    loaded: Vec<Option<Arc<MobType>>>,
}

impl MobTypes {
    /// The pack's types, and its mob data and block tags.
    #[allow(clippy::type_complexity)]
    pub fn open(root: &Path) -> Result<(Self, MobData, HashMap<String, HashSet<String>>, HashMap<String, (f32, f32)>, Vec<horizon_motion_core::mobs::Part>, ItemUses), Error> {
        let path = root.join(MOBS_PACK);
        let (header, base) = read_header(&path)?;
        let mut r = Reader::new(&header);
        r.tag("HZMOBS01")?;
        let n = r.len()?;
        let mut list = Vec::with_capacity(n);
        for _ in 0..n {
            list.push(TypeEntry { id: r.str()?, category: r.str()?, width: r.f64()?, height: r.f64()?, off: r.u32()?, len: r.u32()? });
        }
        let (off, len) = (r.u32()?, r.u32()?);
        let common = read_record(&path, base, off, len)?;
        let mut c = Reader::new(&common);
        let data = MobData::nspire_unpack(&mut c)?;
        let block_tags = nspire_unpack_tags(&mut c)?;
        let n = c.len()?;
        let mut weapons = HashMap::with_capacity(n);
        for _ in 0..n {
            let id = c.str()?;
            weapons.insert(id, (c.f32()?, c.f32()?));
        }
        // the heads' models, then EXTRA_MODELS' (at index MODELS.len() on)
        let heads = crate::heads::MODELS.iter().chain(&EXTRA_MODELS).map(|_| horizon_motion_core::mobs::Part::nspire_unpack(&mut c)).collect::<Result<Vec<_>, _>>()?;
        let mut uses = ItemUses::default();
        for _ in 0..c.len()? {
            let item = c.str()?;
            uses.transformers.insert(item, c.str()?);
        }
        for _ in 0..c.len()? {
            let item = c.str()?;
            uses.durability.insert(item, c.u32()?);
        }
        for _ in 0..c.len()? {
            let item = c.str()?;
            uses.nutrition.insert(item, c.i32()?);
        }
        for _ in 0..c.len()? {
            let tag = c.str()?;
            let n = c.len()?;
            let mut set = HashSet::with_capacity(n);
            for _ in 0..n {
                set.insert(c.str()?);
            }
            uses.tags.insert(tag, set);
        }
        for _ in 0..c.len()? {
            let item = c.str()?;
            uses.equip.insert(item, c.str()?);
        }
        for _ in 0..c.len()? {
            let item = c.str()?;
            let flags = c.u8()?;
            let mut mods = Vec::new();
            for _ in 0..c.len()? {
                mods.push((c.str()?, c.str()?, c.f64()?, c.str()?, c.str()?));
            }
            uses.worn.insert(item, Worn { glider: flags & 1 != 0, swappable: flags & 2 != 0, modifiers: mods });
        }
        let by_id = list.iter().enumerate().map(|(i, t)| (t.id.clone(), i)).collect();
        let loaded = (0..list.len()).map(|_| None).collect();
        Ok((Self { path, base, list, by_id, loaded }, data, block_tags, weapons, heads, uses))
    }
    /// The type with this id (`minecraft:zombie`), read now if it is not yet.
    pub fn get(&mut self, id: &str) -> Option<Arc<MobType>> {
        let i = *self.by_id.get(id)?;
        if self.loaded[i].is_none() {
            let t = &self.list[i];
            let kind = MobType::nspire_unpack(&mut stream_record(&self.path, self.base, t.off, t.len).ok()?).ok()?;
            self.loaded[i] = Some(Arc::new(kind));
        }
        self.loaded[i].clone()
    }
    pub fn entry(&self, id: &str) -> Option<&TypeEntry> {
        self.by_id.get(id).map(|&i| &self.list[i])
    }
    /// Lets go of the types no mob has any more.
    pub fn release_unused(&mut self) {
        for t in &mut self.loaded {
            if t.as_ref().is_some_and(|a| Arc::strong_count(a) == 1) {
                *t = None;
            }
        }
    }
    /// How many types are read in.
    pub fn resident(&self) -> usize {
        self.loaded.iter().filter(|t| t.is_some()).count()
    }
}

struct TexEntry {
    w: u16,
    h: u16,
    alpha: bool,
    off: u32,
    len: u32,
}
struct Decoded {
    rgb: Vec<u16>,
    alpha: Option<Vec<u8>>,
    used: u32,
}

/// Entity models packed after the heads' that are no mob's: the evoker's
/// fangs (`EvokerFangsModel`).
pub const EXTRA_MODELS: [&str; 34] = [
    "evoker_fangs", "book", "armor_stand", "armor_stand#helmet", "armor_stand#chestplate", "armor_stand#leggings", "armor_stand#boots", "minecart", "end_crystal", "player", "player#helmet",
    "player#chestplate", "player#leggings", "player#boots", "elytra", "wither_skull", "shulker_bullet", "llama_spit", "wind_charge", "trident",
    // the block entities' (heads.rs `BlockEntity`, from BLOCK_ENTITY_MODEL on)
    "chest", "double_chest_left", "double_chest_right", "shulker_box", "standing_banner", "standing_banner#flag", "wall_banner", "wall_banner#flag", "bell", "decorated_pot_base", "decorated_pot_sides", "conduit#shell",
    // cushions (cushions.rs)
    "cushion",
    // the ender dragon (dragon.rs)
    "ender_dragon",
];
/// Where the cushion's model is among `EXTRA_MODELS`.
pub const CUSHION_MODEL: usize = 32;
/// Where the ender dragon's model is among `EXTRA_MODELS`.
pub const DRAGON_MODEL: usize = 33;
/// Where the block entities' models are among `EXTRA_MODELS` (heads.rs `BE_MODELS` order).
pub const BLOCK_ENTITY_MODEL: usize = 20;
/// Where the projectiles' models are among `EXTRA_MODELS`: the wither skull,
/// then the shulker bullet, llama spit, wind charge and trident.
pub const PROJECTILE_MODEL: usize = 15;
/// Where the player's model is among `EXTRA_MODELS`: its four armour layers and the elytra after it.
pub const PLAYER_MODEL: usize = 9;
/// Where the minecart's model is among `EXTRA_MODELS`, the end crystal's after it.
pub const CART_MODEL: usize = 7;
/// Where the armor stand's model is among `EXTRA_MODELS`, its armour's four after it.
pub const ARMOR_STAND_MODEL: usize = 2;
/// Where the enchanting book's model is among `EXTRA_MODELS`.
pub const BOOK_MODEL: usize = 1;
/// Where the fangs' model is among `EXTRA_MODELS`.
pub const FANGS_MODEL: usize = 0;

/// The entity textures: names, and the decoded ones drawn lately.
pub struct MobTextures {
    path: PathBuf,
    base: u64,
    entries: Vec<TexEntry>,
    by_name: HashMap<String, u32>,
    cache: HashMap<u32, Decoded>,
    bytes: usize,
    clock: u32,
    /// Mob Texture Memory: the decoded textures kept, bytes
    pub budget: usize,
}

impl MobTextures {
    pub fn open(root: &Path) -> Result<Self, Error> {
        let path = root.join(TEXTURES_PACK);
        let (header, base) = read_header(&path)?;
        let mut r = Reader::new(&header);
        r.tag("HZENTEX1")?;
        let n = r.len()?;
        let mut entries = Vec::with_capacity(n);
        let mut by_name = HashMap::with_capacity(n);
        for i in 0..n {
            by_name.insert(r.str()?, i as u32);
            entries.push(TexEntry { w: r.u16()?, h: r.u16()?, alpha: r.bool()?, off: r.u32()?, len: r.u32()? });
        }
        Ok(Self { path, base, entries, by_name, cache: HashMap::new(), bytes: 0, clock: 0, budget: TEXTURE_BUDGET })
    }
    /// The rect `mobs::render` maps a texture's UVs into: U 0..1, V
    /// 2 id..2 id + 1 (`Raster::mob_quads` reads the id back).
    pub fn rect(&self, name: &str) -> Option<[f32; 4]> {
        let id = *self.by_name.get(name)? as f32;
        Some([0.0, 2.0 * id, 1.0, 2.0 * id + 1.0])
    }
    /// A new frame: the textures drawn from now on are this frame's.
    pub fn begin_frame(&mut self) {
        self.clock += 1;
    }
    /// Decodes the textures `ids` not in yet; past the budget, drops the
    /// least recently drawn ones, never one of this frame's (a frame with
    /// more mobs than the budget holds keeps them all: re-reading them from
    /// flash every frame made 6 fps).
    pub fn load(&mut self, ids: &[u32]) {
        for &id in ids {
            if let Some(d) = self.cache.get_mut(&id) {
                d.used = self.clock;
                continue;
            }
            let Some(e) = self.entries.get(id as usize) else { continue };
            // read as it inflates, straight into the texture (no buffer of the
            // record: a 256x256 one is ~200 KB)
            let Ok((raw, mut z)) = inflate_record(&self.path, self.base, e.off, e.len) else { continue };
            let n = usize::from(e.w) * usize::from(e.h);
            if raw < n * 2 {
                continue;
            }
            // past the budget, room made first (before this one's block)
            while self.bytes + n * 3 > self.budget {
                let Some((&old, _)) = self.cache.iter().filter(|(_, d)| d.used != self.clock).min_by_key(|(_, d)| d.used) else { break };
                if let Some(d) = self.cache.remove(&old) {
                    self.bytes -= d.rgb.len() * 2 + d.alpha.map_or(0, |a| a.len());
                }
            }
            let mut rgb = vec![0u16; n];
            let mut piece = [0u8; 512];
            let mut ok = true;
            for out in rgb.chunks_mut(256) {
                let b = &mut piece[..out.len() * 2];
                if z.read_exact(b).is_err() {
                    ok = false;
                    break;
                }
                for (o, b) in out.iter_mut().zip(b.chunks_exact(2)) {
                    *o = u16::from_le_bytes([b[0], b[1]]);
                }
            }
            let alpha = if ok && e.alpha && raw >= n * 3 {
                let mut a = vec![0u8; n];
                ok = z.read_exact(&mut a).is_ok();
                Some(a)
            } else {
                None
            };
            if !ok {
                continue;
            }
            self.bytes += n * if alpha.is_some() { 3 } else { 2 };
            self.cache.insert(id, Decoded { rgb, alpha, used: self.clock });
        }
    }
    pub fn get(&self, id: u32) -> Option<crate::raster::EntityTexture<'_>> {
        let e = self.entries.get(id as usize)?;
        let d = self.cache.get(&id)?;
        Some(crate::raster::EntityTexture { w: usize::from(e.w), h: usize::from(e.h), rgb: &d.rgb, alpha: d.alpha.as_deref() })
    }
    /// Lets go of every decoded texture (a screen is open over the world:
    /// they are read again when the mobs are next drawn).
    pub fn clear(&mut self) {
        self.cache.clear();
        self.bytes = 0;
    }
    pub fn resident_bytes(&self) -> usize {
        self.bytes
    }
}

/// The texture ids a model's quads use (`MobTextures::rect`).
pub fn texture_ids(verts: &[horizon_motion_core::mesher::Vertex], out: &mut Vec<u32>) {
    for q in verts.chunks_exact(4) {
        let v = (q[0].uv[1] + q[1].uv[1] + q[2].uv[1] + q[3].uv[1]) * 0.25;
        if v >= 0.0 {
            let id = (v * 0.5) as u32;
            if !out.contains(&id) {
                out.push(id);
            }
        }
    }
}
