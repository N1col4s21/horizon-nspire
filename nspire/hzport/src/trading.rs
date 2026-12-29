//! Trading with villagers and wandering traders: horizon-client's
//! `merchant.rs` (offers from the trade sets, prices, demand, experience,
//! level-ups) and its `MerchantMenu` (menu.rs: `merchant_update`,
//! `merchant_select`, `merchant_take`), over the port's inventory.
//!
//! The data: `nspire-trades.json`, what `Trades::load` reads (the villager
//! trades, their tags, the trade sets, the potion tags) in one file, read
//! with the enchanting data (enchanted books, enchanted tools) only while a
//! trading screen is open.
use crate::items::{Inventory, ItemDb, Stack};
use horizon_motion_core::merchant::{self, Session, TradeEnv, Trades};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

/// The folder with a file per profession (and the wandering trader's):
/// `nspire-trades/<profession>.json`.
pub const DATA: &str = "nspire-trades";

/// What making offers needs: the trades and the enchanting data.
pub struct TradeData {
    pub trades: Trades,
    pub ench: crate::enchanting::Data,
}

impl TradeData {
    /// The data for a merchant of `profession` (`librarian`, `wandering_trader`...).
    pub fn load(root: &Path, profession: &str) -> Option<Self> {
        let text = horizon_core::nspire_fs::read_to_string(&root.join(DATA).join(format!("{profession}.json"))).ok()?;
        let v: Value = serde_json::from_str(&text).ok()?;
        drop(text);
        let map = |k: &str| -> HashMap<String, Value> { v[k].as_object().map(|o| o.iter().map(|(a, b)| (a.clone(), b.clone())).collect()).unwrap_or_default() };
        let lists = |k: &str| -> HashMap<String, Vec<String>> {
            v[k].as_object()
                .map(|o| o.iter().map(|(a, b)| (a.clone(), b.as_array().map(|l| l.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect()).unwrap_or_default())).collect())
                .unwrap_or_default()
        };
        let trades = Trades { trades: map("trades"), tags: lists("tags"), sets: map("sets"), potion_tags: lists("potion_tags") };
        Some(Self { trades, ench: crate::enchanting::Data::load(root)? })
    }

    /// PC side: Horizon's trades from the resources at `res` into the folder
    /// `out`, a file per profession: its trade sets, the trades and tags
    /// they name (the calculator reads one merchant's at a time).
    #[cfg(not(target_os = "horizon"))]
    pub fn make(res: &Path, out: &Path) -> std::io::Result<String> {
        let t = Trades::load(res, &horizon_world::loot::PackOverlay::NONE);
        std::fs::create_dir_all(out)?;
        let mut groups: std::collections::BTreeMap<String, Vec<String>> = Default::default();
        for set in t.sets.keys() {
            let p = set.trim_start_matches("minecraft:").split('/').next().unwrap_or_default().to_string();
            groups.entry(p).or_default().push(set.clone());
        }
        let mut total = 0;
        for (p, sets) in &groups {
            let mut trades = serde_json::Map::new();
            let mut tags = serde_json::Map::new();
            let mut set_map = serde_json::Map::new();
            for id in sets {
                let set = &t.sets[id];
                set_map.insert(id.clone(), set.clone());
                let names: Vec<String> = match &set["trades"] {
                    Value::String(s) => match s.strip_prefix('#') {
                        Some(tag) => {
                            let l = t.tags.get(tag).cloned().unwrap_or_default();
                            tags.insert(tag.to_string(), serde_json::json!(l));
                            l
                        }
                        None => vec![s.clone()],
                    },
                    Value::Array(a) => a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
                    _ => Vec::new(),
                };
                for n in names {
                    if let Some(v) = t.trades.get(&n) {
                        trades.insert(n, v.clone());
                    }
                }
            }
            let doc = serde_json::json!({ "trades": trades, "tags": tags, "sets": set_map, "potion_tags": t.potion_tags });
            let text = serde_json::to_string(&doc)?;
            total += text.len();
            std::fs::write(out.join(format!("{p}.json")), &text)?;
        }
        Ok(format!("trades: {} trades, {} sets in {} files, {} KB", t.trades.len(), t.sets.len(), groups.len(), total >> 10))
    }
}

/// An open trading screen's merchant: the session (offers, experience,
/// level, the selection hint and active offer), the offer list's scroll,
/// the result shown, the data for level-ups, and the mob traded with.
pub struct Merchant {
    pub session: Session,
    pub scroll: usize,
    pub result: Option<Stack>,
    pub data: TradeData,
    pub mob: u32,
    /// the merchant's name (`entity.minecraft.villager.<profession>`, a custom name)
    pub name: String,
}

impl Merchant {
    fn items(&self) -> &horizon_motion_core::items::Items {
        &self.data.ench.items
    }

    /// `MerchantContainer.updateSellItem` over the two payment slots.
    pub fn update(&mut self, grid: &[Option<Stack>], db: &ItemDb) {
        let a = grid.first().copied().flatten().map(|s| db.stack(s));
        let b = grid.get(1).copied().flatten().map(|s| db.stack(s));
        let (a, b) = if a.is_none() { (b, None) } else { (a, b) };
        self.session.active = None;
        if a.is_none() {
            self.result = None;
            self.session.future_xp = 0;
            return;
        }
        if !self.session.offers.is_empty() {
            let (active, result) = merchant::sell_item(&self.session.offers, self.items(), a.as_ref(), b.as_ref(), Some(self.session.selection_hint));
            self.session.active = active;
            self.session.future_xp = if result.is_some() { active.map_or(0, |i| self.session.offers[i].xp) } else { 0 };
            self.result = result.and_then(|r| db.from_stack(&r));
        } else {
            self.result = None;
        }
        let has = self.result.is_some();
        self.session.notify_trade_updated(has);
    }

    /// `MerchantMenu.tryMoveItems`: the payment slots emptied into the
    /// inventory, then filled from it with the offer's costs.
    pub fn select(&mut self, index: usize, grid: &mut [Option<Stack>], inv: &mut Inventory, db: &ItemDb) {
        self.session.selection_hint = index;
        self.update(grid, db);
        if index >= self.session.offers.len() {
            return;
        }
        for slot in grid.iter_mut().take(2) {
            if let Some(s) = slot.take() {
                // what doesn't fit stays in the slot
                *slot = inv.add(db, s);
            }
        }
        if grid[0].is_some() || grid[1].is_some() {
            self.update(grid, db);
            return;
        }
        let offer = self.session.offers[index].clone();
        self.fill(0, &offer.base_cost_a, grid, inv, db);
        if let Some(b) = &offer.cost_b {
            self.fill(1, b, grid, inv, db);
        }
        self.update(grid, db);
    }

    /// `MerchantMenu.moveFromInventoryToPaymentSlot`: the inventory's
    /// matching stacks (its rows, then the hotbar: menu slots 3-38) into the
    /// payment slot, up to a full stack.
    fn fill(&mut self, payment: usize, cost: &merchant::ItemCost, grid: &mut [Option<Stack>], inv: &mut Inventory, db: &ItemDb) {
        for i in (9..36).chain(0..9) {
            let Some(have) = inv.slots[i] else { continue };
            if !cost.test(&db.stack(have)) {
                continue;
            }
            let current = grid[payment];
            if current.is_some_and(|c| !c.same(&have)) {
                continue;
            }
            let max = db.max(have.item);
            let current_count = current.map_or(0, |c| c.count);
            let moved = max.saturating_sub(current_count).min(have.count);
            grid[payment] = Some(Stack { count: current_count + moved, ..have });
            inv.slots[i] = (have.count > moved).then_some(Stack { count: have.count - moved, ..have });
            if current_count + moved >= max {
                break;
            }
        }
    }

    /// `MerchantResultSlot.onTake`: the payment taken, the merchant told
    /// (`notifyTrade`: the use, experience, a level-up and its offers).
    pub fn take(&mut self, grid: &mut [Option<Stack>], db: &ItemDb) {
        let Some(i) = self.session.active else { return };
        let Some(offer) = self.session.offers.get(i).cloned() else { return };
        let mut a = grid[0].map(|s| db.stack(s));
        let mut b = grid[1].map(|s| db.stack(s));
        let took = offer.take(self.items(), &mut a, &mut b) || offer.take(self.items(), &mut b, &mut a);
        grid[0] = a.and_then(|s| db.from_stack(&s));
        grid[1] = b.and_then(|s| db.from_stack(&s));
        if took {
            let env = TradeEnv { trades: &self.data.trades, enchantments: &self.data.ench.enchantments, maps: None };
            let prices = self.session.notify_trade(i, Some(&env), &self.data.ench.items);
            if prices {
                self.update(grid, db);
            }
            self.update(grid, db);
        }
    }
}

/// `AbstractVillager.getOffers` on first use: the offers of the
/// profession's trade set at the villager's level (a wandering trader's
/// three sets), drawn with the world's random sequence of the set.
pub fn make_offers(data: &TradeData, sequences: &mut horizon_motion_core::random_sequences::RandomSequences, seed: i64, set: &str, variant: &str, origin: [f64; 3]) -> Vec<merchant::MerchantOffer> {
    let Some(sequence) = data.trades.sequence(set) else { return Vec::new() };
    let mut random = sequences.lend(&sequence, seed);
    let ctx = merchant::TradeContext { items: &data.ench.items, enchantments: &data.ench.enchantments, variant, origin, maps: None };
    let offers = data.trades.offers_from_set(&ctx, set, &mut random);
    sequences.give_back(sequence, random);
    offers
}
