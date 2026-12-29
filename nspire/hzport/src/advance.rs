//! Advancements: Horizon's tree and predicates (horizon-client's
//! advancements.rs, through motion-core) over the port's world, the
//! player's progress kept as vanilla's `advancements/<uuid>.json`, the
//! criteria triggers the port has (game/advancements.rs's), the rewards,
//! the toasts and the chat line.
//!
//! The data: `nspire-advancements.json`, every advancement but the recipe
//! ones (hidden, ~1,300 of them: upstream's tree of all is ~7 MB) in one
//! map of id -> its JSON.
use horizon_motion_core::advancements::{self as adv, Frame, Progress, Tree};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::Path;

pub const DATA: &str = "nspire-advancements.json";
/// The progress file, in the world's folder.
pub const FILE: &str = "advancements.json";
/// `AdvancementToast.DISPLAY_TIME`: 5 s, at the 20 ticks of a second.
pub const TOAST_TICKS: u32 = 100;

/// An advancement made, shown at the top right.
pub struct Toast {
    pub icon: String,
    pub frame: Frame,
    pub title: String,
    /// ticks it has been shown
    pub age: u32,
}

#[derive(Default)]
pub struct Advancements {
    pub tree: Tree,
    pub progress: Progress,
    /// the inventory as last tested (`InventoryChangeTrigger`)
    last_inventory: u64,
    pub toasts: VecDeque<Toast>,
    /// chat lines (`chat.type.advancement.*`) for the game to show
    pub announced: Vec<String>,
    /// rewards for the game to give: experience, loot tables
    pub xp: i32,
    pub loot: Vec<String>,
    /// ticks since the world opened (the location trigger every 20)
    ticks: u64,
    /// the item and block tags the criteria name
    pub item_tags: HashMap<String, HashSet<String>>,
    pub block_tags: HashMap<String, HashSet<String>>,
}

/// A text component (`{"translate": ...}`, a string) as plain text.
pub fn text_of(v: &Value) -> String {
    use horizon_render_core::text::Text;
    match v {
        Value::String(s) => s.clone(),
        Value::Object(o) => {
            if let Some(k) = o.get("translate").and_then(Value::as_str) {
                let args: Vec<Text> = o.get("with").and_then(Value::as_array).map(|a| a.iter().map(|x| Text::literal(text_of(x))).collect()).unwrap_or_default();
                return Text::translate(k, &args).plain();
            }
            o.get("text").and_then(Value::as_str).unwrap_or_default().to_string()
        }
        _ => String::new(),
    }
}

/// What the predicates may ask about the port's world.
pub struct Look<'a> {
    pub player: &'a crate::player::Player,
    pub nether: bool,
    pub block_tags: Option<&'a HashMap<String, HashSet<String>>>,
    pub item_tags: Option<&'a HashMap<String, HashSet<String>>>,
    pub biome: &'a dyn Fn([i32; 3]) -> String,
    /// the advancements' own tags (data.sh writes those the criteria name)
    pub own_item_tags: Option<&'a HashMap<String, HashSet<String>>>,
    pub own_block_tags: Option<&'a HashMap<String, HashSet<String>>>,
}
impl adv::World for Look<'_> {
    fn dimension(&self) -> &str {
        if self.nether { "minecraft:the_nether" } else { "minecraft:overworld" }
    }
    fn biome(&self, pos: [i32; 3]) -> String {
        (self.biome)(pos)
    }
    fn structures(&self, _pos: [i32; 3]) -> Vec<String> {
        Vec::new()
    }
    fn block(&self, p: [i32; 3]) -> (String, BTreeMap<String, String>) {
        let s = self.player.world.block(p[0], p[1], p[2]);
        let reg = self.player.registry();
        match reg.state(s) {
            Some(st) => (st.name.to_string(), st.properties.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()),
            None => ("minecraft:air".into(), BTreeMap::new()),
        }
    }
    fn fluid(&self, p: [i32; 3]) -> Option<String> {
        let (name, props) = self.block(p);
        match name.as_str() {
            "minecraft:water" | "minecraft:bubble_column" => Some("minecraft:water".into()),
            "minecraft:lava" => Some("minecraft:lava".into()),
            _ if props.get("waterlogged").map(String::as_str) == Some("true") => Some("minecraft:water".into()),
            _ => None,
        }
    }
    fn can_see_sky(&self, p: [i32; 3]) -> bool {
        self.player.world.light(p[0], p[1], p[2]) >> 4 >= 15
    }
    fn light(&self, p: [i32; 3]) -> i32 {
        let l = self.player.world.light(p[0], p[1], p[2]);
        i32::from((l >> 4).max(l & 15))
    }
    fn smokey(&self, _p: [i32; 3]) -> bool {
        false
    }
    fn in_tag(&self, registry: &str, tag: &str, id: &str) -> bool {
        let tag = tag.trim_start_matches('#');
        let tag = if tag.contains(':') { tag.to_string() } else { format!("minecraft:{tag}") };
        let (own, map) = match registry.trim_start_matches("minecraft:") {
            "block" => (self.own_block_tags, self.block_tags),
            "item" => (self.own_item_tags, self.item_tags),
            _ => (None, None),
        };
        own.and_then(|m| m.get(&tag)).is_some_and(|t| t.contains(id)) || map.and_then(|m| m.get(&tag)).is_some_and(|t| t.contains(id))
    }
}

/// An item as the predicates see it.
pub fn item_view(s: &horizon_motion_core::items::ItemStack) -> adv::ItemView {
    adv::ItemView {
        id: s.item.to_string(),
        count: s.count,
        damage: s.damage,
        enchantments: s.enchantments().iter().map(|(e, l)| (e.to_string(), *l)).collect(),
        potion: s.potion().map(str::to_owned),
        custom_name: false,
    }
}

/// The player as the predicates see it.
pub fn player_view(player: &crate::player::Player, held: Option<adv::ItemView>, creative: bool) -> adv::EntityView {
    let m = &player.motion;
    let mut equipment: [Option<adv::ItemView>; 7] = Default::default();
    equipment[0] = held;
    adv::EntityView {
        kind: "minecraft:player".into(),
        position: [m.position.x, m.position.y, m.position.z],
        sneaking: m.shift_key_down,
        sprinting: m.sprinting,
        swimming: m.swimming,
        flying: m.flying,
        on_ground: m.ground.on_ground,
        equipment,
        gamemode: Some(if creative { "creative" } else { "survival" }.into()),
        input_sneak: m.shift_key_down,
        ..Default::default()
    }
}

/// A mob (or other entity) by its type and place.
pub fn entity_view(kind: &str, at: [f64; 3]) -> adv::EntityView {
    adv::EntityView { kind: kind.to_string(), position: at, ..Default::default() }
}

fn now_text() -> String {
    // the date as vanilla writes it ("2026-12-09 01:23:45 +0000")
    let secs = crate::worlds::now_ms() / 1000;
    adv::date_text(secs)
}

impl Advancements {
    /// The tree from the data, the progress from the world's folder.
    pub fn load(root: &Path, world: &Path) -> Self {
        let mut a = Self::default();
        if let Ok(text) = horizon_core::nspire_fs::read_to_string(&root.join(DATA))
            && let Ok(mut v) = serde_json::from_str::<BTreeMap<String, Value>>(&text)
        {
            // the tags the criteria name (data.sh), not advancements
            let tags = |v: Option<Value>| -> HashMap<String, HashSet<String>> {
                v.and_then(|v| v.as_object().cloned())
                    .map(|o| o.into_iter().map(|(k, l)| (k, l.as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect()).unwrap_or_default())).collect())
                    .unwrap_or_default()
            };
            a.item_tags = tags(v.remove("__item_tags"));
            a.block_tags = tags(v.remove("__block_tags"));
            a.tree = Tree::nspire_from_json(v);
        }
        if let Ok(text) = horizon_core::nspire_fs::read_to_string(&world.join(FILE))
            && let Ok(v) = serde_json::from_str::<Value>(&text)
        {
            a.progress = Progress::from_json(&v);
        }
        a
    }
    pub fn save(&self, world: &Path) {
        let v = self.progress.to_json(&self.tree, horizon_world::DATA_VERSION);
        let _ = std::fs::write(world.join(FILE), v.to_string());
    }

    /// `SimpleCriterionTrigger.trigger`: each open criterion of trigger
    /// `name` tested, the ones that pass granted, the advancements they
    /// complete awarded.
    pub fn trigger(&mut self, name: &str, w: &dyn adv::World, test: impl Fn(&Value, &dyn adv::World) -> bool) {
        let Some(list) = self.tree.by_trigger.get(name).cloned() else { return };
        self.trigger_list(&list, w, test);
    }
    fn trigger_list(&mut self, list: &[(usize, usize)], w: &dyn adv::World, test: impl Fn(&Value, &dyn adv::World) -> bool) {
        let mut hits = Vec::new();
        for &(ai, ci) in list {
            let a = &self.tree.list[ai];
            let c = &a.criteria[ci];
            if self.progress.has(&a.id, &c.name) || self.progress.done(a) {
                continue;
            }
            if test(&c.conditions, w) {
                hits.push((ai, ci));
            }
        }
        if hits.is_empty() {
            return;
        }
        let date = now_text();
        for (ai, ci) in hits {
            let (id, crit) = (self.tree.list[ai].id.clone(), self.tree.list[ai].criteria[ci].name.clone());
            let was = self.progress.done(&self.tree.list[ai]);
            self.progress.grant(&id, &crit, &date);
            if !was && self.progress.done(&self.tree.list[ai]) {
                self.award(ai);
            }
        }
    }

    /// `PlayerAdvancements.award` once done: the rewards (for the game to
    /// give), the toast, the chat line (`show_advancement_messages`).
    fn award(&mut self, index: usize) {
        let a = &self.tree.list[index];
        self.xp += a.rewards.experience;
        self.loot.extend(a.rewards.loot.iter().cloned());
        if let Some(d) = &a.display {
            let title = text_of(&d.title);
            if d.show_toast {
                self.toasts.push_back(Toast { icon: d.icon.clone(), frame: d.frame, title: title.clone(), age: 0 });
            }
            if d.announce {
                let key = match d.frame {
                    Frame::Task => "chat.type.advancement.task",
                    Frame::Goal => "chat.type.advancement.goal",
                    Frame::Challenge => "chat.type.advancement.challenge",
                };
                use horizon_render_core::text::Text;
                let line = Text::translate(key, &[Text::literal("Player"), Text::literal(format!("[{title}]"))]).plain();
                self.announced.push(line);
            }
        }
    }

    /// `InventoryChangeTrigger`: when the inventory changed, the criteria its
    /// items may pass (the occupied, full and empty slot counts too).
    pub fn inventory(&mut self, stacks: &[Option<horizon_motion_core::items::ItemStack>], max_stack: &dyn Fn(&str) -> u32, w: &dyn adv::World) {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for s in stacks {
            s.as_ref().map(|s| (&s.item, s.count)).hash(&mut h);
        }
        let key = h.finish();
        if key == self.last_inventory {
            return;
        }
        self.last_inventory = key;
        let views: Vec<adv::ItemView> = stacks.iter().flatten().map(item_view).collect();
        let occupied = stacks.iter().filter(|s| s.is_some()).count() as f64;
        let empty = stacks.len() as f64 - occupied;
        let full = stacks.iter().flatten().filter(|s| s.count >= max_stack(&s.item)).count() as f64;
        self.trigger("minecraft:inventory_changed", w, move |c, w| {
            let slots = &c["slots"];
            let range = |k: &str, v: f64| {
                let r = &slots[k];
                r.is_null() || r.as_f64().is_some_and(|n| (n - v).abs() < 0.5) || r.is_object() && r["min"].as_f64().is_none_or(|m| v >= m) && r["max"].as_f64().is_none_or(|m| v <= m)
            };
            if !(range("occupied", occupied) && range("full", full) && range("empty", empty)) {
                return false;
            }
            let mut wanted: Vec<&Value> = c["items"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
            for s in &views {
                wanted.retain(|p| !adv::item(p, s, w));
            }
            wanted.is_empty()
        });
    }

    /// `PlayerTrigger.TICK` every tick, `LOCATION` every second.
    pub fn tick(&mut self, me: &adv::EntityView, w: &dyn adv::World) {
        self.ticks += 1;
        let player = |c: &Value, w: &dyn adv::World| {
            let ctx = adv::Entities { this: Some(me), origin: me.position, tool: None, block_pos: None };
            adv::conditions(&c["player"], &ctx, w)
        };
        self.trigger("minecraft:tick", w, player);
        if self.ticks.is_multiple_of(20) {
            self.trigger("minecraft:location", w, player);
        }
        for t in self.toasts.iter_mut().take(5) {
            t.age += 1;
        }
        while self.toasts.front().is_some_and(|t| t.age > TOAST_TICKS) {
            self.toasts.pop_front();
        }
    }

    /// `KilledTrigger` (`player_killed_entity`, `entity_killed_player`).
    pub fn killed(&mut self, name: &str, me: &adv::EntityView, target: &adv::EntityView, w: &dyn adv::World) {
        self.trigger(name, w, |c, w| {
            let pctx = adv::Entities { this: Some(me), origin: me.position, tool: None, block_pos: None };
            let ectx = adv::Entities { this: Some(target), ..pctx };
            // (the killing blow: the port keeps no damage sources for it)
            c["killing_blow"].is_null() && adv::conditions(&c["player"], &pctx, w) && adv::conditions(&c["entity"], &ectx, w)
        });
    }

    /// A player condition and an item (`consume_item`, `filled_bucket`...).
    pub fn item(&mut self, name: &str, me: &adv::EntityView, it: &adv::ItemView, w: &dyn adv::World) {
        self.trigger(name, w, |c, w| {
            let pctx = adv::Entities { this: Some(me), origin: me.position, tool: None, block_pos: None };
            adv::conditions(&c["player"], &pctx, w) && adv::item(&c["item"], it, w)
        });
    }

    /// `ItemUsedOnLocationTrigger` (`placed_block`, `item_used_on_block`).
    pub fn block(&mut self, name: &str, me: &adv::EntityView, pos: [i32; 3], it: &adv::ItemView, w: &dyn adv::World) {
        self.trigger(name, w, |c, w| {
            let ctx = adv::Entities { this: Some(me), origin: me.position, tool: Some(it), block_pos: Some(pos) };
            adv::conditions(&c["location"], &ctx, w)
        });
    }

    /// `EnchantedItemTrigger`
    pub fn enchanted(&mut self, me: &adv::EntityView, it: &adv::ItemView, levels: i32, w: &dyn adv::World) {
        self.trigger("minecraft:enchanted_item", w, |c, w| {
            let pctx = adv::Entities { this: Some(me), origin: me.position, tool: None, block_pos: None };
            adv::conditions(&c["player"], &pctx, w) && adv::item(&c["item"], it, w) && adv::range_i(&c["levels"], i64::from(levels))
        });
    }

    /// `TradeTrigger`: the villager and what the trade gave.
    pub fn traded(&mut self, me: &adv::EntityView, villager: &adv::EntityView, it: &adv::ItemView, w: &dyn adv::World) {
        self.trigger("minecraft:villager_trade", w, |c, w| {
            let pctx = adv::Entities { this: Some(me), origin: me.position, tool: None, block_pos: None };
            let vctx = adv::Entities { this: Some(villager), ..pctx };
            adv::conditions(&c["player"], &pctx, w) && adv::conditions(&c["villager"], &vctx, w) && adv::item(&c["item"], it, w)
        });
    }

    /// `ChangeDimensionTrigger`
    pub fn changed_dimension(&mut self, from: &str, to: &str, w: &dyn adv::World) {
        self.trigger("minecraft:changed_dimension", w, |c, _| c["from"].as_str().is_none_or(|f| f == from) && c["to"].as_str().is_none_or(|t| t == to));
    }

    /// `AdvancementVisibilityEvaluator`, `isDone` for the screen.
    pub fn done(&self, i: usize) -> bool {
        self.progress.done(&self.tree.list[i])
    }
}

/// `ToastManager`'s advancement toasts (`AdvancementToast`): at most five
/// down the top right, each sliding in from the right over 600 ms and out
/// again at the end of its 5 seconds; the frame's line ("Advancement
/// Made!", "Goal Reached!", "Challenge Complete!") over the title.
pub fn draw_toasts(gui: &crate::gui::Gui, batch: &mut horizon_render_core::hud::HudBatch, toasts: &VecDeque<Toast>) {
    use horizon_render_core::text::Text;
    let atlas = &gui.atlas;
    let w = batch.width;
    for (slot, t) in toasts.iter().take(5).enumerate() {
        // Toast.SLIDE_TIME 600 ms = 12 ticks
        let age = t.age as f32;
        let shown = (age / 12.0).min(((TOAST_TICKS as f32 - age) / 12.0).max(0.0)).clamp(0.0, 1.0);
        let x = w - 160.0 * shown;
        let y = slot as f32 * 32.0;
        batch.sprite_scaled(atlas, "gui/sprites/toast/advancement", x, y, 160.0, 32.0, u32::MAX);
        let (key, colour) = match t.frame {
            Frame::Task => ("advancements.toast.task", 0xFF00_FFFF),
            Frame::Goal => ("advancements.toast.goal", 0xFF00_FFFF),
            Frame::Challenge => ("advancements.toast.challenge", 0xFFFF_88FF),
        };
        batch.text(atlas, &Text::translate(key, &[]).plain(), x + 30.0, y + 7.0, colour, false);
        batch.text(atlas, &t.title, x + 30.0, y + 18.0, u32::MAX, false);
        if let Some(icon) = crate::hud::stack_icon(gui, &horizon_motion_core::items::ItemStack::new(&t.icon, 1)) {
            batch.sprite_scaled(atlas, &icon, x + 8.0, y + 8.0, 16.0, 16.0, u32::MAX);
        }
    }
}

/// The roots in the order their tabs appear (`AdvancementsScreen`).
const TAB_ORDER: [&str; 5] = ["minecraft:story/root", "minecraft:nether/root", "minecraft:end/root", "minecraft:adventure/root", "minecraft:husbandry/root"];

/// One advancement as the screen shows it.
#[derive(Clone, Debug)]
pub struct Node {
    /// the tab it is in (index into `ScreenData.tabs`)
    pub tab: usize,
    /// its nearest shown ancestor (index into `nodes`)
    pub parent: Option<usize>,
    /// pixel position in its tab (`x * 28`, `y * 27`)
    pub pos: (i32, i32),
    pub frame: Frame,
    pub icon: String,
    pub title: String,
    pub description: String,
    pub done: bool,
    /// requirement groups done, of how many
    pub counts: (usize, usize),
    pub hidden: bool,
}
/// What the Advancements screen shows: the tabs (a root each: its title,
/// icon, background) and the shown advancements of each.
#[derive(Clone, Debug, Default)]
pub struct ScreenData {
    pub tabs: Vec<(String, String, String)>,
    pub nodes: Vec<Node>,
}

impl Advancements {
    /// The screen's view of the tree (`adv_view`): the visible displayed
    /// advancements under each root with a background, tree order.
    pub fn screen(&self) -> ScreenData {
        let tree = &self.tree;
        let kids = tree.children();
        let visible = tree.visible(&kids, |i| self.done(i));
        let pos: Vec<Option<(i32, i32)>> = tree.layout().into_iter().map(|p| p.map(|(x, y)| (x * 28, (y * 27.0).floor() as i32))).collect();
        let mut roots: Vec<usize> = (0..tree.list.len())
            .filter(|&i| {
                let a = &tree.list[i];
                a.parent.is_none() && visible[i] && a.display.as_ref().is_some_and(|d| d.background.is_some())
            })
            .collect();
        roots.sort_by_key(|&i| (TAB_ORDER.iter().position(|r| *r == tree.list[i].id).unwrap_or(TAB_ORDER.len()), tree.list[i].id.clone()));
        let mut out = ScreenData::default();
        for (t, &root) in roots.iter().enumerate() {
            let d = tree.list[root].display.as_ref().unwrap();
            out.tabs.push((text_of(&d.title), d.icon.clone(), d.background.clone().unwrap_or_default()));
            let mut stack = vec![(root, None::<usize>)];
            while let Some((i, up)) = stack.pop() {
                let a = &tree.list[i];
                let shown = visible[i] && a.display.is_some() && pos[i].is_some();
                let next = if shown {
                    let d = a.display.as_ref().unwrap();
                    out.nodes.push(Node {
                        tab: t,
                        parent: up,
                        pos: pos[i].unwrap_or_default(),
                        frame: d.frame,
                        icon: d.icon.clone(),
                        title: text_of(&d.title),
                        description: text_of(&d.description),
                        done: self.done(i),
                        counts: self.progress.counts(a),
                        hidden: d.hidden,
                    });
                    Some(out.nodes.len() - 1)
                } else {
                    up
                };
                for &k in kids[i].iter().rev() {
                    stack.push((k, next));
                }
            }
        }
        out
    }
}
