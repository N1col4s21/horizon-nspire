//! The enchanting table's and the anvil's menus (game/stations.rs): their
//! state, `station_changed` (the offers, the anvil's result), the enchant
//! button (`click_enchant`, `EnchantmentMenu.clickMenuButton`), taking the
//! anvil's result (`AnvilMenu.onTake`), and the screen's book
//! (`EnchantmentScreen.tickBook`).
use crate::enchanting::{self, AnvilResult, Data, EnchantOffers};
use crate::items::{ItemDb, Stack};
use horizon_core::random::{LegacyRandom, RandomSource};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Which {
    Enchanting,
    Anvil,
}

/// The book above the enchanting screen's offers: `EnchantmentScreen`'s
/// `time`, `flip`, `oFlip`, `flipT`, `flipA`, `open`, `oOpen` and `last`.
pub struct EnchantBook {
    time: i32,
    flip: f32,
    o_flip: f32,
    flip_t: f32,
    flip_a: f32,
    open: f32,
    o_open: f32,
    last: Option<Stack>,
    random: LegacyRandom,
}
impl EnchantBook {
    fn new(seed: i64) -> Self {
        Self { time: 0, flip: 0.0, o_flip: 0.0, flip_t: 0.0, flip_a: 0.0, open: 0.0, o_open: 0.0, last: None, random: LegacyRandom::new(seed) }
    }
    /// `EnchantmentScreen.tickBook`: a new item in the enchanting slot picks a
    /// new page to turn to; the book opens while any offer has a cost.
    pub fn tick(&mut self, input: Option<Stack>, costs: [i32; 3]) {
        if input != self.last {
            self.last = input;
            loop {
                let a = self.random.next_int_bound(4).unwrap_or(0);
                let b = self.random.next_int_bound(4).unwrap_or(0);
                self.flip_t += (a - b) as f32;
                if !(self.flip <= self.flip_t + 1.0 && self.flip >= self.flip_t - 1.0) {
                    break;
                }
            }
        }
        self.time += 1;
        self.o_flip = self.flip;
        self.o_open = self.open;
        let open = costs.iter().any(|&c| c != 0);
        self.open = (self.open + if open { 0.2 } else { -0.2 }).clamp(0.0, 1.0);
        let diff = ((self.flip_t - self.flip) * 0.4).clamp(-0.2, 0.2);
        self.flip_a += (diff - self.flip_a) * 0.9;
        self.flip += self.flip_a;
    }
    /// `extractBook`'s `open` and `flip` at the partial tick.
    pub fn at(&self, partial: f32) -> (f32, f32) {
        (self.o_open + (self.open - self.o_open) * partial, self.o_flip + (self.flip - self.o_flip) * partial)
    }
}

pub struct Station {
    pub which: Which,
    pub pos: [i32; 3],
    /// the enchantments and item table (read while the menu is open)
    pub data: Option<Data>,
    pub offers: EnchantOffers,
    pub bookcases: i32,
    pub anvil: AnvilResult,
    /// the anvil's rename box
    pub name: String,
    /// the input the rename box was last filled from
    anvil_last: Option<Stack>,
    pub book: EnchantBook,
    random: LegacyRandom,
}

impl Station {
    pub fn new(which: Which, pos: [i32; 3], root: &std::path::Path, bookcases: i32, seed: i64) -> Self {
        Self {
            which,
            pos,
            data: Data::load(root),
            offers: EnchantOffers::default(),
            bookcases,
            anvil: AnvilResult::default(),
            name: String::new(),
            anvil_last: None,
            book: EnchantBook::new(seed),
            random: LegacyRandom::new(seed ^ 0x5DEE_CE66),
        }
    }

    /// `station_changed`: the offers for what is on the table, or the
    /// anvil's result for its two inputs and the rename box.
    pub fn changed(&mut self, grid: &[Option<Stack>], db: &ItemDb, seed: i32, creative: bool) {
        let Some(data) = self.data.as_ref() else { return };
        let input = grid.first().copied().flatten().map(|s| db.stack(s));
        match self.which {
            Which::Enchanting => {
                self.offers = enchanting::enchant_offers(&data.enchantments, &data.items, seed, self.bookcases, input.as_ref());
            }
            Which::Anvil => {
                // AnvilScreen.slotChanged: a new left item fills the rename box with its name
                let left = grid.first().copied().flatten();
                if left != self.anvil_last {
                    self.anvil_last = left;
                    self.name = left.map(|s| crate::tooltip::name(db, s)).unwrap_or_default();
                }
                let addition = grid.get(1).copied().flatten().map(|s| db.stack(s));
                let hover = left.map(|s| crate::tooltip::name(db, s)).unwrap_or_default();
                // anvil_item_name: an unrenamed item's own name is no rename
                let name = match &input {
                    Some(i) if i.custom_name().is_none() && self.name == hover => String::new(),
                    Some(_) => self.name.clone(),
                    None => String::new(),
                };
                self.anvil = enchanting::anvil_result(&data.enchantments, &data.items, input.as_ref(), addition.as_ref(), Some(&name), &hover, creative);
            }
        }
    }

    /// `click_enchant`: the offer `button` bought with lapis and levels.
    /// Returns the levels spent, or None when it can't be.
    pub fn click_enchant(&mut self, button: usize, grid: &mut [Option<Stack>], db: &ItemDb, seed: i32, levels: i32, creative: bool) -> Option<i32> {
        let data = self.data.as_ref()?;
        let cost = self.offers.costs[button];
        let lapis_needed = button as u32 + 1;
        let item = grid[0].map(|s| db.stack(s))?;
        let lapis = grid[1].map_or(0, |l| u32::from(l.count));
        if lapis < lapis_needed && !creative {
            return None;
        }
        if cost <= 0 || (levels < lapis_needed as i32 || levels < cost) && !creative {
            return None;
        }
        let enchanted = enchanting::apply_enchantment(&data.enchantments, &data.items, seed, button, cost, &item)?;
        grid[0] = db.from_stack(&enchanted);
        if !creative && let Some(l) = grid[1].as_mut() {
            l.count = l.count.saturating_sub(lapis_needed as u8);
            if l.count == 0 {
                grid[1] = None;
            }
        }
        Some(lapis_needed as i32)
    }

    /// A new enchantment seed (`Player.onEnchantmentPerformed`).
    pub fn next_seed(&mut self) -> i32 {
        self.random.next_int()
    }

    /// The anvil's result as the port's stack.
    pub fn result(&self, db: &ItemDb) -> Option<Stack> {
        self.anvil.result.as_ref().and_then(|r| db.from_stack(r))
    }

    /// `mayPickup` of the anvil's result.
    pub fn may_take(&self, levels: i32, creative: bool) -> bool {
        (creative || levels >= self.anvil.cost) && self.anvil.cost > 0
    }

    /// `AnvilMenu.onTake`: the left input gone, the material or book used
    /// (only what the repair took), the cost back to 0. Returns the levels.
    pub fn take_anvil(&mut self, grid: &mut [Option<Stack>], creative: bool) -> i32 {
        let cost = if creative { 0 } else { self.anvil.cost };
        grid[0] = None;
        if self.anvil.repair_item_count_cost > 0 {
            if let Some(a) = grid[1].as_mut() {
                let left = u32::from(a.count).saturating_sub(self.anvil.repair_item_count_cost);
                if left > 0 {
                    a.count = left as u8;
                } else {
                    grid[1] = None;
                }
            }
        } else {
            grid[1] = None;
        }
        self.anvil = AnvilResult::default();
        cost
    }
}

/// The words the offers are written in (`EnchantmentNames`).
pub const WORDS: &[&str] = &[
    "the", "elder", "scrolls", "klaatu", "berata", "niktu", "xyzzy", "bless", "curse", "light", "darkness", "fire", "air", "earth", "water", "hot", "dry", "cold", "wet", "ignite", "snuff", "embiggen", "twist", "shorten", "stretch", "fiddle", "destroy", "imbue", "galvanize", "enchant", "free", "limited", "range", "of", "towards", "inside", "sphere", "cube", "self", "other", "ball", "mental", "physical", "grow", "shrink", "demon", "elemental", "spirit", "animal", "creature", "beast", "humanoid", "undead", "fresh", "stale", "phnglui", "mglwnafh", "cthulhu", "rlyeh", "wgahnagl", "fhtagn", "baguette",
];

/// `count_bookshelves`: the bookshelves (`#enchantment_power_provider`)
/// around `pos` with only a transmitter (`#enchantment_power_transmitter`:
/// air, plants, snow...) between.
pub fn count_bookshelves(world: &horizon_render_core::world::World, names: &crate::enchanting::Names, state_name: &dyn Fn(u32) -> String, pos: [i32; 3]) -> i32 {
    enchanting::bookshelf_offsets()
        .into_iter()
        .filter(|o| {
            let at = |p: [i32; 3]| state_name(world.block(p[0], p[1], p[2]).0);
            names.power_provider.contains(&at([pos[0] + o[0], pos[1] + o[1], pos[2] + o[2]])) && names.power_transmitter.contains(&at([pos[0] + o[0] / 2, pos[1] + o[1], pos[2] + o[2] / 2]))
        })
        .count() as i32
}
