//! Enchanting and the anvil: Horizon's `Enchantments` (horizon-items) and
//! the workstation rules of horizon-client's `stations.rs` (vanilla's
//! `EnchantmentMenu.slotsChanged` / `clickMenuButton` and
//! `AnvilMenu.createResult`), copied here as they are (that module also
//! loads brewing, trades and banners the port has no room for).
//!
//! The data: `nspire-enchant.json`, what `Enchantments::load` reads cut to
//! enchanting's (the enchantments, their tags, the items with enchanting
//! components, the item tags they name, the damageable items' durability),
//! read only while an enchanting table or anvil is open; and
//! `nspire-enchant-names.json` (the tooltip order, the curses, each
//! enchantment's top level, the items' rarity), kept for the tooltips.
use horizon_core::random::{LegacyRandom, RandomSource};
use horizon_motion_core::enchant::Enchantments;
use horizon_motion_core::item_data::{self, Levels};
use horizon_motion_core::items::{ItemStack, Items};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

pub const DATA: &str = "nspire-enchant.json";
pub const NAMES: &str = "nspire-enchant-names.json";

/// What the tooltips need of the enchantments, always in memory.
#[derive(Default)]
pub struct Names {
    /// `#minecraft:tooltip_order`
    pub order: Vec<String>,
    pub curses: HashSet<String>,
    pub max_level: HashMap<String, u32>,
    /// the items whose rarity isn't common
    pub rarity: HashMap<String, String>,
    /// `enchantment_glint_override`
    pub glint: HashSet<String>,
    /// the blocks of `#enchantment_power_provider` (bookshelves) and of
    /// `#enchantment_power_transmitter` (what may stand between)
    pub power_provider: HashSet<String>,
    pub power_transmitter: HashSet<String>,
}
impl Names {
    pub fn load(root: &Path) -> Self {
        let Ok(text) = horizon_core::nspire_fs::read_to_string(&root.join(NAMES)) else { return Self::default() };
        let Ok(v) = serde_json::from_str::<Value>(&text) else { return Self::default() };
        let list = |v: &Value| v.as_array().map_or_else(Vec::new, |a| a.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect::<Vec<_>>());
        Self {
            order: list(&v["order"]),
            curses: list(&v["curses"]).into_iter().collect(),
            max_level: v["max_level"].as_object().map_or_else(HashMap::new, |o| o.iter().map(|(k, n)| (k.clone(), n.as_u64().unwrap_or(1) as u32)).collect()),
            rarity: v["rarity"].as_object().map_or_else(HashMap::new, |o| o.iter().filter_map(|(k, r)| Some((k.clone(), r.as_str()?.to_owned()))).collect()),
            glint: list(&v["glint"]).into_iter().collect(),
            power_provider: list(&v["power_provider"]).into_iter().collect(),
            power_transmitter: list(&v["power_transmitter"]).into_iter().collect(),
        }
    }
    /// `Enchantments::tooltip`'s order: `#tooltip_order` first, then the rest.
    pub fn ordered<'a>(&self, levels: &'a [(Arc<str>, u32)]) -> Vec<&'a (Arc<str>, u32)> {
        let mut out: Vec<&(Arc<str>, u32)> = Vec::new();
        for id in &self.order {
            out.extend(levels.iter().filter(|(e, _)| &**e == id.as_str()));
        }
        out.extend(levels.iter().filter(|(e, _)| !self.order.iter().any(|o| o.as_str() == &**e)));
        out
    }
}

/// The enchantment registry and the item table enchanting reads.
pub struct Data {
    pub enchantments: Arc<Enchantments>,
    pub items: Items,
}
impl Data {
    pub fn load(root: &Path) -> Option<Self> {
        let text = horizon_core::nspire_fs::read_to_string(&root.join(DATA)).ok()?;
        let v: Value = serde_json::from_str(&text).ok()?;
        drop(text);
        let enchantments = Arc::new(Enchantments::nspire_from_json(&v));
        let item_tags = v["item_tags"].as_object().map_or_else(HashMap::new, |o| {
            o.iter().map(|(k, l)| (k.clone(), l.as_array().map_or_else(HashSet::new, |a| a.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect()))).collect()
        });
        let damage: Vec<(String, u32)> = v["max_damage"].as_object().map_or_else(Vec::new, |o| o.iter().map(|(k, n)| (k.clone(), n.as_u64().unwrap_or(0) as u32)).collect());
        let items = Items::nspire_minimal(item_tags, &damage, enchantments.clone());
        Some(Self { enchantments, items })
    }
}

/// PC side: the two files from Horizon's resources at `res` into `out`.
#[cfg(not(target_os = "horizon"))]
pub fn make(res: &Path, out: &Path) -> Result<String, Box<dyn std::error::Error>> {
    use serde_json::{Map, json};
    let data = res.join("data/minecraft");
    // a tag folder as `read_tag_dir` reads it: name -> its values
    fn tags(dir: &Path) -> Map<String, Value> {
        fn walk(dir: &Path, base: &Path, out: &mut Map<String, Value>) {
            let Ok(entries) = std::fs::read_dir(dir) else { return };
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, base, out);
                } else if p.extension().is_some_and(|x| x == "json")
                    && let (Ok(rel), Ok(bytes)) = (p.strip_prefix(base), std::fs::read(&p))
                    && let Ok(v) = serde_json::from_slice::<Value>(&bytes)
                {
                    let name = format!("minecraft:{}", rel.with_extension("").to_string_lossy().replace('\\', "/"));
                    let values: Vec<Value> = v["values"].as_array().into_iter().flatten().filter_map(|e| e.as_str().or_else(|| e["id"].as_str()).map(|s| Value::String(s.to_owned()))).collect();
                    out.insert(name, Value::Array(values));
                }
            }
        }
        let mut out = Map::new();
        walk(dir, dir, &mut out);
        out
    }
    let ench_tags = tags(&data.join("tags/enchantment"));
    let mut files = Map::new();
    for e in std::fs::read_dir(data.join("enchantment"))?.flatten() {
        let p = e.path();
        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
            files.insert(format!("minecraft:{stem}"), serde_json::from_slice(&std::fs::read(&p)?)?);
        }
    }
    let lang_all: Map<String, Value> = serde_json::from_slice(&std::fs::read(res.join("assets/minecraft/lang/en_us.json"))?)?;
    let lang: Map<String, Value> = lang_all.into_iter().filter(|(k, _)| k.starts_with("enchantment.")).collect();
    let defaults = horizon_world::item_defaults::read(res)?;
    let keep = ["minecraft:enchantable", "minecraft:repairable", "minecraft:enchantment_glint_override", "minecraft:rarity"];
    let mut items = Map::new();
    let mut rarity = Map::new();
    let mut glint = Vec::new();
    for (id, c) in &defaults {
        let mut kept = Map::new();
        for k in keep {
            if let Some(v) = c.get(k).filter(|v| k != "minecraft:rarity" || v.as_str() != Some("common")) {
                kept.insert(k.to_owned(), v.clone());
            }
        }
        if let Some(r) = c["minecraft:rarity"].as_str().filter(|r| *r != "common") {
            rarity.insert(id.clone(), Value::String(r.to_owned()));
        }
        if c["minecraft:enchantment_glint_override"].as_bool() == Some(true) {
            glint.push(Value::String(id.clone()));
        }
        if !kept.is_empty() {
            items.insert(id.clone(), Value::Object(kept));
        }
    }
    // the item tags enchanting names (supported, primary, repair items), expanded
    let assets = horizon_render_core::assets::Assets::load(res)?;
    let facts = horizon_motion_core::blocks::BlockFacts::load(res, assets.registry)?;
    let all = Items::load(res, assets.registry, &facts, &horizon_world::loot::PackOverlay::NONE)?;
    let mut named: HashSet<String> = HashSet::new();
    let mut note = |v: &Value| {
        let list: Vec<&str> = match v {
            Value::String(s) => vec![s.as_str()],
            Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
            _ => vec![],
        };
        for s in list {
            if let Some(t) = s.strip_prefix('#') {
                named.insert(t.to_owned());
            }
        }
    };
    for f in files.values() {
        note(&f["supported_items"]);
        note(&f["primary_items"]);
    }
    for c in items.values() {
        note(&c["minecraft:repairable"]["items"]);
    }
    let mut item_tags = Map::new();
    for t in &named {
        let mut members: Vec<&String> = all.item_tags.get(t).map(|s| s.iter().collect()).unwrap_or_default();
        members.sort();
        item_tags.insert(t.clone(), json!(members));
    }
    let mut damage = Map::new();
    for (id, i) in &all.items {
        if i.max_damage > 0 {
            damage.insert(id.to_string(), json!(i.max_damage));
        }
    }
    // the tooltips' names file
    let mut order = Vec::new();
    {
        let raw: HashMap<String, Vec<String>> = ench_tags.iter().map(|(k, v)| (k.clone(), v.as_array().into_iter().flatten().filter_map(|s| s.as_str().map(str::to_owned)).collect())).collect();
        fn expand(name: &str, raw: &HashMap<String, Vec<String>>, out: &mut Vec<String>, depth: u32) {
            if depth > 16 {
                return;
            }
            for v in raw.get(name).into_iter().flatten() {
                match v.strip_prefix('#') {
                    Some(t) => expand(t, raw, out, depth + 1),
                    None if !out.contains(v) => out.push(v.clone()),
                    None => {}
                }
            }
        }
        expand("minecraft:tooltip_order", &raw, &mut order, 0);
        let mut curses = Vec::new();
        expand("minecraft:curse", &raw, &mut curses, 0);
        let max: Map<String, Value> = files.iter().map(|(k, f)| (k.clone(), json!(f["max_level"].as_u64().unwrap_or(1)))).collect();
        let block_tag = |t: &str| -> Vec<String> {
            let mut v: Vec<String> = all.block_tags.get(t).map(|s| s.iter().cloned().collect()).unwrap_or_default();
            v.sort();
            v
        };
        let names = json!({"order": order, "curses": curses, "max_level": max, "rarity": rarity, "glint": glint,
            "power_provider": block_tag("minecraft:enchantment_power_provider"), "power_transmitter": block_tag("minecraft:enchantment_power_transmitter")});
        std::fs::write(out.join(NAMES), serde_json::to_vec(&names)?)?;
    }
    let doc = json!({"tags": ench_tags, "enchantments": files, "lang": lang, "items": items, "item_tags": item_tags, "max_damage": damage});
    let bytes = serde_json::to_vec(&doc)?;
    std::fs::write(out.join(DATA), &bytes)?;
    Ok(format!("enchanting data: {} KB ({} enchantments, {} items, {} item tags)", bytes.len() >> 10, doc["enchantments"].as_object().map_or(0, |o| o.len()), doc["items"].as_object().map_or(0, |o| o.len()), named.len()))
}

// ------------------------------------------- horizon-client stations.rs

/// The bookshelves an enchanting table counts (`EnchantingTableBlock.BOOKSHELF_OFFSETS`).
pub fn bookshelf_offsets() -> Vec<[i32; 3]> {
    let mut v = Vec::new();
    for x in -2i32..=2 {
        for z in -2i32..=2 {
            if x.abs() == 2 || z.abs() == 2 {
                for y in 0..=1 {
                    v.push([x, y, z]);
                }
            }
        }
    }
    v
}
/// The three offers of `EnchantmentMenu.slotsChanged`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EnchantOffers {
    pub costs: [i32; 3],
    /// Shown clue: enchantment and level (`enchantClue` / `levelClue`).
    pub clues: [Option<(Arc<str>, u32)>; 3],
}
/// `EnchantmentMenu.getEnchantmentList`.
pub fn enchantment_list(e: &Enchantments, items: &Items, seed: i32, slot: usize, cost: i32, item: &str) -> Levels {
    let mut random = LegacyRandom::new(i64::from(seed.wrapping_add(slot as i32)));
    let pool = e.tag("minecraft:in_enchanting_table").to_vec();
    let mut list = e.select(items, &mut random, item, cost, &pool);
    if item == "minecraft:book" && list.len() > 1 {
        let i = random.next_int_bound(list.len() as i32).unwrap_or(0) as usize;
        list.remove(i);
    }
    list
}
/// `EnchantmentMenu.slotsChanged` for an enchantable item.
pub fn enchant_offers(e: &Enchantments, items: &Items, seed: i32, bookcases: i32, stack: Option<&ItemStack>) -> EnchantOffers {
    let mut offers = EnchantOffers::default();
    let Some(stack) = stack else { return offers };
    // ItemStack.isEnchantable: enchantable component and no enchantments yet.
    if e.enchantable(&stack.item) == 0 || !stack.enchantments().is_empty() {
        return offers;
    }
    let mut random = LegacyRandom::new(i64::from(seed));
    for i in 0..3 {
        offers.costs[i] = e.enchantment_cost(&mut random, i, bookcases, &stack.item);
        if offers.costs[i] < i as i32 + 1 {
            offers.costs[i] = 0;
        }
    }
    for i in 0..3 {
        if offers.costs[i] > 0 {
            // getEnchantmentList reseeds the menu random; the clue draws continue from it.
            let mut list_random = LegacyRandom::new(i64::from(seed.wrapping_add(i as i32)));
            let pool = e.tag("minecraft:in_enchanting_table").to_vec();
            let mut list = e.select(items, &mut list_random, &stack.item, offers.costs[i], &pool);
            if &*stack.item == "minecraft:book" && list.len() > 1 {
                let r = list_random.next_int_bound(list.len() as i32).unwrap_or(0) as usize;
                list.remove(r);
            }
            if !list.is_empty() {
                let pick = list_random.next_int_bound(list.len() as i32).unwrap_or(0) as usize;
                offers.clues[i] = Some(list[pick].clone());
            }
        }
    }
    offers
}
/// `EnchantmentMenu.clickMenuButton` result: the enchanted item, or None.
pub fn apply_enchantment(e: &Enchantments, items: &Items, seed: i32, slot: usize, cost: i32, stack: &ItemStack) -> Option<ItemStack> {
    let list = enchantment_list(e, items, seed, slot, cost, &stack.item);
    if list.is_empty() {
        return None;
    }
    let mut out = if &*stack.item == "minecraft:book" { stack.transmute("minecraft:enchanted_book", stack.count) } else { stack.clone() };
    for (id, level) in list {
        out.enchant(&id, level);
    }
    Some(out)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnvilResult {
    pub result: Option<ItemStack>,
    /// Level cost (the `cost` data slot).
    pub cost: i32,
    /// Material items consumed from the second slot on take.
    pub repair_item_count_cost: u32,
    pub only_renaming: bool,
}
/// `ItemStack.isDamageableItem`: durability, and not `minecraft:unbreakable`.
pub fn is_damageable(items: &Items, stack: &ItemStack) -> bool {
    items.get(&stack.item).is_some_and(|i| i.max_damage > 0) && stack.data().is_none_or(|d| d.other("minecraft:unbreakable").is_none())
}
fn max_damage(items: &Items, stack: &ItemStack) -> i32 {
    items.get(&stack.item).map_or(0, |i| i.max_damage as i32)
}
/// `ItemStack.isValidRepairItem`.
pub fn is_valid_repair_item(e: &Enchantments, items: &Items, stack: &ItemStack, material: &ItemStack) -> bool {
    e.props(&stack.item).is_some_and(|p| Enchantments::item_in(items, &p.repairable, &material.item))
}
/// `AnvilMenu.calculateIncreasedRepairCost`.
pub fn increased_repair_cost(cost: u32) -> u32 {
    (u64::from(cost) * 2 + 1).min(i32::MAX as u64) as u32
}
/// `AnvilMenu.createResult`. `name` is the rename box text (None = untouched).
pub fn anvil_result(e: &Enchantments, items: &Items, input: Option<&ItemStack>, addition: Option<&ItemStack>, name: Option<&str>, hover_name: &str, creative: bool) -> AnvilResult {
    let fail = AnvilResult::default();
    let Some(input) = input else { return fail };
    let mut result = input.clone();
    let mut enchantments: Levels = input.crafting_enchantments().to_vec();
    let mut price: i64 = 0;
    let tax: i64 = i64::from(input.repair_cost()) + i64::from(addition.map_or(0, ItemStack::repair_cost));
    let mut repair_item_count_cost = 0;
    let mut naming_cost = 0;
    if let Some(addition) = addition {
        let using_book = &*addition.item == "minecraft:enchanted_book" || !addition.stored_enchantments().is_empty();
        if is_damageable(items, &result) && is_valid_repair_item(e, items, input, addition) {
            let max = max_damage(items, &result);
            let mut repair = (result.damage as i32).min(max / 4);
            if repair <= 0 {
                return fail;
            }
            let mut count = 0;
            while repair > 0 && count < addition.count {
                result.damage = (result.damage as i32 - repair) as u32;
                price += 1;
                repair = (result.damage as i32).min(max / 4);
                count += 1;
            }
            repair_item_count_cost = count;
        } else {
            if !using_book && (result.item != addition.item || !is_damageable(items, &result)) {
                return fail;
            }
            if is_damageable(items, &result) && !using_book {
                let max = max_damage(items, &result);
                let remaining1 = max - input.damage as i32;
                let remaining2 = max_damage(items, addition) - addition.damage as i32;
                let additional = remaining2 + max * 12 / 100;
                let remaining = remaining1 + additional;
                let damage = (max - remaining).max(0);
                if damage < result.damage as i32 {
                    result.damage = damage as u32;
                    price += 2;
                }
            }
            let mut any_compatible = false;
            let mut any_incompatible = false;
            for (id, level) in addition.crafting_enchantments() {
                let current = enchantments.iter().find(|(x, _)| x == id).map_or(0, |(_, l)| *l);
                let mut level = if current == *level { level + 1 } else { (*level).max(current) };
                let Some(def) = e.get(id) else { continue };
                let mut compatible = e.can_enchant(items, id, &input.item);
                if creative || &*input.item == "minecraft:enchanted_book" {
                    compatible = true;
                }
                for (other, _) in &enchantments {
                    if other != id && !e.compatible(id, other) {
                        compatible = false;
                        price += 1;
                    }
                }
                if !compatible {
                    any_incompatible = true;
                } else {
                    any_compatible = true;
                    level = level.min(def.max_level);
                    item_data::set_level(&mut enchantments, id, level);
                    let mut fee = def.anvil_cost as i64;
                    if using_book {
                        fee = (fee / 2).max(1);
                    }
                    price += fee * i64::from(level);
                    if input.count > 1 {
                        price = 40;
                    }
                }
            }
            if any_incompatible && !any_compatible {
                return fail;
            }
        }
    }
    match name {
        Some(n) if !n.trim().is_empty() => {
            if n != hover_name {
                naming_cost = 1;
                price += 1;
                result.data_mut().custom_name = Some(horizon_world::nbt::Tag::String(n.into()));
            }
        }
        _ => {
            if input.custom_name().is_some() {
                naming_cost = 1;
                price += 1;
                result.data_mut().custom_name = None;
            }
        }
    }
    let mut cost = if price <= 0 { 0 } else { (tax + price).clamp(0, i64::from(i32::MAX)) as i32 };
    let mut out = (price > 0).then_some(result);
    let mut only_renaming = false;
    if naming_cost == price && naming_cost > 0 {
        if cost >= 40 {
            cost = 39;
        }
        only_renaming = true;
    }
    if cost >= 40 && !creative {
        out = None;
    }
    if let Some(r) = out.as_mut() {
        let mut base = r.repair_cost().max(addition.map_or(0, ItemStack::repair_cost));
        if naming_cost != price || naming_cost == 0 {
            base = increased_repair_cost(base);
        }
        r.data_mut().repair_cost = base;
        r.set_crafting_enchantments(enchantments);
        r.tidy();
    }
    AnvilResult { result: out, cost, repair_item_count_cost, only_renaming }
}
