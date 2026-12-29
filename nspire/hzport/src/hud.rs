//! The in-game HUD, Horizon's own: crosshair, hotbar, hearts, food, air and
//! the experience bar from horizon-client-render's `hud_layout` (vanilla's
//! `Hud` extractors), fed from Horizon's player, painted into a `HudBatch`.
use crate::gui::Gui;
use crate::player::Player;
use horizon_render_core::hud::HudBatch;
use horizon_render_core::hud_layout::{self, HealthHud, HealthInputs, HeartKind, HotbarInputs};
use horizon_render_core::text::Text;

/// A hotbar slot: a block, how many, and the sprite its icon shows.
#[derive(Clone, Debug)]
pub struct Slot {
    pub state: u32,
    pub count: u8,
    pub icon: Option<String>,
    /// drawn with the enchantment glint (`hasFoil`)
    pub glint: bool,
}

/// The item's icon: Horizon's own item rendering for the GUI (block items as
/// their 3D models), made on the PC at scale 1 into the GUI pack.
pub fn icon_for(gui: &Gui, item: &str) -> Option<String> {
    let name = format!("nspire_item/{}", item.trim_start_matches("minecraft:"));
    gui.atlas.sprites.contains_key(&name).then_some(name)
}
/// A stack's icon: a potion-coloured item's for its potion
/// (`nspire_item/<item>#<potion>`), else the item's.
pub fn stack_icon(gui: &Gui, stack: &horizon_motion_core::items::ItemStack) -> Option<String> {
    if let Some(p) = stack.potion() {
        let name = format!("nspire_item/{}#{}", stack.item.trim_start_matches("minecraft:"), p.trim_start_matches("minecraft:"));
        if gui.atlas.sprites.contains_key(&name) {
            return Some(name);
        }
    }
    icon_for(gui, &stack.item)
}

#[derive(Default)]
pub struct Hud {
    pub slots: [Option<Slot>; 9],
    /// the player's effects: icons top right, and the hearts and food they colour
    pub effects: Vec<horizon_render_core::hud_overlays::EffectIcon>,
    health: HealthHud,
    /// `Hud.tickCount`.
    pub tick: i32,
    /// The selected hotbar slot.
    pub selected: i32,
    /// the experience bar: progress, level
    pub xp: (f32, i32),
    /// Creative: no hearts, food or experience bar (`GameType.isSurvival`).
    pub creative: bool,
    /// the boss bars (`BossHealthOverlay`): name, progress 0..1
    /// the bosses' bars: name, progress, colour (`purple`, `pink`)
    pub bosses: Vec<(String, f32, &'static str)>,
    /// a hardcore world: the hearts' hardcore sprites (`LevelData.isHardcore`)
    pub hardcore: bool,
    /// Spectator: no hotbar, bars or crosshair (`Gui.extractHotbarAndDecorations`
    /// shows the spectator menu only while it is in use)
    pub spectator: bool,
}

impl Hud {
    /// This frame's HUD over the world; `millis` is the game's clock. Under
    /// a screen (`screen_open`) there is no crosshair, as in vanilla.
    pub fn batch(&mut self, gui: &Gui, player: &mut Player, millis: i64, screen_open: bool) -> HudBatch {
        let atlas = &gui.atlas;
        let mut batch = gui.batch();
        let (w, h) = (batch.width as i32, batch.height as i32);
        let max_health = player.motion.attribute("minecraft:max_health").unwrap_or(20.0) as f32;
        let armor = player.motion.attribute("minecraft:armor").unwrap_or(0.0).floor() as i32;
        let m = &player.motion;
        let mut draws = if screen_open || self.spectator { Vec::new() } else { hud_layout::crosshair(w, h, None, false) };
        // `Hud.extractEffects` (the inventories draw their own list)
        if !screen_open {
            draws.extend(horizon_render_core::hud_overlays::effects(w, false, &self.effects));
        }
        if self.spectator {
            hud_layout::paint(&mut batch, atlas, &draws);
            self.boss_bars(gui, &mut batch);
            return batch;
        }
        let has = |id: &str| self.effects.iter().any(|e| e.id == id);
        draws.extend(hud_layout::hotbar(
            w,
            h,
            &HotbarInputs {
                selected: self.selected,
                right_handed: true,
                offhand: false,
                slots: std::array::from_fn(|i| self.slots[i].as_ref().map(|_| 0.0)),
                offhand_pop: 0.0,
                attack: None,
            },
        ));
        if self.creative {
            hud_layout::paint(&mut batch, atlas, &draws);
            self.items(gui, &mut batch);
            self.boss_bars(gui, &mut batch);
            return batch;
        }
        draws.extend(hud_layout::experience(w, h, self.xp.0, self.xp.1, true, &|s| {
            hud_layout::width(&atlas.font, &Text::literal(s))
        }));
        draws.extend(self.health.layout(
            &HealthInputs {
                tick: self.tick,
                millis,
                health: m.health.health(),
                max_health,
                absorption: m.health.absorption(),
                // the armour bar (`Gui.extractArmor`): the armour attribute
                armor,
                food: m.health.food.food,
                saturation: m.health.food.saturation,
                // `HeartType.forPlayer`
                kind: if has("poison") {
                    HeartKind::Poisoned
                } else if has("wither") {
                    HeartKind::Withered
                } else {
                    HeartKind::Normal
                },
                regeneration: has("regeneration"),
                hunger: has("hunger"),
                hardcore: self.hardcore,
                damage_cooldown: false,
                air: m.air,
                max_air: 300,
                under_water: false,
                vehicle_hearts: 0,
            },
            w,
            h,
        ));
        hud_layout::paint(&mut batch, atlas, &draws);
        self.items(gui, &mut batch);
        self.boss_bars(gui, &mut batch);
        batch
    }

    /// `BossHealthOverlay.extractRenderState`: each bar 182 wide at the top
    /// centre, 19 apart from y 12, its name centred 9 above (a purple
    /// `PROGRESS` bar: the wither's `ServerBossEvent`).
    fn boss_bars(&self, gui: &Gui, batch: &mut HudBatch) {
        let atlas = &gui.atlas;
        let x = ((batch.width - 182.0) / 2.0).floor();
        for (i, (name, progress, colour)) in self.bosses.iter().enumerate() {
            let y = 12.0 + 19.0 * i as f32;
            if y >= batch.height / 3.0 {
                break;
            }
            batch.sprite_region(atlas, &format!("gui/sprites/boss_bar/{colour}_background"), [x, y, 182.0, 5.0], 182.0, 5.0);
            let filled = (progress.clamp(0.0, 1.0) * 183.0).floor().min(182.0);
            if filled > 0.0 {
                batch.sprite_region(atlas, &format!("gui/sprites/boss_bar/{colour}_progress"), [x, y, filled, 5.0], 182.0, 5.0);
            }
            let tw = HudBatch::text_width(atlas, name);
            batch.text(atlas, name, ((batch.width - tw) / 2.0).floor(), y - 9.0, u32::MAX, true);
        }
    }

    /// `Gui.extractSlot` per hotbar slot: the icon at (w/2 - 90 + 20i + 2,
    /// h - 19), the count at its bottom right (`renderItemDecorations`).
    fn items(&self, gui: &Gui, batch: &mut HudBatch) {
        let atlas = &gui.atlas;
        let (w, h) = (batch.width, batch.height);
        for (i, slot) in self.slots.iter().enumerate() {
            let Some(slot) = slot else { continue };
            let (x, y) = ((w / 2.0).floor() - 90.0 + i as f32 * 20.0 + 2.0, h - 16.0 - 3.0);
            if let Some(icon) = &slot.icon {
                batch.sprite_scaled(atlas, icon, x, y, 16.0, 16.0, u32::MAX);
                if slot.glint
                    && let Some(r) = atlas.sprites.get(icon).copied()
                {
                    crate::gui::glint_quad(batch, r, x, y, 16.0, 16.0);
                }
            }
            if slot.count > 1 {
                let text = slot.count.to_string();
                let tw = HudBatch::text_width(atlas, &text);
                batch.text(atlas, &text, x + 19.0 - 2.0 - tw, y + 6.0 + 3.0, u32::MAX, true);
            }
        }
    }
}
