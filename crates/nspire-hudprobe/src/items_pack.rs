//! horizon-nspire: Horizon's item data for the calculator (`--items`), all
//! read with Horizon's own loaders: every item (max stack, the block it
//! places), every tool's mining speed and drop rule against every block
//! (`Items::mining_speed`, `correct_for_drops`), each block's drops by hand
//! and with a correct tool (`Items::block_drops_by_player`, the loot
//! tables), the crafting recipes (`crafting::Recipes`, shaped and
//! shapeless, tags expanded) and the creative tabs (`creative::Creative`).
//!
//! Format "HZITM002", little-endian, strings u16 length + UTF-8:
//! items: u32 n, per item: str id, u8 max stack, str block ("" none), u8 tool (255 none)
//! blocks: u32 n, str name each; tools: u32 n, per tool per block: u8 speed x10, u8 correct
//! drops: u32 n lists, each u8 n, (u16 item, u8 count); per block: u32 first
//!   state, u16 n (1: every state alike, else one per state), n x (u16 hand list, u16 tool list)
//! ingredients: u32 n, per one: u16 n, u16 items; recipes: u32 n, per recipe:
//!   u8 kind (0 shaped, 1 shapeless); shaped: u8 w, h, w*h u16 ingredient (0xFFFF none);
//!   shapeless: u8 n, u16 ingredients; then u16 result item, u8 count
//! tabs: u32 n, per tab: str id, str title, str icon, u8 top, u8 column,
//!   u8 flags (1 search, 2 inventory, 4 hotbar), u32 n, u16 items
use horizon_client::crafting::{Ingredient, Recipe, Recipes};
use horizon_client::creative::{Creative, Names};
use horizon_items::items::{ItemStack, Items};
use horizon_world::loot::PackOverlay;
use std::collections::HashMap;
use std::path::Path;

struct W(Vec<u8>);
impl W {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend(v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend(v.to_le_bytes());
    }
    fn str(&mut self, s: &str) {
        self.u16(s.len() as u16);
        self.0.extend(s.as_bytes());
    }
}

pub fn make(root: &Path, out: &Path) {
    let assets = horizon_client_render::assets::Assets::load(root).unwrap();
    let registry = assets.registry;
    let facts = horizon_items::blocks::BlockFacts::load(root, registry).unwrap();
    let items = Items::load(root, registry, &facts, &PackOverlay::NONE).unwrap();
    let recipes = Recipes::load(root, &items, &PackOverlay::NONE).unwrap();
    let mut w = W(b"HZITM003".to_vec());

    // items, in id order
    let mut ids: Vec<String> = Vec::new();
    for id in &items.registry_order {
        ids.push(id.to_string());
    }
    let index: HashMap<String, u16> = ids.iter().enumerate().map(|(i, s)| (s.clone(), i as u16)).collect();
    let tools: Vec<&String> = ids.iter().filter(|id| items.get(id).is_some_and(|i| !i.tool.is_empty())).collect();
    let tool_of: HashMap<&String, u8> = tools.iter().enumerate().map(|(i, t)| (*t, i as u8)).collect();
    w.u32(ids.len() as u32);
    for id in &ids {
        let info = items.get(id);
        w.str(id);
        w.u8(info.map_or(64, |i| i.max_stack.min(255) as u8));
        let block = info.and_then(|i| i.block).and_then(|b| registry.state(b)).map_or(String::new(), |s| s.name.as_str().to_string());
        w.str(&block);
        w.u8(tool_of.get(id).copied().unwrap_or(255));
    }
    // blocks: every block's default state
    let mut blocks: Vec<String> = Vec::new();
    for i in 0..registry.len() as u32 {
        let name = registry.state(horizon_world::registry::BlockStateId(i)).unwrap().name.as_str();
        if blocks.last().map(String::as_str) != Some(name) && !blocks.iter().rev().take(4).any(|b| b == name) {
            blocks.push(name.to_string());
        }
    }
    blocks.sort();
    blocks.dedup();
    w.u32(blocks.len() as u32);
    for b in &blocks {
        w.str(b);
    }
    let stack = |id: &str| ItemStack { item: id.into(), count: 1, damage: 0, extra: None };
    w.u32(tools.len() as u32);
    for t in &tools {
        let held = stack(t);
        for b in &blocks {
            w.u8((items.mining_speed(Some(&held), b) * 10.0).round().clamp(0.0, 255.0) as u8);
            w.u8(items.correct_for_drops(Some(&held), b) as u8);
        }
    }
    // drops: by hand, and with the first correct tool (if any needs one),
    // for every state of the block (a door's upper half drops nothing, a
    // ripe crop more than a young one). Each block's states roll the same
    // dice (a random seeded by the block's name), so they differ only where
    // the loot tables look at the state.
    let mut by_block: HashMap<&str, Vec<u32>> = HashMap::new();
    for id in 0..registry.len() as u32 {
        let st = registry.state(horizon_world::registry::BlockStateId(id)).unwrap();
        by_block.entry(st.name.as_str()).or_default().push(id);
    }
    let mut lists: Vec<Vec<(u16, u8)>> = Vec::new();
    let mut list_of: HashMap<Vec<(u16, u8)>, u16> = HashMap::new();
    let mut per_block: Vec<(u32, Vec<[u16; 2]>)> = Vec::new();
    let (mut varying, mut varying_states) = (0, 0);
    for b in &blocks {
        let correct = tools.iter().map(|t| stack(t)).find(|t| items.correct_for_drops(Some(t), b));
        let seed = b.bytes().fold(0i64, |h, c| h.wrapping_mul(31).wrapping_add(i64::from(c)));
        let states = by_block.get(b.as_str()).cloned().unwrap_or_default();
        let mut pairs = Vec::new();
        for &id in &states {
            let mut pair = [0u16; 2];
            for (k, held) in [None, correct.as_ref()].into_iter().enumerate() {
                let mut random = horizon_core::random::LegacyRandom::new(seed);
                let got = items.block_drops_by_player(registry, horizon_world::registry::BlockStateId(id), held, &[], &mut random);
                let got: Vec<(u16, u8)> = got.iter().filter_map(|s| Some((*index.get(&*s.item)?, s.count.min(255) as u8))).collect();
                let n = lists.len() as u16;
                pair[k] = *list_of.entry(got.clone()).or_insert_with(|| {
                    lists.push(got);
                    n
                });
            }
            pairs.push(pair);
        }
        let first = states.first().copied().unwrap_or(0);
        if pairs.iter().all(|p| *p == pairs[0]) {
            pairs.truncate(1);
        } else {
            varying += 1;
            varying_states += pairs.len();
        }
        per_block.push((first, pairs));
    }
    w.u32(lists.len() as u32);
    for l in &lists {
        w.u8(l.len() as u8);
        for &(i, c) in l {
            w.u16(i);
            w.u8(c);
        }
    }
    for (first, pairs) in &per_block {
        w.u32(*first);
        w.u16(pairs.len() as u16);
        for p in pairs {
            w.u16(p[0]);
            w.u16(p[1]);
        }
    }
    eprintln!("drops: {} lists; {varying} blocks drop by state ({varying_states} states)", lists.len());
    // recipes: shaped and shapeless crafting
    let mut ingredients: Vec<Vec<u16>> = Vec::new();
    let mut ing_index: HashMap<Vec<u16>, u16> = HashMap::new();
    let mut ing = |i: &Ingredient| -> u16 {
        let mut list: Vec<u16> = i.1.iter().filter_map(|id| index.get(id).copied()).collect();
        list.sort();
        let n = ingredients.len() as u16;
        *ing_index.entry(list.clone()).or_insert_with(|| {
            ingredients.push(list);
            n
        })
    };
    let mut rec = W(Vec::new());
    let mut n_recipes = 0u32;
    for (_, r) in &recipes.crafting {
        let (kind_body, result) = match r {
            Recipe::Shaped { width, height, cells, result } => {
                let mut b = W(vec![0, *width as u8, *height as u8]);
                for c in cells {
                    b.u16(c.as_ref().map_or(0xFFFF, |c| ing(c)));
                }
                (b.0, result)
            }
            Recipe::Shapeless { ingredients: list, result } => {
                let mut b = W(vec![1, list.len() as u8]);
                for c in list {
                    b.u16(ing(c));
                }
                (b.0, result)
            }
            Recipe::Special(_) => continue,
        };
        let Some(item) = result.item.as_deref().and_then(|i| index.get(i)) else { continue };
        rec.0.extend(kind_body);
        rec.u16(*item);
        rec.u8(result.count.min(255) as u8);
        n_recipes += 1;
    }
    w.u32(ingredients.len() as u32);
    for list in &ingredients {
        w.u16(list.len() as u16);
        list.iter().for_each(|i| w.u16(*i));
    }
    w.u32(n_recipes);
    w.0.extend(rec.0);
    // the creative tabs
    let mut creative = Creative::load(root).unwrap();
    let names = Names::load(root);
    let headers = creative.tab_headers();
    w.u32(headers.len() as u32);
    for (t, h) in headers.iter().enumerate() {
        creative.select(t);
        // each entry: its item and its data components (network NBT, empty for none)
        let list: Vec<(u16, Vec<u8>)> = creative
            .items(&names)
            .iter()
            .filter_map(|s| {
                let i = index.get(&*s.item).copied()?;
                let c = horizon_items::item_data::encode_components(s)
                    .and_then(|t| horizon_world::nbt::write_network(&t, horizon_world::nbt::Limits::default()).ok())
                    .unwrap_or_default();
                Some((i, c))
            })
            .collect();
        w.str(&h.id);
        w.str(&h.title);
        w.str(&h.icon);
        w.u8(h.top as u8);
        w.u8(h.column as u8);
        w.u8(h.search as u8 | (h.inventory as u8) << 1 | (h.hotbar as u8) << 2);
        w.u32(list.len() as u32);
        for (i, c) in &list {
            w.u16(*i);
            w.u16(c.len() as u16);
            w.0.extend(c);
        }
    }
    std::fs::write(out, &w.0).unwrap();
    println!(
        "items pack: {} items, {} tools x {} blocks, {} recipes ({} ingredient sets), {} creative tabs, {:.2} MB",
        ids.len(),
        tools.len(),
        blocks.len(),
        n_recipes,
        ingredients.len(),
        headers.len(),
        w.0.len() as f64 / 1e6
    );
}
