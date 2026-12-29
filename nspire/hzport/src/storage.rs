//! What blocks hold (`BaseContainerBlockEntity`): chests, trapped and copper
//! chests, barrels, shulker boxes (27 slots), hoppers (5), dispensers and
//! droppers (9), the ender chest (the player's own 27, wherever it is), and
//! the furnace, smoker and blast furnace (input, fuel, result, cooking as
//! `AbstractFurnaceBlockEntity.serverTick`: horizon-client furnace.rs over
//! `nspire-cooking.json`, tools/cooking_data.py). Kept by position, saved
//! with the dimension (`storage.tns`, NBT: the items with their data).
use crate::items::{ItemDb, Stack};
use horizon_world::nbt::{self, JavaString, Limits, NamedTag, Tag};
use std::collections::HashMap;
use std::path::Path;

pub const FILE: &str = "storage.tns";
pub const COOKING: &str = "nspire-cooking.json";
/// The ender chest's inventory is kept under this position.
const ENDER: [i32; 3] = [i32::MIN, i32::MIN, i32::MIN];

/// What a block's screen is: its slots and its look.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Holder {
    /// 27 slots (`ChestMenu.threeRows`): chests, barrels, shulker boxes, the ender chest
    Chest,
    Hopper,
    /// dispensers and droppers (3x3)
    Dispenser,
    /// 0 furnace, 1 smoker, 2 blast furnace
    Furnace(u8),
}

impl Holder {
    pub fn of(block: &str) -> Option<Self> {
        let b = block.strip_prefix("minecraft:").unwrap_or(block);
        let b = b.strip_prefix("waxed_").unwrap_or(b);
        Some(match b {
            "chest" | "trapped_chest" | "barrel" | "ender_chest" => Holder::Chest,
            _ if b.ends_with("copper_chest") || b.ends_with("shulker_box") => Holder::Chest,
            "hopper" => Holder::Hopper,
            "dispenser" | "dropper" => Holder::Dispenser,
            "furnace" => Holder::Furnace(0),
            "smoker" => Holder::Furnace(1),
            "blast_furnace" => Holder::Furnace(2),
            _ => return None,
        })
    }
    pub fn slots(self) -> usize {
        match self {
            Holder::Chest => 27,
            Holder::Hopper => 5,
            Holder::Dispenser => 9,
            Holder::Furnace(_) => 3,
        }
    }
    /// The menu's title (`getDefaultName`).
    pub fn title(block: &str, double: bool) -> &'static str {
        let b = block.strip_prefix("minecraft:").unwrap_or(block);
        let b = b.strip_prefix("waxed_").unwrap_or(b);
        match b {
            _ if double => "container.chestDouble",
            "barrel" => "container.barrel",
            "ender_chest" => "container.enderchest",
            "hopper" => "container.hopper",
            "dispenser" => "container.dispenser",
            "dropper" => "container.dropper",
            "furnace" => "container.furnace",
            "smoker" => "container.smoker",
            "blast_furnace" => "container.blast_furnace",
            _ if b.ends_with("shulker_box") => "container.shulkerBox",
            _ => "container.chest",
        }
    }
}

/// `AbstractFurnaceBlockEntity`'s fields.
#[derive(Clone, Debug, Default)]
pub struct Furnace {
    pub kind: u8,
    /// input, fuel, result
    pub items: [Option<Stack>; 3],
    pub lit_remaining: i32,
    pub lit_total: i32,
    pub cooking_timer: i32,
    pub cooking_total: i32,
    pub speed: f32,
    /// the experience owed for what it made (paid when the result is taken)
    pub xp: f32,
}

/// A cooking recipe: what it takes, gives, how long, what it pays.
struct Recipe {
    kind: String,
    inputs: Vec<String>,
    result: String,
    count: u8,
    time: u32,
    xp: f32,
}

#[derive(Default)]
pub struct Cooking {
    recipes: Vec<Recipe>,
    /// item -> burn time and speed, normal and fast
    fuels: HashMap<String, [f32; 4]>,
}

impl Cooking {
    pub fn load(root: &Path) -> Self {
        let mut c = Self::default();
        let Ok(bytes) = horizon_core::nspire_fs::read(&root.join(COOKING)) else { return c };
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) else { return c };
        for r in v["recipes"].as_array().into_iter().flatten() {
            let s = |i: usize| r[i].as_str().unwrap_or("").to_string();
            c.recipes.push(Recipe {
                kind: s(0),
                inputs: r[1].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect(),
                result: s(2),
                count: r[3].as_u64().unwrap_or(1) as u8,
                time: r[4].as_u64().unwrap_or(200) as u32,
                xp: r[5].as_f64().unwrap_or(0.0) as f32,
            });
        }
        for (k, f) in v["fuels"].as_object().into_iter().flatten() {
            let a = |i: usize| f[i].as_f64().unwrap_or(0.0) as f32;
            c.fuels.insert(k.clone(), [a(0), a(1), a(2), a(3)]);
        }
        c
    }
    /// `RecipeManager.getRecipeFor` of the furnace kind's type.
    fn cook(&self, kind: u8, input: &str) -> Option<&Recipe> {
        let t = ["minecraft:smelting", "minecraft:smoking", "minecraft:blasting"][usize::from(kind.min(2))];
        self.recipes.iter().find(|r| r.kind == t && r.inputs.iter().any(|i| i == input))
    }
    pub fn is_fuel(&self, item: &str) -> bool {
        self.fuels.contains_key(item)
    }
    /// The item's burn time and speed in this kind of furnace.
    fn fuel(&self, item: &str, fast: bool) -> (i32, f32) {
        self.fuels.get(item).map_or((0, 1.0), |f| if fast { (f[1] as i32, f[3]) } else { (f[0] as i32, f[2]) })
    }
    pub fn recipe_count(&self) -> usize {
        self.recipes.len()
    }
}

fn total_time(time: u32, speed: f32) -> i32 {
    if speed > 0.0 { (time as f32 / speed).ceil() as i32 } else { time as i32 }
}

impl Furnace {
    pub fn new(kind: u8) -> Self {
        Self { kind, speed: 1.0, cooking_total: 200, ..Default::default() }
    }
    /// `setItem` on the input: another item restarts cooking.
    pub fn set_input(&mut self, cooking: &Cooking, db: &ItemDb, stack: Option<Stack>) {
        let same = matches!((&self.items[0], &stack), (Some(a), Some(b)) if a.same(b));
        self.items[0] = stack;
        if !same {
            self.cooking_total = self.items[0].and_then(|i| cooking.cook(self.kind, &db.items[i.item as usize].id)).map_or(200, |r| total_time(r.time, self.speed));
            self.cooking_timer = 0;
        }
    }
    /// One tick (furnace.rs `tick`): Some(lit) when the block's `lit` changes.
    pub fn tick(&mut self, cooking: &Cooking, db: &ItemDb) -> Option<bool> {
        let was_lit = self.lit_remaining > 0;
        let mut lit = false;
        if self.lit_remaining > 0 {
            self.lit_remaining -= 1;
            lit = self.lit_remaining > 0;
        }
        let fast = self.kind != 0;
        let id = |s: &Stack| db.items[s.item as usize].id.as_str();
        if lit || self.items[1].is_some() && self.items[0].is_some() {
            let Some(ingredient) = self.items[0] else {
                self.cooking_timer = 0;
                return (was_lit != lit).then_some(lit);
            };
            let Some(recipe) = cooking.cook(self.kind, id(&ingredient)) else {
                self.cooking_timer = 0;
                return (was_lit != lit).then_some(lit);
            };
            if self.cooking_timer == 0 {
                self.cooking_total = total_time(recipe.time, self.speed);
            }
            let result = db.item(&recipe.result);
            let can_burn = match (self.items[2], result) {
                (_, None) => false,
                (None, _) => true,
                (Some(out), Some(r)) => out.item == r && out.extra == 0 && u16::from(out.count) + u16::from(recipe.count) <= u16::from(db.max(out.item)),
            };
            if can_burn {
                if !lit {
                    let fuel = self.items[1];
                    let (time, speed) = fuel.map_or((0, 1.0), |f| cooking.fuel(id(&f), fast));
                    self.lit_remaining = time;
                    self.lit_total = time;
                    self.speed = speed;
                    if self.cooking_total > 0 && self.cooking_timer < self.cooking_total {
                        let ratio = self.cooking_timer as f32 / self.cooking_total as f32;
                        self.cooking_total = total_time(recipe.time, self.speed);
                        self.cooking_timer = (ratio * self.cooking_total as f32).ceil() as i32;
                    }
                    if time > 0 {
                        if let Some(f) = self.items[1].as_mut() {
                            let bucket = matches!(id(f), "minecraft:lava_bucket" | "minecraft:water_bucket" | "minecraft:milk_bucket");
                            f.count -= 1;
                            if f.count == 0 {
                                self.items[1] = if bucket { db.item("minecraft:bucket").map(|b| Stack::new(b, 1)) } else { None };
                            }
                        }
                        lit = true;
                    }
                }
                if lit {
                    self.cooking_timer += 1;
                    if self.cooking_timer >= self.cooking_total {
                        self.cooking_timer = 0;
                        self.cooking_total = total_time(recipe.time, self.speed);
                        let r = result.unwrap_or(0);
                        match self.items[2].as_mut() {
                            Some(out) => out.count += recipe.count,
                            None => self.items[2] = Some(Stack::new(r, recipe.count)),
                        }
                        self.xp += recipe.xp;
                        // a wet sponge dried fills a bucket in the fuel slot
                        if id(&ingredient) == "minecraft:wet_sponge" && self.items[1].is_some_and(|f| id(&f) == "minecraft:bucket") {
                            self.items[1] = db.item("minecraft:water_bucket").map(|b| Stack::new(b, 1));
                        }
                        if let Some(i) = self.items[0].as_mut() {
                            i.count -= 1;
                            if i.count == 0 {
                                self.items[0] = None;
                            }
                        }
                    }
                } else {
                    self.cooking_timer = 0;
                }
            } else {
                self.cooking_timer = 0;
            }
        } else if self.cooking_timer > 0 {
            self.cooking_timer = (self.cooking_timer - 2).clamp(0, self.cooking_total);
        }
        (was_lit != lit).then_some(lit)
    }
}

pub enum Held {
    Items(Vec<Option<Stack>>),
    Furnace(Furnace),
}

#[derive(Default)]
pub struct Storage {
    pub map: HashMap<[i32; 3], Held>,
    pub cooking: Cooking,
    /// containers a structure made with a loot table and its seed, rolled
    /// when first opened or broken (`RandomizableContainer.unpackLootTable`)
    pub loot: HashMap<[i32; 3], (String, i64)>,
    /// positions whose loot was rolled (a chunk made again doesn't refill them)
    pub unpacked: std::collections::HashSet<[i32; 3]>,
    /// chunks whose structures' mobs (villagers, golems...) came already
    pub peopled: std::collections::HashSet<(i32, i32)>,
    /// spawners and the mob each makes
    pub spawners: HashMap<[i32; 3], String>,
}

impl Storage {
    /// The items a block holds (made empty the first time).
    pub fn items(&mut self, pos: [i32; 3], holder: Holder, ender: bool) -> Vec<Option<Stack>> {
        let key = if ender { ENDER } else { pos };
        match self.map.entry(key).or_insert_with(|| match holder {
            Holder::Furnace(k) => Held::Furnace(Furnace::new(k)),
            _ => Held::Items(vec![None; holder.slots()]),
        }) {
            Held::Items(v) => v.clone(),
            Held::Furnace(f) => f.items.to_vec(),
        }
    }
    /// The items back after a screen changed them (a furnace's input
    /// through `set_input`).
    pub fn put(&mut self, pos: [i32; 3], ender: bool, items: &[Option<Stack>], db: &ItemDb) {
        let key = if ender { ENDER } else { pos };
        match self.map.get_mut(&key) {
            Some(Held::Items(v)) => {
                v.clear();
                v.extend_from_slice(items);
            }
            Some(Held::Furnace(f)) => {
                let cooking = &self.cooking;
                f.set_input(cooking, db, items[0]);
                f.items[1] = items[1];
                f.items[2] = items[2];
            }
            // a holder not opened yet (a bonus chest filled as it's made)
            None => {
                self.map.insert(key, Held::Items(items.to_vec()));
            }
        }
    }
    pub fn furnace(&self, pos: [i32; 3]) -> Option<&Furnace> {
        match self.map.get(&pos) {
            Some(Held::Furnace(f)) => Some(f),
            _ => None,
        }
    }
    /// The experience a furnace owes, paid out (`popExperience`).
    pub fn take_xp(&mut self, pos: [i32; 3]) -> f32 {
        match self.map.get_mut(&pos) {
            Some(Held::Furnace(f)) => std::mem::take(&mut f.xp),
            _ => 0.0,
        }
    }
    /// A block that went: what it held (to drop).
    pub fn remove(&mut self, pos: [i32; 3]) -> Vec<Stack> {
        match self.map.remove(&pos) {
            Some(Held::Items(v)) => v.into_iter().flatten().collect(),
            Some(Held::Furnace(f)) => f.items.into_iter().flatten().collect(),
            None => Vec::new(),
        }
    }
    /// The furnaces' tick where loaded: the ones whose `lit` changes.
    pub fn tick(&mut self, db: &ItemDb, loaded: &dyn Fn([i32; 3]) -> bool) -> Vec<([i32; 3], bool)> {
        let mut changed = Vec::new();
        let cooking = &self.cooking;
        for (pos, held) in self.map.iter_mut() {
            if let Held::Furnace(f) = held
                && loaded(*pos)
                && (f.lit_remaining > 0 || f.items[0].is_some() || f.cooking_timer > 0)
                && let Some(lit) = f.tick(cooking, db)
            {
                changed.push((*pos, lit));
            }
        }
        changed
    }

    /// The dimension's holders: a compound each, `x y z` (or the ender
    /// chest), its items with their data, a furnace's state.
    pub fn save(&self, path: &Path, db: &ItemDb) {
        let item_list = |items: &[Option<Stack>]| {
            Tag::List(
                items
                    .iter()
                    .enumerate()
                    .filter_map(|(i, s)| {
                        let s = (*s)?;
                        let mut fields = vec![("Slot", Tag::Byte(i as i8)), ("id", Tag::String(JavaString::from(db.items[s.item as usize].id.as_ref()))), ("count", Tag::Int(i32::from(s.count)))];
                        if let Some(c) = db.components(s) {
                            fields.push(("components", c));
                        }
                        Some(Tag::compound(fields))
                    })
                    .collect(),
            )
        };
        let list: Vec<Tag> = self
            .map
            .iter()
            .map(|(pos, held)| {
                let mut fields = vec![("x", Tag::Int(pos[0])), ("y", Tag::Int(pos[1])), ("z", Tag::Int(pos[2]))];
                match held {
                    Held::Items(v) => {
                        fields.push(("size", Tag::Int(v.len() as i32)));
                        fields.push(("Items", item_list(v)));
                    }
                    Held::Furnace(f) => {
                        fields.push(("furnace", Tag::Int(i32::from(f.kind))));
                        fields.push(("Items", item_list(&f.items)));
                        fields.push(("lit_time_remaining", Tag::Int(f.lit_remaining)));
                        fields.push(("lit_total_time", Tag::Int(f.lit_total)));
                        fields.push(("cooking_time_spent", Tag::Int(f.cooking_timer)));
                        fields.push(("cooking_total_time", Tag::Int(f.cooking_total)));
                        fields.push(("speed", Tag::Float(f.speed.to_bits())));
                        fields.push(("xp", Tag::Float(f.xp.to_bits())));
                    }
                }
                Tag::compound(fields)
            })
            .collect();
        let loot: Vec<Tag> = self
            .loot
            .iter()
            .map(|(p, (t, seed))| Tag::compound([("x", Tag::Int(p[0])), ("y", Tag::Int(p[1])), ("z", Tag::Int(p[2])), ("LootTable", Tag::String(JavaString::from(t.as_str()))), ("LootTableSeed", Tag::Long(*seed))]))
            .collect();
        let unpacked: Vec<i32> = self.unpacked.iter().flat_map(|p| p.iter().copied()).collect();
        let peopled: Vec<i32> = self.peopled.iter().flat_map(|&(x, z)| [x, z]).collect();
        let spawners: Vec<Tag> = self
            .spawners
            .iter()
            .map(|(p, id)| Tag::compound([("x", Tag::Int(p[0])), ("y", Tag::Int(p[1])), ("z", Tag::Int(p[2])), ("id", Tag::String(JavaString::from(id.as_str())))]))
            .collect();
        let named = NamedTag {
            name: JavaString::from(""),
            tag: Tag::compound([("holders", Tag::List(list)), ("loot", Tag::List(loot)), ("unpacked", Tag::IntArray(unpacked)), ("peopled", Tag::IntArray(peopled)), ("spawners", Tag::List(spawners))]),
        };
        if let Ok(bytes) = nbt::write_named(&named, Limits::default()) {
            let _ = std::fs::write(path, bytes);
        }
    }

    pub fn load(&mut self, path: &Path, db: &ItemDb) {
        let Ok(bytes) = std::fs::read(path) else { return };
        let Ok((named, _)) = nbt::read_named(&bytes, Limits::default()) else { return };
        let int = |t: Option<&Tag>| match t {
            Some(Tag::Int(v)) => *v,
            Some(Tag::Byte(v)) => i32::from(*v),
            _ => 0,
        };
        let float = |t: Option<&Tag>| match t {
            Some(Tag::Float(v)) => f32::from_bits(*v),
            _ => 0.0,
        };
        let pos_of = |h: &Tag| [int(h.get("x")), int(h.get("y")), int(h.get("z"))];
        if let Some(Tag::List(list)) = named.tag.get("loot") {
            for h in list {
                let table = match h.get("LootTable") {
                    Some(Tag::String(t)) => t.to_string_lossy().to_string(),
                    _ => continue,
                };
                let seed = match h.get("LootTableSeed") {
                    Some(Tag::Long(s)) => *s,
                    _ => 0,
                };
                self.loot.insert(pos_of(h), (table, seed));
            }
        }
        if let Some(Tag::IntArray(v)) = named.tag.get("unpacked") {
            self.unpacked.extend(v.chunks_exact(3).map(|c| [c[0], c[1], c[2]]));
        }
        if let Some(Tag::IntArray(v)) = named.tag.get("peopled") {
            self.peopled.extend(v.chunks_exact(2).map(|c| (c[0], c[1])));
        }
        if let Some(Tag::List(list)) = named.tag.get("spawners") {
            for h in list {
                if let Some(Tag::String(id)) = h.get("id") {
                    self.spawners.insert(pos_of(h), id.to_string_lossy().to_string());
                }
            }
        }
        let Some(Tag::List(list)) = named.tag.get("holders") else { return };
        for h in list {
            let pos = [int(h.get("x")), int(h.get("y")), int(h.get("z"))];
            let read = |n: usize| {
                let mut v = vec![None; n];
                if let Some(Tag::List(items)) = h.get("Items") {
                    for it in items {
                        let slot = int(it.get("Slot")) as u8 as usize;
                        let Some(Tag::String(id)) = it.get("id") else { continue };
                        if slot < n {
                            v[slot] = db.saved(&id.to_string_lossy(), int(it.get("count")).clamp(1, 255) as u8, it.get("components"));
                        }
                    }
                }
                v
            };
            let held = if h.get("furnace").is_some() {
                let items = read(3);
                Held::Furnace(Furnace {
                    kind: int(h.get("furnace")) as u8,
                    items: [items[0], items[1], items[2]],
                    lit_remaining: int(h.get("lit_time_remaining")),
                    lit_total: int(h.get("lit_total_time")),
                    cooking_timer: int(h.get("cooking_time_spent")),
                    cooking_total: int(h.get("cooking_total_time")).max(1),
                    speed: float(h.get("speed")).max(0.01),
                    xp: float(h.get("xp")),
                })
            } else {
                Held::Items(read(int(h.get("size")).clamp(1, 54) as usize))
            };
            self.map.insert(pos, held);
        }
    }
}
