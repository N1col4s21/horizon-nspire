//! The player's statistics (`ServerStatsCounter`): the custom counters
//! (time played, distances, jumps, deaths, kills, damage, blocks used...),
//! blocks mined, items crafted, used, broken, picked up and dropped, mobs
//! killed and killed by; kept in the world's folder as vanilla's
//! `stats/<uuid>.json` (`{"stats": {"minecraft:custom": {...}}}`), and the
//! formats and lists the Statistics screen shows (game/stats_screen.rs).
use std::collections::BTreeMap;
use std::path::Path;

/// The file, in the world's folder.
pub const FILE: &str = "stats.json";

#[derive(Default, Clone)]
pub struct Stats {
    /// `stats[type][key]`, both namespaced ids
    pub values: BTreeMap<String, BTreeMap<String, i32>>,
    /// the movement since the last tick: where the player was, on the
    /// ground or not, the highest point of the fall going on
    last: Option<[f64; 3]>,
    on_ground: bool,
    fall_top: f64,
}

impl Stats {
    /// `awardStat`: `ty` without its namespace (`custom`, `mined`...), `key` an id.
    pub fn add(&mut self, ty: &str, key: &str, n: i32) {
        if n == 0 {
            return;
        }
        let key = if key.contains(':') { key.to_string() } else { format!("minecraft:{key}") };
        let v = self.values.entry(format!("minecraft:{ty}")).or_default().entry(key).or_default();
        *v = v.saturating_add(n);
    }
    pub fn custom(&mut self, key: &str, n: i32) {
        self.add("custom", key, n);
    }
    pub fn get(&self, ty: &str, key: &str) -> i32 {
        let key = if key.contains(':') { key.to_string() } else { format!("minecraft:{key}") };
        self.values.get(&format!("minecraft:{ty}")).and_then(|m| m.get(&key)).copied().unwrap_or(0)
    }
    /// `resetStat`
    pub fn reset(&mut self, key: &str) {
        if let Some(m) = self.values.get_mut("minecraft:custom") {
            m.remove(&format!("minecraft:{key}"));
        }
    }

    pub fn load(path: &Path) -> Self {
        let mut s = Self::default();
        let Ok(text) = horizon_core::nspire_fs::read_to_string(path) else { return s };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return s };
        if let Some(types) = v["stats"].as_object() {
            for (ty, keys) in types {
                let map = s.values.entry(ty.clone()).or_default();
                for (k, n) in keys.as_object().into_iter().flatten() {
                    map.insert(k.clone(), n.as_i64().unwrap_or(0) as i32);
                }
            }
        }
        s
    }
    pub fn save(&self, path: &Path) {
        let doc = serde_json::json!({ "stats": self.values, "DataVersion": horizon_world::DATA_VERSION });
        let _ = std::fs::write(path, doc.to_string());
    }

    /// A game tick of the player (`ServerPlayer.tick`'s time counters and
    /// `Player.checkMovementStatistics`): the distances by how the player
    /// went, a jump, a fall's length when it lands.
    pub fn tick(&mut self, player: &crate::player::Player, riding_cart: bool, in_water: bool) {
        self.custom("play_time", 1);
        self.custom("total_world_time", 1);
        self.custom("time_since_death", 1);
        self.custom("time_since_rest", 1);
        let m = &player.motion;
        if m.shift_key_down {
            self.custom("sneak_time", 1);
        }
        let p = [m.position.x, m.position.y, m.position.z];
        let on_ground = m.ground.on_ground;
        if let Some(last) = self.last.replace(p) {
            let (dx, dy, dz) = (p[0] - last[0], p[1] - last[1], p[2] - last[2]);
            let flat = ((dx * dx + dz * dz).sqrt() * 100.0).round() as i32;
            let all = ((dx * dx + dy * dy + dz * dz).sqrt() * 100.0).round() as i32;
            if riding_cart {
                self.custom("minecart_one_cm", all);
            } else if m.swimming {
                self.custom("swim_one_cm", all);
            } else if in_water {
                self.custom("walk_on_water_one_cm", flat);
            } else if on_ground {
                let key = if m.sprinting {
                    "sprint_one_cm"
                } else if m.shift_key_down {
                    "crouch_one_cm"
                } else {
                    "walk_one_cm"
                };
                self.custom(key, flat);
            } else if m.fall_flying {
                self.custom("aviate_one_cm", all);
            } else if flat > 25 {
                self.custom("fly_one_cm", flat);
            }
            // `Player.jumpFromGround`: up off the ground
            if self.on_ground && !on_ground && dy > 0.0 && !m.flying {
                self.custom("jump", 1);
            }
            // `Player.causeFallDamage`: a landing after 2 blocks or more
            if !on_ground {
                self.fall_top = self.fall_top.max(p[1]);
            } else if !self.on_ground {
                let fell = self.fall_top - p[1];
                if fell >= 2.0 && !m.flying {
                    self.custom("fall_one_cm", (fell * 100.0).round() as i32);
                }
            }
        }
        if on_ground {
            self.fall_top = p[1];
        }
        self.on_ground = on_ground;
    }
    /// The player came back (respawned, teleported): no distance across it.
    pub fn moved_away(&mut self) {
        self.last = None;
    }
}

/// `StatFormatter`
#[derive(Clone, Copy)]
pub enum Format {
    Default,
    Tenths,
    Distance,
    Time,
}

/// `Stats.CUSTOM` in registration order with its formatter.
pub const CUSTOM: &[(&str, Format)] = &[
    ("leave_game", Format::Default),
    ("play_time", Format::Time),
    ("total_world_time", Format::Time),
    ("time_since_death", Format::Time),
    ("time_since_rest", Format::Time),
    ("sneak_time", Format::Time),
    ("walk_one_cm", Format::Distance),
    ("crouch_one_cm", Format::Distance),
    ("sprint_one_cm", Format::Distance),
    ("walk_on_water_one_cm", Format::Distance),
    ("fall_one_cm", Format::Distance),
    ("climb_one_cm", Format::Distance),
    ("fly_one_cm", Format::Distance),
    ("walk_under_water_one_cm", Format::Distance),
    ("minecart_one_cm", Format::Distance),
    ("boat_one_cm", Format::Distance),
    ("pig_one_cm", Format::Distance),
    ("happy_ghast_one_cm", Format::Distance),
    ("horse_one_cm", Format::Distance),
    ("aviate_one_cm", Format::Distance),
    ("swim_one_cm", Format::Distance),
    ("strider_one_cm", Format::Distance),
    ("nautilus_one_cm", Format::Distance),
    ("jump", Format::Default),
    ("drop", Format::Default),
    ("damage_dealt", Format::Tenths),
    ("damage_dealt_absorbed", Format::Tenths),
    ("damage_dealt_resisted", Format::Tenths),
    ("damage_taken", Format::Tenths),
    ("damage_blocked_by_shield", Format::Tenths),
    ("damage_absorbed", Format::Tenths),
    ("damage_resisted", Format::Tenths),
    ("deaths", Format::Default),
    ("mob_kills", Format::Default),
    ("animals_bred", Format::Default),
    ("player_kills", Format::Default),
    ("fish_caught", Format::Default),
    ("talked_to_villager", Format::Default),
    ("traded_with_villager", Format::Default),
    ("eat_cake_slice", Format::Default),
    ("fill_cauldron", Format::Default),
    ("use_cauldron", Format::Default),
    ("clean_armor", Format::Default),
    ("clean_banner", Format::Default),
    ("clean_shulker_box", Format::Default),
    ("interact_with_brewingstand", Format::Default),
    ("interact_with_beacon", Format::Default),
    ("inspect_dropper", Format::Default),
    ("inspect_hopper", Format::Default),
    ("inspect_dispenser", Format::Default),
    ("play_noteblock", Format::Default),
    ("tune_noteblock", Format::Default),
    ("pot_flower", Format::Default),
    ("trigger_trapped_chest", Format::Default),
    ("open_enderchest", Format::Default),
    ("enchant_item", Format::Default),
    ("play_record", Format::Default),
    ("interact_with_furnace", Format::Default),
    ("interact_with_crafting_table", Format::Default),
    ("open_chest", Format::Default),
    ("sleep_in_bed", Format::Default),
    ("sleep_in_straw_bed", Format::Default),
    ("open_shulker_box", Format::Default),
    ("open_barrel", Format::Default),
    ("interact_with_blast_furnace", Format::Default),
    ("interact_with_smoker", Format::Default),
    ("interact_with_lectern", Format::Default),
    ("interact_with_campfire", Format::Default),
    ("interact_with_cartography_table", Format::Default),
    ("interact_with_loom", Format::Default),
    ("interact_with_stonecutter", Format::Default),
    ("bell_ring", Format::Default),
    ("raid_trigger", Format::Default),
    ("raid_win", Format::Default),
    ("interact_with_anvil", Format::Default),
    ("interact_with_grindstone", Format::Default),
    ("target_hit", Format::Default),
    ("interact_with_smithing_table", Format::Default),
];

/// The item columns: (stat type, header sprite).
pub const COLUMNS: [(&str, &str); 6] = [
    ("mined", "gui/sprites/statistics/block_mined"),
    ("broken", "gui/sprites/statistics/item_broken"),
    ("crafted", "gui/sprites/statistics/item_crafted"),
    ("used", "gui/sprites/statistics/item_used"),
    ("picked_up", "gui/sprites/statistics/item_picked_up"),
    ("dropped", "gui/sprites/statistics/item_dropped"),
];

fn two(v: f64) -> String {
    format!("{v:.2}")
}
/// `StatFormatter`'s text of `v`.
pub fn format(f: Format, v: i32) -> String {
    match f {
        Format::Default => {
            // NumberFormat.getIntegerInstance(Locale.US): thousands separators
            let digits = v.unsigned_abs().to_string();
            let mut out = String::new();
            for (i, c) in digits.chars().enumerate() {
                if i > 0 && (digits.len() - i).is_multiple_of(3) {
                    out.push(',');
                }
                out.push(c);
            }
            if v < 0 {
                out.insert(0, '-');
            }
            out
        }
        Format::Tenths => two(f64::from(v) * 0.1),
        Format::Distance => {
            let m = f64::from(v) / 100.0;
            let km = m / 1000.0;
            if km > 0.5 {
                format!("{} km", two(km))
            } else if m > 0.5 {
                format!("{} m", two(m))
            } else {
                format!("{v} cm")
            }
        }
        Format::Time => {
            let s = f64::from(v) / 20.0;
            let (min, h) = (s / 60.0, s / 3600.0);
            let (d, y) = (h / 24.0, h / 24.0 / 365.0);
            if y > 0.5 {
                format!("{} y", two(y))
            } else if d > 0.5 {
                format!("{} d", two(d))
            } else if h > 0.5 {
                format!("{} h", two(h))
            } else if min > 0.5 {
                format!("{} min", two(min))
            } else {
                format!("{s:?} s")
            }
        }
    }
}

impl Stats {
    /// The Items tab's rows: items with any non-zero column, sorted by a
    /// column (`order` -1 down, 1 up) when asked.
    pub fn items(&self, sort: Option<(usize, i32)>) -> Vec<String> {
        let mut items: Vec<String> = Vec::new();
        for (ty, _) in COLUMNS {
            if let Some(m) = self.values.get(&format!("minecraft:{ty}")) {
                for (k, v) in m {
                    if *v > 0 && k != "minecraft:air" && !items.contains(k) {
                        items.push(k.clone());
                    }
                }
            }
        }
        if let Some((col, order)) = sort {
            let ty = COLUMNS[col].0;
            items.sort_by_key(|i| self.get(ty, i) * -order);
        }
        items
    }
    /// The Mobs tab's rows: mobs killed or killed by.
    pub fn mobs(&self) -> Vec<String> {
        let mut mobs: Vec<String> = Vec::new();
        for ty in ["killed", "killed_by"] {
            if let Some(m) = self.values.get(&format!("minecraft:{ty}")) {
                for (k, v) in m {
                    if *v > 0 && !mobs.contains(k) {
                        mobs.push(k.clone());
                    }
                }
            }
        }
        mobs
    }
}
