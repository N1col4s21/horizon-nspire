//! Items on the calculator: Horizon's item data (`nspire-items.pack`, written
//! on the PC by nspire-hudprobe `--items` from Horizon's `Items`, loot
//! tables, `crafting::Recipes` and `creative::Creative`), the player's
//! inventory, and crafting. Recipe matching is horizon-client's
//! `Recipes::find` (`Input::of`, the shaped test with mirroring, the
//! shapeless perfect matching) over the packed recipes.
use std::collections::HashMap;
use std::path::Path;

pub const ITEMS_PACK: &str = "nspire-items.pack";

/// An item stack: the item's index in the pack, how many, and what it
/// carries beyond them (Horizon's `ItemStack` damage and `StackData`:
/// potion, enchantments, ...), as a handle into `ItemDb::data` (0: nothing).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Stack {
    pub item: u16,
    pub count: u8,
    pub extra: u16,
}
impl Stack {
    /// A plain stack (no data).
    pub const fn new(item: u16, count: u8) -> Self {
        Self { item, count, extra: 0 }
    }
    /// `ItemStack.isSameItemSameComponents`.
    pub fn same(&self, other: &Stack) -> bool {
        self.item == other.item && self.extra == other.extra
    }
}

pub struct Item {
    pub id: String,
    pub max: u8,
    /// the block it places ("" none)
    pub block: String,
    /// its row in the tool tables (255: not a tool)
    pub tool: u8,
}

enum Recipe {
    Shaped { w: usize, h: usize, cells: Vec<Option<u16>> },
    Shapeless(Vec<u16>),
}

pub struct Tab {
    pub id: String,
    pub title: String,
    pub icon: String,
    pub top: bool,
    pub column: u8,
    pub search: bool,
    pub inventory: bool,
    pub hotbar: bool,
    /// the entries, with their data (a potion, an enchanted book's enchantments)
    pub items: Vec<Stack>,
}

pub struct ItemDb {
    pub items: Vec<Item>,
    index: HashMap<String, u16>,
    block_index: HashMap<String, u16>,
    /// per tool, per block: speed x 10, correct for drops
    tools: Vec<Vec<(u8, bool)>>,
    /// the distinct drop lists
    drop_lists: Vec<Vec<Stack>>,
    /// per block: its first state, and (hand, tool) drop lists: one pair, or one per state
    drops: Vec<(u32, Vec<[u16; 2]>)>,
    ingredients: Vec<Vec<u16>>,
    recipes: Vec<(Recipe, Stack)>,
    pub tabs: Vec<Tab>,
    /// the stacks' data (`Stack::extra`), each distinct one once; 0 is none
    data: std::cell::RefCell<Vec<horizon_motion_core::items::ItemStack>>,
    /// what tooltips need of the enchantments (enchanting.rs)
    pub enchant_names: crate::enchanting::Names,
    /// `equippable.slot` by item id (head, chest, legs, feet...): from the
    /// mob pack (`ItemUses::equip`) once the mobs are loaded
    pub equip: HashMap<String, String>,
    /// what wearing an item does (`ItemUses::worn`)
    pub worn: HashMap<String, crate::mobs::Worn>,
}

struct R<'a>(&'a [u8], usize);
impl R<'_> {
    fn u8(&mut self) -> u8 {
        self.1 += 1;
        self.0[self.1 - 1]
    }
    fn u16(&mut self) -> u16 {
        self.1 += 2;
        u16::from_le_bytes([self.0[self.1 - 2], self.0[self.1 - 1]])
    }
    fn u32(&mut self) -> u32 {
        self.1 += 4;
        u32::from_le_bytes(self.0[self.1 - 4..self.1].try_into().unwrap())
    }
    fn str(&mut self) -> String {
        let n = self.u16() as usize;
        self.1 += n;
        String::from_utf8_lossy(&self.0[self.1 - n..self.1]).into_owned()
    }
}

impl ItemDb {
    /// Horizon's stack for `s`, with its data (`ItemStack`).
    pub fn stack(&self, s: Stack) -> horizon_motion_core::items::ItemStack {
        let id = self.items.get(usize::from(s.item)).map_or("minecraft:air", |i| i.id.as_str());
        let data = self.data.borrow();
        let d = data.get(usize::from(s.extra));
        horizon_motion_core::items::ItemStack { item: id.into(), count: u32::from(s.count), damage: d.map_or(0, |d| d.damage), extra: d.and_then(|d| d.extra.clone()) }
    }
    /// The port's stack for Horizon's (`None` for an item not in the pack),
    /// its data kept in the table.
    pub fn from_stack(&self, s: &horizon_motion_core::items::ItemStack) -> Option<Stack> {
        let item = self.item(&s.item)?;
        let count = s.count.clamp(1, 255) as u8;
        if s.damage == 0 && s.extra.is_none() {
            return Some(Stack::new(item, count));
        }
        let mut data = self.data.borrow_mut();
        let extra = match data.iter().position(|d| d.damage == s.damage && d.extra == s.extra) {
            Some(i) => i,
            None => {
                data.push(horizon_motion_core::items::ItemStack { item: "".into(), count: 0, damage: s.damage, extra: s.extra.clone() });
                data.len() - 1
            }
        };
        Some(Stack { item, count, extra: extra as u16 })
    }
    /// A stack's data components as saved (`minecraft:enchantments`, ...).
    pub fn components(&self, s: Stack) -> Option<horizon_world::nbt::Tag> {
        if s.extra == 0 {
            return None;
        }
        horizon_items::item_data::encode_components(&self.stack(s))
    }
    /// A saved stack: its item, count and data components.
    pub fn saved(&self, id: &str, count: u8, components: Option<&horizon_world::nbt::Tag>) -> Option<Stack> {
        let (damage, extra) = horizon_items::item_data::decode_components(components);
        self.from_stack(&horizon_motion_core::items::ItemStack { item: id.into(), count: u32::from(count), damage, extra })
    }
    pub fn load(root: &Path) -> Result<Self, crate::scene::Error> {
        let bytes = horizon_core::nspire_fs::read(&root.join(ITEMS_PACK))?;
        if bytes.get(..8) != Some(b"HZITM003") {
            return Err("not a Horizon items pack".into());
        }
        let mut r = R(&bytes, 8);
        let n = r.u32() as usize;
        let mut items = Vec::with_capacity(n);
        for _ in 0..n {
            let id = r.str();
            let max = r.u8();
            let block = r.str();
            let tool = r.u8();
            items.push(Item { id, max, block, tool });
        }
        let index = items.iter().enumerate().map(|(i, it)| (it.id.clone(), i as u16)).collect();
        let nb = r.u32() as usize;
        let block_names: Vec<String> = (0..nb).map(|_| r.str()).collect();
        let block_index = block_names.into_iter().enumerate().map(|(i, b)| (b, i as u16)).collect();
        let nt = r.u32() as usize;
        let tools = (0..nt).map(|_| (0..nb).map(|_| (r.u8(), r.u8() != 0)).collect()).collect();
        let mut stacks = |r: &mut R| -> Vec<Stack> {
            let n = r.u8();
            (0..n).map(|_| Stack::new(r.u16(), r.u8())).collect()
        };
        let nl = r.u32() as usize;
        let drop_lists = (0..nl).map(|_| stacks(&mut r)).collect();
        let drops = (0..nb)
            .map(|_| {
                let first = r.u32();
                let n = r.u16() as usize;
                (first, (0..n).map(|_| [r.u16(), r.u16()]).collect())
            })
            .collect();
        let ni = r.u32() as usize;
        let ingredients = (0..ni).map(|_| {
            let n = r.u16();
            (0..n).map(|_| r.u16()).collect()
        }).collect();
        let nr = r.u32() as usize;
        let mut recipes = Vec::with_capacity(nr);
        for _ in 0..nr {
            let recipe = if r.u8() == 0 {
                let (w, h) = (r.u8() as usize, r.u8() as usize);
                let cells = (0..w * h).map(|_| Some(r.u16()).filter(|&c| c != 0xFFFF)).collect();
                Recipe::Shaped { w, h, cells }
            } else {
                let n = r.u8();
                Recipe::Shapeless((0..n).map(|_| r.u16()).collect())
            };
            recipes.push((recipe, Stack::new(r.u16(), r.u8())));
        }
        let ntabs = r.u32() as usize;
        let mut tabs = Vec::with_capacity(ntabs);
        let mut raw = Vec::with_capacity(ntabs);
        for _ in 0..ntabs {
            let (id, title, icon) = (r.str(), r.str(), r.str());
            let (top, column, flags) = (r.u8() != 0, r.u8(), r.u8());
            let n = r.u32() as usize;
            let entries: Vec<(u16, Vec<u8>)> = (0..n)
                .map(|_| {
                    let item = r.u16();
                    let len = r.u16() as usize;
                    r.1 += len;
                    (item, r.0[r.1 - len..r.1].to_vec())
                })
                .collect();
            raw.push(entries);
            tabs.push(Tab { id, title, icon, top, column, search: flags & 1 != 0, inventory: flags & 2 != 0, hotbar: flags & 4 != 0, items: Vec::new() });
        }
        let data = std::cell::RefCell::new(vec![horizon_motion_core::items::ItemStack::new("", 0)]);
        let mut db = Self { items, index, block_index, tools, drop_lists, drops, ingredients, recipes, tabs, data, enchant_names: crate::enchanting::Names::load(root), equip: HashMap::new(), worn: HashMap::new() };
        for (t, entries) in raw.into_iter().enumerate() {
            let stacks = entries
                .into_iter()
                .map(|(item, nbt)| {
                    let components = (!nbt.is_empty()).then(|| horizon_world::nbt::read_network(&nbt, horizon_world::nbt::Limits::default()).ok().map(|t| t.0)).flatten();
                    let id = db.items[usize::from(item)].id.clone();
                    db.saved(&id, 1, components.as_ref()).unwrap_or(Stack::new(item, 1))
                })
                .collect();
            db.tabs[t].items = stacks;
        }
        Ok(db)
    }

    pub fn item(&self, id: &str) -> Option<u16> {
        self.index.get(id).copied()
    }
    pub fn max(&self, item: u16) -> u8 {
        self.items.get(item as usize).map_or(64, |i| i.max.max(1))
    }
    /// The translation key of its name (`Item.getDescriptionId`).
    pub fn name_key(&self, item: u16) -> String {
        let it = &self.items[item as usize];
        let path = it.id.trim_start_matches("minecraft:");
        if it.block == it.id { format!("block.minecraft.{path}") } else { format!("item.minecraft.{path}") }
    }

    /// Mining: (speed, correct for drops) of `held` on `block`
    /// (`Items::mining_speed`, `correct_for_drops`).
    pub fn mining(&self, held: Option<u16>, block: &str) -> (f32, bool) {
        let tool = held.and_then(|h| self.items.get(h as usize)).map_or(255, |i| i.tool);
        match (self.tools.get(tool as usize), self.block_index.get(block)) {
            (Some(t), Some(&b)) => {
                let (s, c) = t[b as usize];
                (s as f32 / 10.0, c)
            }
            _ => (1.0, false),
        }
    }
    /// What breaking `state` (a `block`) drops, from its loot table for that
    /// state (a door's upper half: nothing); `harvest`: false when it needs a
    /// correct tool the hand doesn't have (`requiresCorrectToolForDrops`).
    pub fn drops(&self, state: u32, block: &str, correct: bool) -> (Vec<Stack>, bool) {
        let Some(&b) = self.block_index.get(block) else { return (Vec::new(), true) };
        let (first, pairs) = &self.drops[b as usize];
        let pair = if pairs.len() == 1 { pairs[0] } else { pairs.get(state.wrapping_sub(*first) as usize).copied().unwrap_or(pairs[0]) };
        let (hand, tool) = (&self.drop_lists[pair[0] as usize], &self.drop_lists[pair[1] as usize]);
        let requires = hand.is_empty() && !tool.is_empty();
        if correct && !tool.is_empty() { (tool.clone(), true) } else { (hand.clone(), !requires) }
    }

    /// `RecipeManager.getRecipeFor(CRAFTING)` over a `size` x `size` grid.
    pub fn craft(&self, grid: &[Option<Stack>], size: usize) -> Option<Stack> {
        // Input::of: the bounding box of the filled cells
        let filled: Vec<(usize, usize)> = (0..size * size).filter(|&i| grid[i].is_some()).map(|i| (i % size, i / size)).collect();
        if filled.is_empty() {
            return None;
        }
        let (x0, y0) = (filled.iter().map(|p| p.0).min()?, filled.iter().map(|p| p.1).min()?);
        let (x1, y1) = (filled.iter().map(|p| p.0).max()?, filled.iter().map(|p| p.1).max()?);
        let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
        let at = |x: usize, y: usize| grid[(y0 + y) * size + x0 + x];
        let test = |ing: u16, s: Stack| self.ingredients[ing as usize].binary_search(&s.item).is_ok();
        let stacks: Vec<Stack> = grid.iter().flatten().copied().collect();
        for (recipe, result) in &self.recipes {
            let ok = match recipe {
                Recipe::Shaped { w: rw, h: rh, cells } => {
                    *rw == w && *rh == h && cells.iter().flatten().count() == stacks.len() && {
                        let matches = |mirror: bool| {
                            (0..h).all(|y| {
                                (0..w).all(|x| {
                                    let rx = if mirror { w - 1 - x } else { x };
                                    match (cells[y * w + rx], at(x, y)) {
                                        (None, None) => true,
                                        (Some(i), Some(s)) => test(i, s),
                                        _ => false,
                                    }
                                })
                            })
                        };
                        matches(false) || matches(true)
                    }
                }
                Recipe::Shapeless(list) => list.len() == stacks.len() && matches_all(list, &stacks, &test),
            };
            if ok {
                return Some(*result);
            }
        }
        None
    }
}

/// `StackedContents.canCraft`: a perfect matching of ingredients to stacks.
fn matches_all(ingredients: &[u16], stacks: &[Stack], test: &dyn Fn(u16, Stack) -> bool) -> bool {
    fn augment(i: usize, ing: &[u16], stacks: &[Stack], test: &dyn Fn(u16, Stack) -> bool, owner: &mut [Option<usize>], seen: &mut [bool]) -> bool {
        for s in 0..stacks.len() {
            if seen[s] || !test(ing[i], stacks[s]) {
                continue;
            }
            seen[s] = true;
            if owner[s].is_none_or(|o| augment(o, ing, stacks, test, owner, seen)) {
                owner[s] = Some(i);
                return true;
            }
        }
        false
    }
    let mut owner = vec![None; stacks.len()];
    (0..ingredients.len()).all(|i| {
        let mut seen = vec![false; stacks.len()];
        augment(i, ingredients, stacks, test, &mut owner, &mut seen)
    })
}

/// The player's inventory (`Inventory`): 0..9 the hotbar, 9..36 the rest.
#[derive(Clone)]
pub struct Inventory {
    pub slots: [Option<Stack>; 36],
    pub selected: usize,
    /// the worn armour: head, chest, legs, feet (`Inventory.armor`)
    pub armor: [Option<Stack>; 4],
    /// the off hand
    pub offhand: Option<Stack>,
}
impl Default for Inventory {
    fn default() -> Self {
        Self { slots: [None; 36], selected: 0, armor: [None; 4], offhand: None }
    }
}
/// The equipment slot names of `Inventory::armor`, in order.
pub const ARMOR_SLOTS: [&str; 4] = ["head", "chest", "legs", "feet"];
impl Inventory {
    /// The slot number a stack is saved under (vanilla's `Inventory` list:
    /// 0-35, the armour 100 feet .. 103 head, the off hand -106 = 150).
    pub fn saved_slots(&self) -> Vec<(u8, Stack)> {
        let mut v: Vec<(u8, Stack)> = self.slots.iter().enumerate().filter_map(|(i, s)| s.map(|s| (i as u8, s))).collect();
        for (k, a) in self.armor.iter().enumerate() {
            if let Some(s) = a {
                v.push((103 - k as u8, *s));
            }
        }
        if let Some(s) = self.offhand {
            v.push((150, s));
        }
        v
    }
    /// A saved slot number's place (`saved_slots`).
    pub fn place(&mut self, slot: u8) -> Option<&mut Option<Stack>> {
        match slot {
            0..=35 => self.slots.get_mut(usize::from(slot)),
            100..=103 => self.armor.get_mut(usize::from(103 - slot)),
            150 => Some(&mut self.offhand),
            _ => None,
        }
    }
    /// `Inventory.add`: onto stacks of the same item (the selected slot
    /// first, then in order), then the first empty slot; what is left over.
    pub fn add(&mut self, db: &ItemDb, mut stack: Stack) -> Option<Stack> {
        let max = db.max(stack.item);
        let order = std::iter::once(self.selected).chain(0..36);
        for i in order {
            if let Some(s) = &mut self.slots[i]
                && s.same(&stack)
                && s.count < max
            {
                let n = (max - s.count).min(stack.count);
                s.count += n;
                stack.count -= n;
                if stack.count == 0 {
                    return None;
                }
            }
        }
        while let Some(i) = self.slots.iter().position(|s| s.is_none()) {
            let n = max.min(stack.count);
            self.slots[i] = Some(Stack { count: n, ..stack });
            stack.count -= n;
            if stack.count == 0 {
                return None;
            }
        }
        Some(stack)
    }
    pub fn selected(&self) -> Option<Stack> {
        self.slots[self.selected]
    }
    /// Takes `n` from the selected stack.
    pub fn use_selected(&mut self, n: u8) {
        if let Some(s) = &mut self.slots[self.selected] {
            s.count = s.count.saturating_sub(n);
            if s.count == 0 {
                self.slots[self.selected] = None;
            }
        }
    }
}
