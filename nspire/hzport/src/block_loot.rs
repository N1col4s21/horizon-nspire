//! The blocks' loot tables (`minecraft:blocks/*`), rolled as Horizon's
//! `Items::block_drops_by_player` / `block_drops_exploded` roll them: Silk
//! Touch, Fortune (`apply_bonus`), shears, `table_bonus` (a leaf's sapling
//! chance), `survives_explosion`, `explosion_decay`, the block's state.
//!
//! `nspire-blockloot.pack` (written on the PC by `make`): a record a table,
//! each the table and the item and block tags it names. Only the table of
//! the block that breaks is read, into a small `Items` holding just it.
use crate::scene::Error;
use horizon_core::pack::{Reader, Writer};
use horizon_motion_core::items::{ItemStack, Items};
use horizon_world::registry::{BlockRegistry, BlockStateId};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const FILE: &str = "nspire-blockloot.pack";

pub struct BlockLoot {
    path: PathBuf,
    base: u64,
    /// the tables' names, sorted, and each one's record span
    names: Vec<(Box<str>, u32, u32)>,
    /// the last tables read (a vein of ore is one table, broken over and over)
    recent: Vec<(Box<str>, Items)>,
    sequences: horizon_motion_core::random_sequences::RandomSequences,
    seed: i64,
}

/// The tags a table names (`"#minecraft:..."`).
fn named_tags(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find("\"#") {
        rest = &rest[i + 2..];
        if let Some(end) = rest.find('"') {
            out.push(rest[..end].to_string());
            rest = &rest[end..];
        }
    }
    out
}

/// PC side: every block loot table, with the tags it names.
pub fn make(items: &Items, out: &Path) -> Result<(usize, usize), Error> {
    let mut names: Vec<&String> = items.nspire_loot().keys().filter(|k| k.contains(":blocks/")).collect();
    names.sort();
    let mut header = Writer::new();
    header.tag("HZBLOOT1");
    header.len(names.len());
    let mut records = Vec::with_capacity(names.len());
    let mut off = 0u32;
    for name in &names {
        let table = &items.nspire_loot()[*name];
        let text = table.to_string();
        let tags = named_tags(&text);
        let set = |m: &HashMap<String, HashSet<String>>| {
            let mut o = serde_json::Map::new();
            for t in &tags {
                if let Some(v) = m.get(t) {
                    let mut v: Vec<&String> = v.iter().collect();
                    v.sort();
                    o.insert(t.clone(), serde_json::json!(v));
                }
            }
            Value::Object(o)
        };
        let record = serde_json::json!({ "table": table, "item_tags": set(&items.item_tags), "block_tags": set(&items.block_tags) });
        let z = crate::mobs::deflate(&serde_json::to_vec(&record)?);
        header.str(name);
        header.u32(off);
        header.u32(z.len() as u32);
        off += z.len() as u32;
        records.push(z);
    }
    let bytes = crate::mobs::write_records(out, header, &records)?;
    Ok((names.len(), bytes))
}

impl BlockLoot {
    pub fn open(root: &Path, seed: i64) -> Result<Self, Error> {
        let path = root.join(FILE);
        let (header, base) = crate::mobs::read_header(&path)?;
        let mut r = Reader::new(&header);
        r.tag("HZBLOOT1")?;
        let n = r.len()?;
        let mut names = Vec::with_capacity(n);
        for _ in 0..n {
            names.push((r.str()?.into_boxed_str(), r.u32()?, r.u32()?));
        }
        Ok(Self { path, base, names, recent: Vec::new(), sequences: Default::default(), seed })
    }

    fn has(&self, name: &str) -> Option<usize> {
        self.names.binary_search_by(|(n, _, _)| (**n).cmp(name)).ok()
    }

    /// `Items::block_loot_table`: the block's own table, else its standing
    /// variant's (`Blocks.wallVariant`).
    fn table_of(&self, block: &str) -> Option<usize> {
        let (namespace, name) = block.split_once(':').unwrap_or(("minecraft", block));
        if let Some(i) = self.has(&format!("{namespace}:blocks/{name}")) {
            return Some(i);
        }
        let standing = name.replacen("_wall_", "_", 1);
        let standing = standing.strip_prefix("wall_").unwrap_or(&standing);
        let standing = standing.replacen("wall_", "", 1);
        self.has(&format!("{namespace}:blocks/{standing}"))
    }

    /// The `Items` holding table `i` (read when it isn't one of the recent).
    fn items(&mut self, i: usize) -> Option<&Items> {
        let name = self.names[i].0.clone();
        if let Some(k) = self.recent.iter().position(|(n, _)| *n == name) {
            let e = self.recent.remove(k);
            self.recent.push(e);
        } else {
            let (_, off, len) = self.names[i];
            let bytes = crate::mobs::read_record(&self.path, self.base, off, len).ok()?;
            let mut v: Value = serde_json::from_slice(&bytes).ok()?;
            let tags = |v: &Value| -> HashMap<String, HashSet<String>> {
                v.as_object().into_iter().flatten().map(|(k, l)| (k.clone(), l.as_array().into_iter().flatten().filter_map(|s| s.as_str().map(str::to_string)).collect())).collect()
            };
            let item_tags = tags(&v["item_tags"]);
            let mut items = Items::nspire_minimal(item_tags, &[], Arc::new(Default::default()));
            items.block_tags = tags(&v["block_tags"]);
            items.nspire_set_loot(HashMap::from([(name.to_string(), v["table"].take())]));
            if self.recent.len() >= 4 {
                self.recent.remove(0);
            }
            self.recent.push((name, items));
        }
        self.recent.last().map(|(_, it)| it)
    }

    /// `Block.getDrops` for a block the player breaks with `held`
    /// (`block_loot_at`: the table's random sequence, else the level's
    /// random). None: the block has no table here.
    pub fn player_drops(&mut self, registry: &BlockRegistry, state: u32, block: &str, held: Option<&ItemStack>, level: &mut horizon_core::random::LegacyRandom) -> Option<Vec<ItemStack>> {
        self.drops(registry, state, block, held, level, None)
    }

    /// The drops of a block an explosion of `radius` destroys
    /// (`DESTROY_WITH_DECAY`: `survives_explosion` and `explosion_decay`).
    pub fn exploded_drops(&mut self, registry: &BlockRegistry, state: u32, block: &str, radius: f32, level: &mut horizon_core::random::LegacyRandom) -> Option<Vec<ItemStack>> {
        self.drops(registry, state, block, None, level, Some(radius))
    }

    fn drops(&mut self, registry: &BlockRegistry, state: u32, block: &str, held: Option<&ItemStack>, level: &mut horizon_core::random::LegacyRandom, explosion: Option<f32>) -> Option<Vec<ItemStack>> {
        let i = self.table_of(block)?;
        let seed = self.seed;
        // (the sequences live beside the tables: split the borrow)
        let mut sequences = std::mem::take(&mut self.sequences);
        let items = self.items(i);
        let out = items.map(|items| {
            let name = items.nspire_loot().keys().next().cloned().unwrap_or_default();
            let seq = items.nspire_loot().get(&name).and_then(|t| t.get("random_sequence")).and_then(Value::as_str).map(str::to_string);
            let by_player = explosion.is_none();
            match seq {
                Some(seq) => items.block_drops_exploded(registry, BlockStateId(state), held, &[], sequences.get(&seq, seed), None, explosion, by_player),
                None => items.block_drops_exploded(registry, BlockStateId(state), held, &[], level, None, explosion, by_player),
            }
        });
        self.sequences = sequences;
        out
    }
}
