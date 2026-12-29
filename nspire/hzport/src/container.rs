//! The container screens: the inventory (`InventoryScreen`, 2x2 crafting),
//! the crafting table (`CraftingScreen`, 3x3) and creative's
//! (`CreativeModeInventoryScreen`), on Horizon's textures at vanilla's slot
//! positions, with vanilla's clicks (`AbstractContainerMenu.doClick`
//! PICKUP: left takes, places, merges or swaps; right takes half or places
//! one). The keys move a cursor over the slots, which is drawn as the hovered
//! slot is; Enter is the left button, del the right one. With Touchpad
//! Cursor the pointer hovers the slot under it and a press of the touchpad
//! is the left button there (`AbstractContainerScreen.mouseClicked`).
//! The enchanting table (`EnchantmentScreen`) and the anvil (`AnvilScreen`)
//! are station.rs's menus drawn here: their offers are buttons the cursor
//! visits, the anvil's rename box takes the typed keys.
use crate::gui::Gui;
use crate::items::{Inventory, ItemDb, Stack};
use crate::menu::Nav;
use horizon_render_core::hud::{HudBatch, rgba};
use horizon_render_core::text::Text;
use horizon_render_core::ui;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Inventory,
    Crafting,
    Creative,
    Enchanting,
    Anvil,
    /// a chest's (barrel's, shulker box's, ender chest's) rows of 9
    /// (`ContainerScreen` on generic_54: 3, a double chest 6)
    Chest(u8),
    /// `HopperScreen`: 5 slots
    Hopper,
    /// `DispenserScreen` (dispensers and droppers): 3x3
    Dispenser,
    /// `FurnaceScreen`, `SmokerScreen`, `BlastFurnaceScreen` (0, 1, 2):
    /// input, fuel, result
    Furnace(u8),
    /// `MerchantScreen`: the offers, two payment slots, the result
    Merchant,
}

impl Kind {
    /// The block's own slots: the screen keeps them (they stay in the block)
    pub fn stores(self) -> bool {
        matches!(self, Kind::Chest(_) | Kind::Hopper | Kind::Dispenser | Kind::Furnace(_))
    }
    /// The screen's picture size (`imageWidth`, `imageHeight`)
    fn size(self) -> (f32, f32) {
        match self {
            Kind::Creative => (CREATIVE_W, CREATIVE_H),
            Kind::Chest(rows) => (W, 114.0 + 18.0 * f32::from(rows)),
            Kind::Hopper => (W, 133.0),
            Kind::Merchant => (MERCHANT_W, H),
            _ => (W, H),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Slot {
    Result,
    Grid(usize),
    Inv(usize),
    /// creative: a place in the tab's item grid (row-major, 9 x 5)
    Tab(usize),
    /// creative: a tab header
    Header(usize),
    /// the enchanting table: an offer's button
    Button(usize),
    /// creative's Survival Inventory tab: the bin (`destroyItemSlot`)
    Destroy,
    /// a worn armour slot: head, chest, legs, feet
    Armor(usize),
    /// the off hand
    Offhand,
}

/// `ArmorSlot`/`InventoryMenu.SLOT_IDS`' empty-slot pictures, head to feet.
const ARMOR_ICONS: [&str; 4] = ["gui/sprites/container/slot/helmet", "gui/sprites/container/slot/chestplate", "gui/sprites/container/slot/leggings", "gui/sprites/container/slot/boots"];

pub struct Container {
    pub kind: Kind,
    grid: Vec<Option<Stack>>,
    carried: Option<Stack>,
    focus: usize,
    /// creative: the open tab and its first shown row
    tab: usize,
    row: usize,
    /// Touchpad Cursor: the pointer (the carried stack follows it)
    pointer: Option<(f32, f32)>,
    /// creative: the scrollbar held by the pointer
    scrolling: bool,
    /// the pointer is over a slot (else nothing shows as hovered)
    over: bool,
    /// the enchanting table's or anvil's menu
    pub station: Option<Box<crate::station::Station>>,
    /// the player's levels and game mode (the caller sets them before `input`)
    pub levels: i32,
    pub creative: bool,
    /// the player's enchantment seed (`XpSeed`; a new one after enchanting)
    pub seed: i32,
    /// levels the menu took since the caller last looked
    pub spent: i32,
    /// the anvil a result was taken from (it may wear)
    pub anvil_used: Option<[i32; 3]>,
    /// a block's screen: its title's key, the blocks its slots are kept in
    /// (two for a double chest), whether it is the ender chest's
    pub title: String,
    pub blocks: Vec<[i32; 3]>,
    pub ender: bool,
    /// a furnace's burn and cook progress, updated by the game:
    /// lit remaining, lit total, cooking time spent, cooking total
    pub furnace: [i32; 4],
    /// the items a furnace burns (by item id), for its fuel slot
    pub fuels: Vec<bool>,
    /// a shulker box: no shulker box goes in (`ShulkerBoxSlot.mayPlace`)
    pub no_boxes: bool,
    /// a trading screen's merchant (trading.rs)
    pub merchant: Option<Box<crate::trading::Merchant>>,
    /// what the crafting result gave since the game last looked (`crafted` statistics)
    pub crafted: Vec<(u16, u8)>,
}

const W: f32 = 176.0;
const H: f32 = 166.0;
const CREATIVE_W: f32 = 195.0;
const CREATIVE_H: f32 = 136.0;
/// `MerchantScreen`'s picture: 276 wide (on a 512x256 texture)
const MERCHANT_W: f32 = 276.0;
/// the offers shown at once
const OFFER_ROWS: usize = 7;

impl Container {
    pub fn open(kind: Kind, db: &ItemDb) -> Self {
        let size = if kind == Kind::Crafting { 9 } else { 4 };
        let tab = db.tabs.iter().position(|t| t.id.ends_with("building_blocks")).unwrap_or(0);
        Self { kind, grid: vec![None; size], carried: None, focus: 0, tab, row: 0, pointer: None, scrolling: false, over: false, station: None, levels: 0, creative: false, seed: 0, spent: 0, anvil_used: None, title: String::new(), blocks: Vec::new(), ender: false, furnace: [0; 4], fuels: Vec::new(), no_boxes: false, merchant: None, crafted: Vec::new() }
    }

    /// A block's screen over the items it holds (`items`: its slots, a
    /// double chest's two halves one after the other).
    pub fn open_block(kind: Kind, items: Vec<Option<Stack>>, title: &str, blocks: Vec<[i32; 3]>, db: &ItemDb) -> Self {
        let mut c = Self::open(Kind::Inventory, db);
        c.kind = kind;
        c.grid = items;
        c.title = title.to_string();
        c.blocks = blocks;
        c.focus = 0;
        c
    }
    /// The block's slots as the screen has them now (to keep in the block).
    pub fn block_items(&self) -> &[Option<Stack>] {
        &self.grid
    }
    /// The block's slots as the block has them now (a furnace cooks on).
    pub fn set_block_items(&mut self, items: &[Option<Stack>]) {
        if items.len() == self.grid.len() {
            self.grid.copy_from_slice(items);
        }
    }

    /// The enchanting table's or anvil's menu at `pos` (`open_station`).
    #[allow(clippy::too_many_arguments)]
    pub fn open_station(which: crate::station::Which, db: &ItemDb, pos: [i32; 3], root: &std::path::Path, bookcases: i32, seed: i32, levels: i32, creative: bool) -> Self {
        let kind = match which {
            crate::station::Which::Enchanting => Kind::Enchanting,
            crate::station::Which::Anvil => Kind::Anvil,
        };
        let mut c = Self::open(Kind::Inventory, db);
        c.kind = kind;
        c.grid = vec![None; 2];
        c.station = Some(Box::new(crate::station::Station::new(which, pos, root, bookcases, i64::from(seed) ^ 0x2545_F491)));
        c.seed = seed;
        c.levels = levels;
        c.creative = creative;
        c.changed(db);
        c
    }

    /// The trading screen over `merchant` (`MerchantMenu`).
    pub fn open_merchant(merchant: crate::trading::Merchant, db: &ItemDb) -> Self {
        let mut c = Self::open(Kind::Inventory, db);
        c.kind = Kind::Merchant;
        c.grid = vec![None; 2];
        c.merchant = Some(Box::new(merchant));
        c.focus = 0;
        if let Some(m) = c.merchant.as_mut() {
            m.update(&c.grid, db);
        }
        c
    }

    /// `station_changed`.
    fn changed(&mut self, db: &ItemDb) {
        if let Some(st) = self.station.as_mut() {
            st.changed(&self.grid, db, self.seed, self.creative);
        }
    }

    /// One game tick of the open screen: the enchanting screen's book.
    pub fn tick(&mut self) {
        if let Some(st) = self.station.as_mut() {
            let input = self.grid.first().copied().flatten();
            let costs = st.offers.costs;
            st.book.tick(input, costs);
        }
    }

    /// The enchanting screen's book: its box (screen pixels), open and flip.
    pub fn book(&self, partial: f32) -> Option<(f32, f32, f32, f32)> {
        let st = self.station.as_ref().filter(|_| self.kind == Kind::Enchanting)?;
        let (ox, oy) = self.origin();
        let (open, flip) = st.book.at(partial);
        Some((ox + 14.0, oy + 14.0, open, flip))
    }

    /// Before drawing (kept for the screens that read the GUI pack).
    pub fn prepare(&mut self, _gui: &mut Gui) {}

    /// Tests: a stack into a station's slot (its menu updated).
    pub fn put(&mut self, i: usize, s: Option<Stack>, db: &ItemDb) {
        self.grid[i] = s;
        self.changed(db);
    }
    /// Tests: a station's slots.
    pub fn grid(&self) -> &[Option<Stack>] {
        &self.grid
    }
    /// Tests: an enchanting offer pressed, the anvil's result taken.
    pub fn press(&mut self, button: Option<usize>, inv: &mut Inventory, db: &ItemDb) {
        let slot = match button {
            Some(i) => Slot::Button(i),
            None => Slot::Result,
        };
        self.click(slot, false, inv, db);
    }
    /// Tests: the cursor emptied (the caller kept its stack).
    pub fn drop_carried(&mut self) {
        self.carried = None;
    }
    /// Tests: the stack on the cursor.
    pub fn carried(&self) -> Option<Stack> {
        self.carried
    }

    /// The stack on the cursor, and the open creative tab (for tests).
    pub fn state(&self) -> (Option<Stack>, usize, usize) {
        (self.carried, self.tab, self.focus)
    }

    /// Where the player is drawn (`InventoryScreen`: 26,8 to 75,78 at 30
    /// pixels a block; creative's inventory tab: 73,6 to 105,49 at 20), and
    /// what it looks towards (the pointer, else the box's top middle).
    pub fn player_box(&self, db: &ItemDb) -> Option<([f32; 4], f32, (f32, f32))> {
        let (lx, ly) = self.origin();
        let (b, scale) = match self.kind {
            Kind::Inventory => ([lx + 26.0, ly + 8.0, lx + 75.0, ly + 78.0], 30.0),
            Kind::Creative if db.tabs[self.tab].inventory => ([lx + 73.0, ly + 6.0, lx + 105.0, ly + 49.0], 20.0),
            _ => return None,
        };
        let look = self.pointer.unwrap_or(((b[0] + b[2]) / 2.0, b[1] + 10.0));
        Some((b, scale, look))
    }

    fn origin(&self) -> (f32, f32) {
        let (w, h) = self.kind.size();
        (((320.0 - w) / 2.0).floor(), ((240.0 - h) / 2.0).floor().max(0.0))
    }

    /// The slots and where they are (screen pixels, the 16x16 item spot).
    fn slots(&self, db: &ItemDb) -> Vec<(Slot, f32, f32)> {
        let (lx, ly) = self.origin();
        let mut v = Vec::new();
        match self.kind {
            Kind::Inventory => {
                v.push((Slot::Result, 154.0, 28.0));
                for i in 0..4 {
                    v.push((Slot::Grid(i), 98.0 + (i % 2) as f32 * 18.0, 18.0 + (i / 2) as f32 * 18.0));
                }
                // InventoryMenu: the armour down the left, the off hand by the player
                for k in 0..4 {
                    v.push((Slot::Armor(k), 8.0, 8.0 + k as f32 * 18.0));
                }
                v.push((Slot::Offhand, 77.0, 62.0));
            }
            Kind::Crafting => {
                v.push((Slot::Result, 124.0, 35.0));
                for i in 0..9 {
                    v.push((Slot::Grid(i), 30.0 + (i % 3) as f32 * 18.0, 17.0 + (i / 3) as f32 * 18.0));
                }
            }
            Kind::Enchanting => {
                v.push((Slot::Grid(0), 15.0, 47.0));
                v.push((Slot::Grid(1), 35.0, 47.0));
                // the offers' 108x19 buttons (their top left)
                for i in 0..3 {
                    v.push((Slot::Button(i), 60.0, 14.0 + 19.0 * i as f32));
                }
            }
            Kind::Anvil => {
                v.push((Slot::Grid(0), 27.0, 47.0));
                v.push((Slot::Grid(1), 76.0, 47.0));
                v.push((Slot::Result, 134.0, 47.0));
            }
            Kind::Chest(rows) => {
                // ChestMenu: the rows at 8 + 18c, 18 + 18r; the player's
                // inventory (rows - 4) * 18 lower than the usual 84
                for i in 0..usize::from(rows) * 9 {
                    v.push((Slot::Grid(i), 8.0 + (i % 9) as f32 * 18.0, 18.0 + (i / 9) as f32 * 18.0));
                }
                let d = (f32::from(rows) - 4.0) * 18.0;
                for k in 0..27 {
                    v.push((Slot::Inv(9 + k), 8.0 + (k % 9) as f32 * 18.0, 103.0 + d + (k / 9) as f32 * 18.0));
                }
                for j in 0..9 {
                    v.push((Slot::Inv(j), 8.0 + j as f32 * 18.0, 161.0 + d));
                }
                return v.into_iter().map(|(s, x, y)| (s, lx + x, ly + y)).collect();
            }
            Kind::Hopper => {
                // HopperMenu: 5 at 44 + 18i, 20; the inventory at 51, the hotbar 109
                for i in 0..5 {
                    v.push((Slot::Grid(i), 44.0 + i as f32 * 18.0, 20.0));
                }
                for k in 0..27 {
                    v.push((Slot::Inv(9 + k), 8.0 + (k % 9) as f32 * 18.0, 51.0 + (k / 9) as f32 * 18.0));
                }
                for j in 0..9 {
                    v.push((Slot::Inv(j), 8.0 + j as f32 * 18.0, 109.0));
                }
                return v.into_iter().map(|(s, x, y)| (s, lx + x, ly + y)).collect();
            }
            Kind::Dispenser => {
                // DispenserMenu: 3x3 at 62 + 18c, 17 + 18r
                for i in 0..9 {
                    v.push((Slot::Grid(i), 62.0 + (i % 3) as f32 * 18.0, 17.0 + (i / 3) as f32 * 18.0));
                }
            }
            Kind::Furnace(_) => {
                // AbstractFurnaceMenu: input 56,17, fuel 56,53, result 116,35
                v.push((Slot::Grid(0), 56.0, 17.0));
                v.push((Slot::Grid(1), 56.0, 53.0));
                v.push((Slot::Grid(2), 116.0, 35.0));
            }
            Kind::Merchant => {
                // MerchantScreen: the offers' 88x20 buttons at 5, 18 + 20r;
                // MerchantMenu: payments 136,37 and 162,37, the result 220,37,
                // the inventory from 108
                let shown = self.merchant.as_ref().map_or(0, |m| m.session.offers.len().saturating_sub(m.scroll).min(OFFER_ROWS));
                for r in 0..shown {
                    v.push((Slot::Button(r), 5.0, 18.0 + 20.0 * r as f32));
                }
                v.push((Slot::Grid(0), 136.0, 37.0));
                v.push((Slot::Grid(1), 162.0, 37.0));
                v.push((Slot::Result, 220.0, 37.0));
                for k in 0..27 {
                    v.push((Slot::Inv(9 + k), 108.0 + (k % 9) as f32 * 18.0, 84.0 + (k / 9) as f32 * 18.0));
                }
                for j in 0..9 {
                    v.push((Slot::Inv(j), 108.0 + j as f32 * 18.0, 142.0));
                }
                return v.into_iter().map(|(s, x, y)| (s, lx + x, ly + y)).collect();
            }
            Kind::Creative => {
                for (t, tab) in db.tabs.iter().enumerate() {
                    if tab.hotbar || tab.search {
                        continue;
                    }
                    let (x, y) = self.tab_pos(t, db);
                    v.push((Slot::Header(t), x - lx + 5.0, y - ly + if tab.top { 9.0 } else { 7.0 }));
                }
                if !db.tabs[self.tab].inventory {
                    for i in 0..45 {
                        v.push((Slot::Tab(i), 9.0 + (i % 9) as f32 * 18.0, 18.0 + (i / 9) as f32 * 18.0));
                    }
                } else {
                    // `CreativeModeInventoryScreen.selectTab` for the inventory:
                    // the main 27 at 9 + 18k, 54 + 18r; the bin at 173, 112
                    for k in 0..27 {
                        v.push((Slot::Inv(9 + k), 9.0 + (k % 9) as f32 * 18.0, 54.0 + (k / 9) as f32 * 18.0));
                    }
                    v.push((Slot::Destroy, 173.0, 112.0));
                    // the armour two by two beside the player, the off hand left of it
                    for k in 0..4 {
                        v.push((Slot::Armor(k), 54.0 + (k / 2) as f32 * 54.0, 6.0 + (k % 2) as f32 * 27.0));
                    }
                    v.push((Slot::Offhand, 35.0, 20.0));
                }
                for i in 0..9 {
                    v.push((Slot::Inv(i), 9.0 + i as f32 * 18.0, 112.0));
                }
                return v.into_iter().map(|(s, x, y)| (s, lx + x, ly + y)).collect();
            }
        }
        for k in 0..27 {
            v.push((Slot::Inv(9 + k), 8.0 + (k % 9) as f32 * 18.0, 84.0 + (k / 9) as f32 * 18.0));
        }
        for j in 0..9 {
            v.push((Slot::Inv(j), 8.0 + j as f32 * 18.0, 142.0));
        }
        v.into_iter().map(|(s, x, y)| (s, lx + x, ly + y)).collect()
    }

    /// creative: a tab header's top-left (`getTabX`, `getTabY`: 27 apart, above or below)
    fn tab_pos(&self, t: usize, db: &ItemDb) -> (f32, f32) {
        let (lx, ly) = self.origin();
        let tab = &db.tabs[t];
        let mut x = lx + 27.0 * tab.column as f32;
        if tab.column == 6 {
            x = lx + CREATIVE_W - 27.0 + 1.0;
        }
        let y = if tab.top { ly - 28.0 } else { ly + CREATIVE_H - 4.0 };
        (x, y)
    }

    fn tab_item(&self, db: &ItemDb, i: usize) -> Option<Stack> {
        let items = &db.tabs[self.tab].items;
        items.get(self.row * 9 + i).copied()
    }

    fn get(&self, inv: &Inventory, db: &ItemDb, s: Slot) -> Option<Stack> {
        match s {
            Slot::Result if self.kind == Kind::Anvil => self.station.as_ref().and_then(|st| st.result(db)),
            Slot::Result if self.kind == Kind::Merchant => self.merchant.as_ref().and_then(|m| m.result),
            Slot::Result => db.craft(&self.grid, if self.kind == Kind::Crafting { 3 } else { 2 }),
            Slot::Button(_) => None,
            Slot::Grid(i) => self.grid[i],
            Slot::Inv(i) => inv.slots[i],
            Slot::Tab(i) => self.tab_item(db, i),
            Slot::Header(_) | Slot::Destroy => None,
            Slot::Armor(k) => inv.armor[k],
            Slot::Offhand => inv.offhand,
        }
    }
    fn set(&mut self, inv: &mut Inventory, s: Slot, v: Option<Stack>) {
        match s {
            Slot::Grid(i) => self.grid[i] = v,
            Slot::Inv(i) => inv.slots[i] = v,
            Slot::Armor(k) => inv.armor[k] = v,
            Slot::Offhand => inv.offhand = v,
            _ => {}
        }
    }

    /// Handles the keys; false once the screen closes (its grid and the
    /// carried stack back into the inventory).
    pub fn input(&mut self, nav: &Nav, inv: &mut Inventory, db: &ItemDb) -> bool {
        // creative: 1 and 3 page through the tabs too (as the hotbar keys)
        if self.kind == Kind::Creative && (nav.text.contains(&'1') || nav.text.contains(&'3')) {
            let n = db.tabs.len();
            let step = if nav.text.contains(&'3') { 1 } else { n - 1 };
            let mut t = self.tab;
            for _ in 0..n {
                t = (t + step) % n;
                if !db.tabs[t].hotbar && !db.tabs[t].search {
                    break;
                }
            }
            self.tab = t;
            self.row = 0;
        }
        let before = self.grid.clone();
        if self.kind == Kind::Anvil && self.grid[0].is_some() && !nav.text.is_empty() {
            // AnvilScreen's EditBox (50 characters), then `setItemName`
            if let Some(st) = self.station.as_mut() {
                for &c in &nav.text {
                    if c == '\u{8}' {
                        st.name.pop();
                    } else if st.name.chars().count() < 50 {
                        st.name.push(c);
                    }
                }
            }
            self.changed(db);
        }
        let typing = self.kind == Kind::Anvil && self.grid[0].is_some();
        if nav.back || (!typing && nav.text.iter().any(|&c| c == 'e' || c == 'E')) {
            // a block's slots stay in the block; a crafting grid comes back
            let grid: Vec<Stack> = if self.kind.stores() { Vec::new() } else { self.grid.drain(..).flatten().collect() };
            for s in grid.into_iter().chain(self.carried.take()) {
                let _ = inv.add(db, s);
            }
            return false;
        }
        self.pointer = nav.pointer;
        if let Some((px, py)) = nav.pointer {
            // the slot under the pointer (`findSlot`: its 16x16 spot and the pixel around it)
            let slots = self.slots(db);
            let under = slots.iter().position(|&(slot, x, y)| {
                let (w, h) = match slot {
                    Slot::Header(_) => (26.0, 26.0),
                    Slot::Button(_) if self.kind == Kind::Merchant => (88.0, 20.0),
                    Slot::Button(_) => (108.0, 19.0),
                    _ => (18.0, 18.0),
                };
                let (x0, y0) = match slot {
                    Slot::Header(_) => (x - 5.0, y - 5.0),
                    Slot::Button(_) => (x, y),
                    _ => (x - 1.0, y - 1.0),
                };
                px >= x0 && px < x0 + w && py >= y0 && py < y0 + h
            });
            self.over = under.is_some();
            if let Some(i) = under
                && (nav.moved || nav.click)
            {
                self.focus = i;
            }
            // creative: the scrollbar (`CreativeModeInventoryScreen.insideScrollbar`), dragged
            let (lx, ly) = self.origin();
            let rows = db.tabs[self.tab].items.len().div_ceil(9);
            let on_bar = self.kind == Kind::Creative && !db.tabs[self.tab].inventory && rows > 5 && px >= lx + 175.0 && px < lx + 189.0 && py >= ly + 18.0 && py < ly + 130.0;
            if nav.click {
                self.scrolling = on_bar;
            }
            if !nav.drag {
                self.scrolling = false;
            }
            if self.scrolling {
                let t = ((py - (ly + 18.0) - 7.5) / (112.0 - 18.0 - 15.0)).clamp(0.0, 1.0);
                self.row = (t * (rows - 5) as f32).round() as usize;
            } else if nav.click
                && let Some(i) = under
            {
                self.click(slots[i].0, false, inv, db);
            }
        }
        let slots = self.slots(db);
        self.focus = self.focus.min(slots.len() - 1);
        let (_, fx, fy) = slots[self.focus];
        // the nearest slot that way
        let mut go = |dx: f32, dy: f32| {
            // creative: down on the grid's last row (up on its first) scrolls
            // while the tab has rows there, as the mouse wheel does
            if let (Kind::Creative, Slot::Tab(i)) = (self.kind, slots[self.focus].0) {
                let rows = db.tabs[self.tab].items.len().div_ceil(9);
                if dy > 0.0 && i / 9 == 4 && self.row + 5 < rows {
                    self.row += 1;
                    return;
                }
                if dy < 0.0 && i / 9 == 0 && self.row > 0 {
                    self.row -= 1;
                    return;
                }
            }
            // the offer list: down on its last row (up on its first) scrolls
            if let (Kind::Merchant, Slot::Button(r), Some(m)) = (self.kind, slots[self.focus].0, self.merchant.as_mut()) {
                if dy > 0.0 && r + 1 == OFFER_ROWS && m.scroll + OFFER_ROWS < m.session.offers.len() {
                    m.scroll += 1;
                    return;
                }
                if dy < 0.0 && r == 0 && m.scroll > 0 {
                    m.scroll -= 1;
                    return;
                }
            }
            let best = slots
                .iter()
                .enumerate()
                .filter(|(_, (_, x, y))| (x - fx) * dx + (y - fy) * dy > 4.0)
                .min_by_key(|(_, (_, x, y))| {
                    let along = (x - fx) * dx + (y - fy) * dy;
                    let across = ((x - fx) * dy).abs() + ((y - fy) * dx).abs();
                    (along + across * 2.0) as i32
                });
            match best {
                Some((i, _)) => self.focus = i,
                // creative: past the grid's last row, the tab scrolls
                None if self.kind == Kind::Creative && matches!(slots[self.focus].0, Slot::Tab(_)) => {
                    let rows = db.tabs[self.tab].items.len().div_ceil(9);
                    if dy > 0.0 && self.row + 5 < rows {
                        self.row += 1;
                    } else if dy < 0.0 && self.row > 0 {
                        self.row -= 1;
                    }
                }
                None => {}
            }
        };
        if nav.up {
            go(0.0, -1.0);
        }
        if nav.down {
            go(0.0, 1.0);
        }
        if nav.left {
            go(-1.0, 0.0);
        }
        if nav.right {
            go(1.0, 0.0);
        }
        // creative: Tab opens the next tab
        if nav.tab && self.kind == Kind::Creative {
            let n = db.tabs.len();
            for k in 1..=n {
                let t = (self.tab + k) % n;
                if !db.tabs[t].hotbar && !db.tabs[t].search {
                    self.tab = t;
                    self.row = 0;
                    break;
                }
            }
        }
        let right = nav.text.contains(&'\u{8}') && !typing;
        if nav.select || right {
            let slot = self.slots(db)[self.focus].0;
            self.click(slot, right, inv, db);
        }
        if self.station.is_some() && self.grid != before {
            self.changed(db);
        }
        if self.grid != before
            && let Some(m) = self.merchant.as_mut()
        {
            m.update(&self.grid, db);
        }
        true
    }

    /// `AbstractContainerMenu.doClick` with ClickType.PICKUP.
    fn click(&mut self, slot: Slot, right: bool, inv: &mut Inventory, db: &ItemDb) {
        // the trading screen: an offer pressed (`tryMoveItems`), the result taken (`onTake`)
        if self.kind == Kind::Merchant {
            match slot {
                Slot::Button(r) => {
                    if let Some(m) = self.merchant.as_mut() {
                        let index = r + m.scroll;
                        m.select(index, &mut self.grid, inv, db);
                    }
                    return;
                }
                Slot::Result => {
                    let Some(m) = self.merchant.as_mut() else { return };
                    let Some(result) = m.result else { return };
                    let fits = match self.carried {
                        None => true,
                        Some(c) => c.same(&result) && c.count as u16 + result.count as u16 <= db.max(c.item) as u16,
                    };
                    if !fits {
                        return;
                    }
                    self.carried = Some(match self.carried {
                        None => result,
                        Some(c) => Stack { count: c.count + result.count, ..c },
                    });
                    m.take(&mut self.grid, db);
                    return;
                }
                _ => {}
            }
        }
        // the enchanting table: an offer bought (`click_enchant`)
        if let (Slot::Button(i), Some(st)) = (slot, self.station.as_mut()) {
            if let Some(levels) = st.click_enchant(i, &mut self.grid, db, self.seed, self.levels, self.creative) {
                self.spent += levels;
                self.levels -= levels;
                self.seed = st.next_seed();
                self.changed(db);
            }
            return;
        }
        // the anvil's result (`AnvilMenu.onTake`)
        if let (Slot::Result, Kind::Anvil) = (slot, self.kind) {
            let Some(st) = self.station.as_mut() else { return };
            if self.carried.is_none() && st.may_take(self.levels, self.creative) && let Some(r) = st.result(db) {
                self.carried = Some(r);
                let cost = st.take_anvil(&mut self.grid, self.creative);
                self.spent += cost;
                self.levels -= cost;
                self.anvil_used = Some(st.pos);
                self.changed(db);
            }
            return;
        }
        // the enchanting slots: one item to enchant, only lapis beside it
        if self.kind == Kind::Enchanting && let Slot::Grid(i) = slot {
            let lapis = db.item("minecraft:lapis_lazuli");
            if let Some(c) = self.carried {
                if i == 1 && Some(c.item) != lapis {
                    return;
                }
                if i == 0 {
                    if self.grid[0].is_none() {
                        self.grid[0] = Some(Stack { count: 1, ..c });
                        self.carried = (c.count > 1).then_some(Stack { count: c.count - 1, ..c });
                    } else if c.count == 1 {
                        std::mem::swap(&mut self.grid[0], &mut self.carried);
                    }
                    return;
                }
            }
        }
        // a furnace's result is only taken (`FurnaceResultSlot.mayPlace`), its
        // fuel slot takes what burns and buckets (`FurnaceFuelSlot`); a shulker
        // box no shulker box (`ShulkerBoxSlot`)
        if let Slot::Grid(i) = slot
            && let Some(c) = self.carried
        {
            let id: &str = &db.items[c.item as usize].id;
            let refused = match self.kind {
                Kind::Furnace(_) if i == 2 => true,
                Kind::Furnace(_) if i == 1 => !(self.fuels.get(c.item as usize).copied().unwrap_or(false) || id == "minecraft:bucket"),
                _ => self.no_boxes && id.ends_with("shulker_box"),
            };
            if refused {
                // a result slot still takes onto a carried stack of the same item
                if let (Kind::Furnace(_), 2, Some(h)) = (self.kind, i, self.grid[2])
                    && h.same(&c)
                    && !right
                {
                    let room = db.max(c.item).saturating_sub(c.count);
                    let take = room.min(h.count);
                    self.carried = Some(Stack { count: c.count + take, ..c });
                    self.grid[2] = (h.count > take).then_some(Stack { count: h.count - take, ..h });
                }
                return;
            }
        }
        match slot {
            Slot::Header(t) => {
                self.tab = t;
                self.row = 0;
            }
            Slot::Button(_) => {}
            // the bin: the carried stack gone
            Slot::Destroy => self.carried = None,
            Slot::Tab(i) => {
                // creative: a full stack of it (right: one), or the carried one gone
                if self.carried.is_some() {
                    self.carried = None;
                } else if let Some(s) = self.tab_item(db, i) {
                    self.carried = Some(Stack { count: if right { 1 } else { db.max(s.item) }, ..s });
                }
            }
            Slot::Result => {
                let size = if self.kind == Kind::Crafting { 3 } else { 2 };
                let Some(result) = db.craft(&self.grid, size) else { return };
                let fits = match self.carried {
                    None => true,
                    Some(c) => c.same(&result) && c.count as u16 + result.count as u16 <= db.max(c.item) as u16,
                };
                if !fits {
                    return;
                }
                // `ResultSlot.checkTakeAchievements`: the crafted statistic
                self.crafted.push((result.item, result.count));
                // ResultSlot.onTake: one of each ingredient used up
                for g in self.grid.iter_mut() {
                    if let Some(s) = g {
                        s.count -= 1;
                        if s.count == 0 {
                            *g = None;
                        }
                    }
                }
                self.carried = Some(match self.carried {
                    None => result,
                    Some(c) => Stack { count: c.count + result.count, ..c },
                });
            }
            Slot::Armor(k) => {
                // `ArmorSlot.mayPlace`: only what goes on that part of the body, one at a time
                let here = self.get(inv, db, slot);
                match self.carried {
                    Some(c) => {
                        let fits = db.equip.get(&db.items[c.item as usize].id).is_some_and(|s| s == crate::items::ARMOR_SLOTS[k]);
                        if !fits {
                            return;
                        }
                        let one = Stack { count: 1, ..c };
                        if here.is_none() {
                            self.set(inv, slot, Some(one));
                            self.carried = (c.count > 1).then_some(Stack { count: c.count - 1, ..c });
                        } else if c.count == 1 {
                            self.set(inv, slot, Some(one));
                            self.carried = here;
                        }
                    }
                    None => {
                        self.carried = here;
                        self.set(inv, slot, None);
                    }
                }
            }
            Slot::Grid(_) | Slot::Inv(_) | Slot::Offhand => {
                let here = self.get(inv, db, slot);
                match (here, self.carried) {
                    (None, None) => {}
                    (Some(h), None) => {
                        // take it all, or half (rounded up)
                        let take = if right { h.count.div_ceil(2) } else { h.count };
                        self.carried = Some(Stack { count: take, ..h });
                        let left = h.count - take;
                        self.set(inv, slot, (left > 0).then_some(Stack { count: left, ..h }));
                    }
                    (None, Some(c)) => {
                        let put = if right { 1 } else { c.count };
                        self.set(inv, slot, Some(Stack { count: put, ..c }));
                        self.carried = (c.count > put).then_some(Stack { count: c.count - put, ..c });
                    }
                    (Some(h), Some(c)) if h.same(&c) => {
                        let room = db.max(h.item).saturating_sub(h.count);
                        let put = room.min(if right { 1 } else { c.count });
                        self.set(inv, slot, Some(Stack { count: h.count + put, ..h }));
                        self.carried = (c.count > put).then_some(Stack { count: c.count - put, ..c });
                    }
                    (Some(h), Some(c)) => {
                        // different items: swap
                        self.set(inv, slot, Some(c));
                        self.carried = Some(h);
                    }
                }
            }
        }
    }

    /// The screen into `batch` (the game is drawn under it).
    pub fn draw(&self, gui: &Gui, batch: &mut HudBatch, inv: &Inventory, db: &ItemDb) {
        let atlas = &gui.atlas;
        let (w, h) = (batch.width, batch.height);
        // Screen.renderTransparentBackground: the world dimmed
        batch.fill_gradient(atlas, (0.0, 0.0, w, h), 0xC010_1010, 0xD010_1010);
        let (lx, ly) = self.origin();
        let label = |batch: &mut HudBatch, key: &str, x: f32, y: f32| {
            batch.text_styled(atlas, &Text::translate(key, &[]), lx + x, ly + y, rgba(0x40, 0x40, 0x40, 255), false);
        };
        match self.kind {
            Kind::Inventory => {
                batch.sprite_region(atlas, "gui/container/inventory", [lx, ly, W, H], 256.0, 256.0);
                label(batch, "container.crafting", 97.0, 8.0);
            }
            Kind::Crafting => {
                batch.sprite_region(atlas, "gui/container/crafting_table", [lx, ly, W, H], 256.0, 256.0);
                label(batch, "container.crafting", 29.0, 6.0);
                label(batch, "container.inventory", 8.0, H - 94.0);
            }
            Kind::Creative => self.draw_creative_back(gui, batch, db),
            Kind::Enchanting => {
                batch.sprite_region(atlas, "gui/container/enchanting_table", [lx, ly, W, H], 256.0, 256.0);
                label(batch, "container.enchant", 12.0, 5.0);
                label(batch, "container.inventory", 8.0, H - 94.0);
            }
            Kind::Anvil => {
                batch.sprite_region(atlas, "gui/container/anvil", [lx, ly, W, H], 256.0, 256.0);
                label(batch, "container.repair", 60.0, 6.0);
                label(batch, "container.inventory", 8.0, H - 94.0);
            }
            Kind::Chest(rows) => {
                // ContainerScreen.renderBg: the rows' part of generic_54, then its inventory part
                let top = f32::from(rows) * 18.0 + 17.0;
                region(batch, gui, "gui/container/generic_54", [0.0, 0.0, W, top], [lx, ly]);
                region(batch, gui, "gui/container/generic_54", [0.0, 126.0, W, 96.0], [lx, ly + top]);
                label(batch, &self.title, 8.0, 6.0);
                label(batch, "container.inventory", 8.0, 114.0 + 18.0 * f32::from(rows) - 94.0);
            }
            Kind::Hopper => {
                batch.sprite_region(atlas, "gui/container/hopper", [lx, ly, W, 133.0], 256.0, 256.0);
                label(batch, &self.title, 8.0, 6.0);
                label(batch, "container.inventory", 8.0, 133.0 - 94.0);
            }
            Kind::Dispenser => {
                batch.sprite_region(atlas, "gui/container/dispenser", [lx, ly, W, H], 256.0, 256.0);
                let t = Text::translate(&self.title, &[]);
                let tw = atlas.font.width_text(&t);
                batch.text_styled(atlas, &t, lx + ((W - tw) / 2.0).floor(), ly + 6.0, rgba(0x40, 0x40, 0x40, 255), false);
                label(batch, "container.inventory", 8.0, H - 94.0);
            }
            Kind::Merchant => self.draw_merchant(gui, batch, db),
            Kind::Furnace(k) => {
                let picture = ["gui/container/furnace", "gui/container/smoker", "gui/container/blast_furnace"][usize::from(k.min(2))];
                batch.sprite_region(atlas, picture, [lx, ly, W, H], 256.0, 256.0);
                let t = Text::translate(&self.title, &[]);
                let tw = atlas.font.width_text(&t);
                batch.text_styled(atlas, &t, lx + ((W - tw) / 2.0).floor(), ly + 6.0, rgba(0x40, 0x40, 0x40, 255), false);
                label(batch, "container.inventory", 8.0, H - 94.0);
                // AbstractFurnaceScreen.renderBg: the flame from the bottom
                // (litProgress, 14 high), the arrow from the left (burnProgress, 24 wide)
                let [lit, lit_total, spent, total] = self.furnace;
                if lit > 0 {
                    let progress = (lit as f32 / lit_total.max(1) as f32).clamp(0.0, 1.0);
                    let h = (progress * 13.0).ceil() + 1.0;
                    region(batch, gui, "gui/sprites/container/furnace/lit_progress", [0.0, 14.0 - h, 14.0, h], [lx + 56.0, ly + 36.0 + 14.0 - h]);
                }
                if total > 0 && spent > 0 {
                    let w = ((spent as f32 / total as f32).clamp(0.0, 1.0) * 24.0).ceil();
                    region(batch, gui, "gui/sprites/container/furnace/burn_progress", [0.0, 0.0, w, 16.0], [lx + 79.0, ly + 34.0]);
                }
            }
        }
        let mut station_tooltip: Option<Vec<Text>> = None;
        if let Some(st) = self.station.as_ref() {
            station_tooltip = self.draw_station(gui, batch, db, st);
        }
        let slots = self.slots(db);
        for (i, &(slot, x, y)) in slots.iter().enumerate() {
            if let Slot::Header(_) | Slot::Button(_) = slot {
                continue;
            }
            if let Some(s) = self.get(inv, db, slot) {
                item(gui, batch, db, s, x, y, !matches!(slot, Slot::Tab(_)));
            } else if let Slot::Armor(k) = slot {
                batch.sprite(atlas, ARMOR_ICONS[k], x, y);
            } else if let Slot::Offhand = slot {
                batch.sprite(atlas, "gui/sprites/container/slot/shield", x, y);
            }
            if i == self.focus && (self.pointer.is_none() || self.over) {
                // the hovered slot's highlight (AbstractContainerScreen.renderSlotHighlight)
                batch.fill(atlas, x, y, 16.0, 16.0, 0x80FF_FFFF);
            }
        }
        if self.kind == Kind::Creative {
            self.draw_creative_front(gui, batch, db);
        }
        let (_, fx, fy) = slots[self.focus.min(slots.len() - 1)];
        // under the pointer: the stack centred on it, the tooltip beside it
        let (cx, cy, tx, ty) = match self.pointer {
            Some((px, py)) => (px - 8.0, py - 8.0, px, py),
            None => (fx + 9.0, fy - 9.0, fx + 8.0, fy + 8.0),
        };
        match self.carried {
            // the carried stack follows the cursor (up and right of the slot, so both show)
            Some(c) => item(gui, batch, db, c, cx, cy, true),
            None => {
                let focused = self.get(inv, db, slots[self.focus.min(slots.len() - 1)].0);
                let lines = match (slots[self.focus.min(slots.len() - 1)].0, focused) {
                    (Slot::Header(t), _) => vec![Text::literal(Text::translate(&db.tabs[t].title, &[]).plain())],
                    (_, Some(s)) => crate::tooltip::lines(db, s),
                    _ => Vec::new(),
                };
                let lines = station_tooltip.clone().filter(|_| matches!(slots[self.focus.min(slots.len() - 1)].0, Slot::Button(_))).unwrap_or(lines);
                let lines = match slots[self.focus.min(slots.len() - 1)].0 {
                    Slot::Button(r) if self.kind == Kind::Merchant => self.merchant_tooltip(db, r).unwrap_or(lines),
                    _ => lines,
                };
                if !lines.is_empty() && (self.pointer.is_none() || self.over) {
                    ui::tooltip(batch, atlas, &lines, (tx, ty));
                }
            }
        }
    }

    /// `MerchantScreen`: the picture, title and level, the experience bar,
    /// the scroller, the offers (a discounted price struck through), an
    /// out-of-stock offer's cross.
    fn draw_merchant(&self, gui: &Gui, batch: &mut HudBatch, db: &ItemDb) {
        let atlas = &gui.atlas;
        let Some(m) = self.merchant.as_ref() else { return };
        let (lx, ly) = self.origin();
        let grey = rgba(0x40, 0x40, 0x40, 255);
        region(batch, gui, "gui/container/villager", [0.0, 0.0, MERCHANT_W, H], [lx, ly]);
        let s = &m.session;
        let tr = |k: &str| Text::translate(k, &[]).plain();
        let title = if s.villager {
            let level = tr(&format!("merchant.level.{}", s.level.clamp(1, 5)));
            tr("merchant.title").replacen("%s", &m.name, 1).replacen("%s", &level, 1)
        } else {
            m.name.clone()
        };
        let tw = HudBatch::text_width(atlas, &title);
        batch.text(atlas, &title, lx + 49.0 + 138.0 - (tw / 2.0).floor(), ly + 6.0, grey, false);
        let trades = tr("merchant.trades");
        let tw = HudBatch::text_width(atlas, &trades);
        batch.text(atlas, &trades, lx + 5.0 - (tw / 2.0).floor() + 48.0, ly + 6.0, grey, false);
        batch.text(atlas, &tr("container.inventory"), lx + 107.0, ly + 72.0, grey, false);
        if s.offers.get(s.selection_hint).is_some_and(|o| o.out_of_stock()) {
            batch.sprite(atlas, "gui/sprites/container/villager/out_of_stock", lx + 182.0, ly + 35.0);
        }
        // the experience bar (levels 1-4)
        if s.villager && s.level < 5 {
            batch.sprite(atlas, "gui/sprites/container/villager/experience_bar_background", lx + 136.0, ly + 16.0);
            let min = horizon_motion_core::merchant::min_xp(s.level);
            if s.xp >= min && horizon_motion_core::merchant::can_level_up(s.level) {
                let mult = 102.0 / (horizon_motion_core::merchant::max_xp(s.level) - min) as f32;
                let w = (mult * (s.xp - min) as f32).floor().min(102.0);
                region(batch, gui, "gui/sprites/container/villager/experience_bar_current", [0.0, 0.0, w, 5.0], [lx + 136.0, ly + 16.0]);
                if s.future_xp > 0 {
                    let fw = (s.future_xp as f32 * mult).floor().min(102.0 - w);
                    region(batch, gui, "gui/sprites/container/villager/experience_bar_result", [w, 0.0, fw, 5.0], [lx + 136.0 + w, ly + 16.0]);
                }
            }
        }
        // the scroller
        let steps = s.offers.len() as i32 + 1 - OFFER_ROWS as i32;
        if steps > 1 {
            let left = 139 - (27 + (steps - 1) * 139 / steps);
            let step = 1 + left / steps + 139 / steps;
            let mut y = (m.scroll as i32 * step).min(113);
            if m.scroll as i32 == steps - 1 {
                y = 113;
            }
            batch.sprite(atlas, "gui/sprites/container/villager/scroller", lx + 94.0, ly + 18.0 + y as f32);
        } else {
            batch.sprite(atlas, "gui/sprites/container/villager/scroller_disabled", lx + 94.0, ly + 18.0);
        }
        // the offers
        let slots = self.slots(db);
        let focused = match slots.get(self.focus) {
            Some((Slot::Button(r), _, _)) => Some(*r),
            _ => None,
        };
        for (row, offer) in s.offers.iter().skip(m.scroll).take(OFFER_ROWS).enumerate() {
            let (bx, by) = (lx + 5.0, ly + 18.0 + 20.0 * row as f32);
            let sprite = if focused == Some(row) { "gui/sprites/widget/button_highlighted" } else { "gui/sprites/widget/button" };
            batch.sprite_scaled(atlas, sprite, bx, by, 88.0, 20.0, u32::MAX);
            let y = ly + 16.0 + 1.0 + 20.0 * row as f32 + 2.0;
            let x = lx + 10.0;
            let base = offer.base_cost_a.stack.count;
            let cost = offer.cost_a(&m.data.ench.items);
            if let Some(cs) = db.from_stack(&cost) {
                if base == cost.count {
                    item(gui, batch, db, cs, x, y, true);
                } else {
                    // discounted: the base price struck through, then the new one
                    item(gui, batch, db, Stack { count: 1, ..cs }, x, y, false);
                    let t = base.to_string();
                    batch.text(atlas, &t, x + 17.0 - HudBatch::text_width(atlas, &t), y + 9.0, u32::MAX, true);
                    let t = cost.count.to_string();
                    batch.text(atlas, &t, x + 14.0 + 17.0 - HudBatch::text_width(atlas, &t), y + 9.0, u32::MAX, true);
                    batch.sprite(atlas, "gui/sprites/container/villager/discount_strikethrough", x + 7.0, y + 12.0);
                }
            }
            if let Some(b) = offer.cost_b().and_then(|b| db.from_stack(&b)) {
                item(gui, batch, db, b, lx + 40.0, y, true);
            }
            let arrow = if offer.out_of_stock() { "trade_arrow_out_of_stock" } else { "trade_arrow" };
            batch.sprite(atlas, &format!("gui/sprites/container/villager/{arrow}"), lx + 60.0, y + 3.0);
            if let Some(r) = db.from_stack(&offer.result) {
                item(gui, batch, db, r, lx + 73.0, y, true);
            }
        }
    }

    /// The hovered offer's tooltip: the result's (the costs' at their places).
    fn merchant_tooltip(&self, db: &ItemDb, row: usize) -> Option<Vec<Text>> {
        let m = self.merchant.as_ref()?;
        let offer = m.session.offers.get(row + m.scroll)?;
        let s = db.from_stack(&offer.result)?;
        Some(crate::tooltip::lines(db, s))
    }

    /// The enchanting table's offers (`EnchantmentScreen.extractRenderState`)
    /// or the anvil's rename box, error and cost (`AnvilScreen`); the hovered
    /// offer's tooltip.
    fn draw_station(&self, gui: &Gui, batch: &mut HudBatch, db: &ItemDb, st: &crate::station::Station) -> Option<Vec<Text>> {
        let atlas = &gui.atlas;
        let (ox, oy) = self.origin();
        let argb = |c: i32| -> u32 {
            let c = c as u32;
            rgba((c >> 16 & 255) as u8, (c >> 8 & 255) as u8, (c & 255) as u8, (c >> 24 & 255) as u8)
        };
        let focused = self.slots(db).get(self.focus).map(|s| s.0);
        let mut tooltip = None;
        match self.kind {
            Kind::Enchanting => {
                if self.grid[1].is_none() {
                    batch.sprite(atlas, "gui/sprites/container/slot/lapis_lazuli", ox + 35.0, oy + 47.0);
                }
                let mut names = horizon_core::random::LegacyRandom::new(i64::from(self.seed));
                let gold = self.grid[1].map_or(0, |l| i32::from(l.count));
                let level = self.levels;
                for i in 0..3 {
                    use horizon_core::random::RandomSource;
                    let (bx, by, bw, bh) = (60.0, 14.0 + 19.0 * i as f32, 108.0, 19.0);
                    let cost = st.offers.costs[i];
                    if cost == 0 {
                        batch.sprite_scaled(atlas, "gui/sprites/container/enchanting_table/enchantment_slot_disabled", ox + bx, oy + by, bw, bh, u32::MAX);
                        continue;
                    }
                    let cost_text = cost.to_string();
                    let text_width = 86.0 - HudBatch::text_width(atlas, &cost_text);
                    let count = names.next_int_bound(2).unwrap_or(0) + 3;
                    let words: Vec<&str> = (0..count).map(|_| crate::station::WORDS[names.next_int_bound(crate::station::WORDS.len() as i32).unwrap_or(0) as usize]).collect();
                    let message = words.join(" ");
                    let hover = focused == Some(Slot::Button(i)) && (self.pointer.is_none() || self.over);
                    let disabled = (gold < i as i32 + 1 || level < cost) && !self.creative;
                    let col = if disabled {
                        batch.sprite_scaled(atlas, "gui/sprites/container/enchanting_table/enchantment_slot_disabled", ox + bx, oy + by, bw, bh, u32::MAX);
                        batch.sprite(atlas, &format!("gui/sprites/container/enchanting_table/level_{}_disabled", i + 1), ox + bx + 1.0, oy + by + 1.0);
                        let c = ((-9937334i32) & 16711422) >> 1;
                        self.galactic(gui, batch, &message, ox + bx + 20.0, oy + by + 2.0, text_width, argb(c | 0xFF00_0000u32 as i32));
                        -12550384
                    } else {
                        let sprite = if hover { "enchantment_slot_highlighted" } else { "enchantment_slot" };
                        batch.sprite_scaled(atlas, &format!("gui/sprites/container/enchanting_table/{sprite}"), ox + bx, oy + by, bw, bh, u32::MAX);
                        batch.sprite(atlas, &format!("gui/sprites/container/enchanting_table/level_{}", i + 1), ox + bx + 1.0, oy + by + 1.0);
                        self.galactic(gui, batch, &message, ox + bx + 20.0, oy + by + 2.0, text_width, argb(if hover { -128 } else { -9937334 }));
                        -8323296
                    };
                    let cw = HudBatch::text_width(atlas, &cost_text);
                    batch.text(atlas, &cost_text, ox + bx + 20.0 + 86.0 - cw, oy + by + 9.0, argb(col), true);
                    // the clue (EnchantmentScreen.extractRenderState's tooltip)
                    if hover && let Some((id, l)) = &st.offers.clues[i] {
                        let tr = |k: &str, f: &str| {
                            let t = Text::translate(k, &[]).plain();
                            if t == k { f.to_owned() } else { t }
                        };
                        let key = format!("enchantment.{}", id.replace(':', "."));
                        let mut name = tr(&key, id);
                        if *l != 1 || db.enchant_names.max_level.get(&**id).copied().unwrap_or(1) != 1 {
                            name = format!("{name} {}", tr(&format!("enchantment.level.{l}"), &horizon_motion_core::enchant::level_name(*l)));
                        }
                        let mut lines = vec![Text::literal(tr("container.enchant.clue", "%s . . . ?").replace("%s", &name))];
                        if !self.creative {
                            lines.push(Text::literal(""));
                            if level < cost {
                                lines.push(Text::colored(tr("container.enchant.level.requirement", "Level Requirement: %s").replace("%s", &cost.to_string()), 0xFF5555));
                            } else {
                                let n = i + 1;
                                let lapis = if n == 1 { tr("container.enchant.lapis.one", "1 Lapis Lazuli") } else { tr("container.enchant.lapis.many", "%s Lapis Lazuli").replace("%s", &n.to_string()) };
                                lines.push(Text::colored(lapis, if gold >= n as i32 { 0xAAAAAA } else { 0xFF5555 }));
                                let levels = if n == 1 { tr("container.enchant.level.one", "1 Enchantment Level") } else { tr("container.enchant.level.many", "%s Enchantment Levels").replace("%s", &n.to_string()) };
                                lines.push(Text::colored(levels, 0xAAAAAA));
                            }
                        }
                        tooltip = Some(lines);
                    }
                }
            }
            Kind::Anvil => {
                let field = if self.grid[0].is_some() { "text_field" } else { "text_field_disabled" };
                batch.sprite_scaled(atlas, &format!("gui/sprites/container/anvil/{field}"), ox + 59.0, oy + 20.0, 110.0, 16.0, u32::MAX);
                let has_input = self.grid.iter().any(Option::is_some);
                if has_input && st.anvil.result.is_none() {
                    batch.sprite(atlas, "gui/sprites/container/anvil/error", ox + 99.0, oy + 45.0);
                }
                if self.grid[0].is_some() {
                    // the rename box's text, its caret blinking
                    let caret = if (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis()) / 300) % 2 == 0 { "_" } else { "" };
                    batch.text(atlas, &format!("{}{caret}", st.name), ox + 62.0, oy + 24.0, u32::MAX, true);
                }
                let cost = st.anvil.cost;
                if cost > 0 {
                    let mut color = argb(-8323296);
                    let line = if cost >= 40 && !self.creative {
                        color = argb(-40864);
                        Some(Text::translate("container.repair.expensive", &[]).plain())
                    } else if st.anvil.result.is_none() {
                        None
                    } else {
                        if !st.may_take(self.levels, self.creative) {
                            color = argb(-40864);
                        }
                        Some(Text::translate("container.repair.cost", &[Text::literal(cost.to_string())]).plain())
                    };
                    if let Some(line) = line {
                        let tw = HudBatch::text_width(atlas, &line);
                        let tx = 176.0 - 8.0 - tw - 2.0;
                        batch.fill(atlas, ox + tx - 2.0, oy + 67.0, 176.0 - 8.0 - (tx - 2.0), 12.0, argb(1325400064));
                        batch.text(atlas, &line, ox + tx, oy + 69.0, color, true);
                    }
                }
            }
            _ => {}
        }
        tooltip
    }

    /// Text in the Standard Galactic alphabet (the `minecraft:alt` font),
    /// cut to `max` pixels.
    #[allow(clippy::too_many_arguments)]
    fn galactic(&self, gui: &Gui, batch: &mut HudBatch, text: &str, x: f32, y: f32, max: f32, color: u32) {
        let atlas = &gui.atlas;
        let style = horizon_render_core::text::Style { font: Some("minecraft:alt".into()), ..Default::default() };
        let mut s = text.to_string();
        loop {
            let t = Text::styled(s.clone(), style.clone());
            if s.is_empty() || atlas.font.width_text(&t) <= max {
                batch.text_styled(atlas, &t, x, y, color, false);
                return;
            }
            s.pop();
        }
    }

    fn draw_creative_back(&self, gui: &Gui, batch: &mut HudBatch, db: &ItemDb) {
        let atlas = &gui.atlas;
        let (lx, ly) = self.origin();
        let tab = &db.tabs[self.tab];
        // the unselected tabs behind the window
        for (t, other) in db.tabs.iter().enumerate() {
            if t != self.tab && !other.hotbar && !other.search {
                self.draw_tab(gui, batch, db, t, false);
            }
        }
        let texture = if tab.inventory { "inventory" } else { "items" };
        batch.sprite_region(
            atlas,
            &format!("gui/container/creative_inventory/tab_{texture}"),
            [lx, ly, CREATIVE_W, CREATIVE_H],
            256.0,
            256.0,
        );
        // (the Survival Inventory tab's title is hidden: `hideTitle`)
        if !tab.inventory {
            batch.text_styled(atlas, &Text::translate(&tab.title, &[]), lx + 8.0, ly + 6.0, rgba(0x40, 0x40, 0x40, 255), false);
        }
        if !tab.inventory {
            // the scrollbar
            let rows = tab.items.len().div_ceil(9).max(5);
            let t = self.row as f32 / (rows - 5).max(1) as f32;
            let sprite = if rows > 5 { "gui/sprites/container/creative_inventory/scroller" } else { "gui/sprites/container/creative_inventory/scroller_disabled" };
            batch.sprite_scaled(atlas, sprite, lx + 175.0, ly + 18.0 + (112.0 - 18.0 - 17.0) * t, 12.0, 15.0, u32::MAX);
        }
    }

    fn draw_creative_front(&self, gui: &Gui, batch: &mut HudBatch, db: &ItemDb) {
        self.draw_tab(gui, batch, db, self.tab, true);
    }

    /// `CreativeModeInventoryScreen.extractTabButton`.
    fn draw_tab(&self, gui: &Gui, batch: &mut HudBatch, db: &ItemDb, t: usize, selected: bool) {
        let atlas = &gui.atlas;
        let tab = &db.tabs[t];
        let (x, y) = self.tab_pos(t, db);
        let n = (tab.column + 1).min(7);
        let sprite = format!(
            "gui/sprites/container/creative_inventory/tab_{}_{}_{n}",
            if tab.top { "top" } else { "bottom" },
            if selected { "selected" } else { "unselected" }
        );
        batch.sprite_scaled(atlas, &sprite, x, y, 26.0, 32.0, u32::MAX);
        if let Some(icon) = db.item(&tab.icon) {
            let iy = y + if tab.top { 9.0 } else { 7.0 } + if selected { 0.0 } else { if tab.top { 1.0 } else { -1.0 } };
            item(gui, batch, db, Stack::new(icon, 1), x + 5.0, iy, false);
        }
    }
}

/// An item at (x, y): Horizon's GUI icon, and the count when over one
/// (`GuiGraphics.renderItem`, `renderItemDecorations`).
pub fn item(gui: &Gui, batch: &mut HudBatch, db: &ItemDb, s: Stack, x: f32, y: f32, count: bool) {
    let atlas = &gui.atlas;
    if let Some(name) = crate::hud::stack_icon(gui, &db.stack(s)) {
        batch.sprite_scaled(atlas, &name, x, y, 16.0, 16.0, u32::MAX);
        // `hasFoil`: the enchantment glint over it
        if crate::tooltip::glint(db, s)
            && let Some(r) = atlas.sprites.get(&name).copied()
        {
            crate::gui::glint_quad(batch, r, x, y, 16.0, 16.0);
        }
    }
    if count && s.count > 1 {
        let text = s.count.to_string();
        let tw = HudBatch::text_width(atlas, &text);
        batch.text(atlas, &text, x + 19.0 - 2.0 - tw, y + 6.0 + 3.0, u32::MAX, true);
    }
}

/// Part of a picture (`[x, y, w, h]` in its own pixels) drawn at `at`.
fn region(batch: &mut HudBatch, gui: &Gui, name: &str, [sx, sy, w, h]: [f32; 4], at: [f32; 2]) {
    let atlas = &gui.atlas;
    let Some(r) = atlas.sprites.get(name).copied() else { return };
    // the picture's own size: a gui/container picture is 256 a side
    let (tw, th) = if name == "gui/container/villager" { (512.0, 256.0) } else if name.starts_with("gui/container/") { (256.0, 256.0) } else { (r.w as f32, r.h as f32) };
    let (du, dv) = ((r.u1 - r.u0) / tw, (r.v1 - r.v0) / th);
    let part = horizon_render_core::hud::Rect { u0: r.u0 + sx * du, v0: r.v0 + sy * dv, u1: r.u0 + (sx + w) * du, v1: r.v0 + (sy + h) * dv, w: w as u32, h: h as u32 };
    batch.rect_uv(at[0], at[1], w, h, part, u32::MAX);
}
