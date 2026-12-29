//! Potions: horizon-client's game/potions.rs — drinking a potion
//! (`Consumable`, 32 ticks), the player's effects (`PlayerEffects`: their
//! ticks, instant actions, attribute modifiers and movement flags),
//! throwing splash and lingering potions (`ThrownSplashPotion`,
//! `ThrownLingeringPotion`), the splash (`applySplash`, level events
//! 2002/2007's particles) and a lingering potion's `AreaEffectCloud`.
//!
//! There are no mobs here for a splash to reach, no sounds and no
//! advancements; the effects' looks that the renderer would need relit
//! meshes for (night vision, blindness, darkness, nausea) aren't drawn.
use crate::particles::Particles;
use crate::player::Player;
use horizon_core::geometry::{Aabb, Vec3};
use horizon_core::random::RandomSource;
use horizon_motion_core::blocks::{BlockFacts, Fluid};
use horizon_motion_core::items::ItemStack;
use horizon_render_core::effects::{EffectAction, EffectInstance, PlayerEffects, instant};
use horizon_render_core::particles::{ParticleOptions, ParticleType};
use horizon_client_core::potions as defs;

/// A thrown splash or lingering potion in flight.
pub struct Thrown {
    pub stack: ItemStack,
    pub previous: Vec3,
    pub position: Vec3,
    velocity: Vec3,
    age: u32,
}
/// `AreaEffectCloud` wait time set by `ThrownLingeringPotion.onHitAsPotion`.
const LINGERING_WAIT: i32 = 10;
/// `AreaEffectCloud.DEFAULT_REAPPLICATION_DELAY`.
const REAPPLICATION_DELAY: i32 = 20;
/// A lingering potion's cloud: what it applies (at the lingering 0.25
/// duration scale), its shrinking radius and when the player may be
/// affected again.
struct Cloud {
    at: [f64; 3],
    radius: f32,
    age: i32,
    duration: i32,
    effects: Vec<(&'static str, i32, i32)>,
    radius_per_tick: f32,
    color: u32,
    /// the tick the player can be affected again
    player_until: Option<i32>,
}

/// What a use of a potion item did.
pub enum Used {
    /// started drinking (the use key held from now on)
    Drinking,
    /// thrown: one of the stack used up
    Thrown,
}

#[derive(Default)]
pub struct Potions {
    pub effects: PlayerEffects,
    /// the attribute modifiers last given to the player
    applied: Vec<(&'static str, &'static str, f64, &'static str)>,
    /// a potion being drunk: the hotbar slot, ticks so far
    pub using: Option<(usize, u32)>,
    pub thrown: Vec<Thrown>,
    clouds: Vec<Cloud>,
}

/// `PotionContents.getAllEffects`: the potion's effects, then the stack's
/// `custom_effects` (horizon-client-render's brewing.rs).
fn contents_effects(stack: &ItemStack) -> Vec<(&'static str, i32, i32)> {
    let potion = stack.potion().and_then(defs::potion);
    let custom = stack.custom_potion_effects();
    potion
        .map_or(&[][..], |d| d.effects)
        .iter()
        .copied()
        .chain(custom.iter().filter_map(|(id, duration, amp)| Some((defs::effect(id)?.id, *duration, *amp))))
        .collect()
}

/// `ThrownSplashPotion.onHitAsPotion`: the squared distance from the potion's
/// box at the hit point to an entity's box grown by the hit margin, for
/// entities that meet the potion's box grown by (4, 2, 4); none at 16 or more.
fn splash_distance_sqr(at: Vec3, age: u32, bounds: Aabb) -> Option<f64> {
    let potion = Aabb::new(Vec3::new(at.x - 0.125, at.y, at.z - 0.125), Vec3::new(at.x + 0.125, at.y + 0.25, at.z + 0.125));
    if !potion.inflate(Vec3::new(4.0, 2.0, 4.0)).intersects(bounds) {
        return None;
    }
    let margin = ((f64::from(age) - 2.0) / 20.0).clamp(0.0, 0.3);
    let d2 = potion.distance_squared_to_box(bounds.inflate(Vec3::new(margin, margin, margin)));
    (d2 < 16.0).then_some(d2)
}

fn player_bounds(player: &Player) -> Aabb {
    let p = &player.motion;
    let w = f64::from(p.dimensions.width) / 2.0;
    Aabb::new(Vec3::new(p.position.x - w, p.position.y, p.position.z - w), Vec3::new(p.position.x + w, p.position.y + f64::from(p.dimensions.height), p.position.z + w))
}

impl Potions {
    /// `PotionItem.use` / `ThrowablePotionItem.use` for `stack` in hotbar
    /// slot `slot`; None for an item that isn't a potion.
    pub fn use_item(&mut self, player: &mut Player, stack: &ItemStack, slot: usize) -> Option<Used> {
        match &*stack.item {
            "minecraft:potion" | "minecraft:ominous_bottle" => {
                if self.using.is_none() {
                    self.using = Some((slot, 0));
                }
                Some(Used::Drinking)
            }
            "minecraft:splash_potion" | "minecraft:lingering_potion" => {
                let eye = player.eye();
                // the throw sound's pitch draw
                let _ = player.world.random.next_float();
                let power = 0.5;
                // Projectile.shootFromRotation(xRot, yRot, -20, 0.5, 1.0)
                let m = &player.motion;
                let (yaw, pitch) = (m.yaw.to_radians(), m.pitch.to_radians());
                let dir = [-yaw.sin() * pitch.cos(), -(m.pitch - 20.0).to_radians().sin(), yaw.cos() * pitch.cos()];
                let l = dir.iter().map(|c| f64::from(*c).powi(2)).sum::<f64>().sqrt().max(1e-9);
                let r = &mut player.world.random;
                let mut jitter = || r.triangle(0.0, 0.0172275);
                let v = Vec3::new((f64::from(dir[0]) / l + jitter()) * power, (f64::from(dir[1]) / l + jitter()) * power, (f64::from(dir[2]) / l + jitter()) * power);
                // the thrower's movement is added (on the ground, not its fall)
                let (pv, on_ground) = (player.motion.velocity, player.motion.ground.on_ground);
                let v = Vec3::new(v.x + pv.x, v.y + if on_ground { 0.0 } else { pv.y }, v.z + pv.z);
                let at = Vec3::new(eye[0], eye[1] - 0.1, eye[2]);
                self.thrown.push(Thrown { stack: ItemStack { count: 1, ..stack.clone() }, previous: at, position: at, velocity: v, age: 0 });
                Some(Used::Thrown)
            }
            _ => None,
        }
    }

    /// Drinking while the use key is held: after 32 ticks the potion's
    /// effects, and the bottle back. `stack` is in the drinking slot; the
    /// stack it leaves there (None: unchanged) and a bottle for the
    /// inventory, when there is one to give.
    pub fn tick_drinking(&mut self, player: &mut Player, stack: &ItemStack, creative: bool) -> Option<(Option<ItemStack>, Option<ItemStack>)> {
        let (slot, ticks) = self.using?;
        if &*stack.item != "minecraft:potion" && &*stack.item != "minecraft:ominous_bottle" {
            self.using = None;
            return None;
        }
        let ticks = ticks + 1;
        let remaining = 32u32.saturating_sub(ticks);
        // Consumable.emitParticlesAndSounds: the drink sound's pitch draws every 4 ticks near the end
        if remaining <= 25 && remaining.is_multiple_of(4) {
            let _ = player.world.random.next_float();
        }
        if ticks < 32 {
            self.using = Some((slot, ticks));
            return None;
        }
        self.using = None;
        if &*stack.item == "minecraft:ominous_bottle" {
            // OminousBottleItem: Bad Omen for 2 hours (120000 ticks), its amplifier
            let amp = stack.data().and_then(|d| d.other("minecraft:ominous_bottle_amplifier")).and_then(|t| match t {
                horizon_world::nbt::Tag::Int(v) => Some(*v),
                _ => None,
            }).unwrap_or(0);
            self.add_effect(player, EffectInstance::new("bad_omen", 120000, amp));
        } else {
            // PotionContents.onConsume: the potion's and the custom effects at the stack's duration scale
            let (lasting, now) = PlayerEffects::contents_effects(&contents_effects(stack), stack.potion_duration_scale());
            for e in lasting {
                self.add_effect(player, e);
            }
            for a in now {
                self.apply_action(player, a, creative);
            }
        }
        if creative {
            return Some((None, None));
        }
        let left = (stack.count > 1).then(|| ItemStack { count: stack.count - 1, ..stack.clone() });
        let bottle = (&*stack.item == "minecraft:potion").then(|| ItemStack::new("minecraft:glass_bottle", 1));
        Some(match left {
            // the last one: the bottle takes its place
            None => (bottle.or_else(|| Some(ItemStack::new("minecraft:air", 0))), None),
            Some(left) => (Some(left), bottle),
        })
    }

    /// `LivingEntity.addEffect` on the player, then its modifiers and flags.
    pub fn add_effect(&mut self, player: &mut Player, effect: EffectInstance) -> bool {
        let (id, amp) = (effect.id, effect.amplifier);
        let changed = self.effects.add(effect);
        self.apply_status(player);
        if id == "absorption" {
            let target = 4.0 * (amp + 1) as f32;
            let current = player.motion.health.absorption();
            let _ = player.motion.set_health(current.max(target), true);
        }
        changed
    }

    /// An instant effect's action on the player.
    pub fn apply_action(&mut self, player: &mut Player, action: EffectAction, creative: bool) {
        let p = &mut player.motion;
        match action {
            EffectAction::Heal(amount) => {
                let max = p.attribute("minecraft:max_health").unwrap_or(20.0) as f32;
                let h = p.health.health();
                if h > 0.0 {
                    let _ = p.set_health((h + amount).min(max), false);
                }
            }
            EffectAction::Hurt(source, amount) => {
                if !creative {
                    player.hurt(source, amount);
                }
            }
            EffectAction::Poison => {
                if !creative && p.health.health() > 1.0 {
                    player.hurt("minecraft:magic", 1.0);
                }
            }
            EffectAction::Exhaust(amount) => p.cause_food_exhaustion(amount),
            EffectAction::Eat(nutrition, saturation) => {
                let food = &mut p.health.food;
                food.food = (food.food + nutrition).clamp(0, 20);
                food.saturation = (food.saturation + nutrition as f32 * saturation * 2.0).clamp(0.0, food.food as f32);
            }
        }
    }

    /// The effects' attribute modifiers and movement flags on the player
    /// (`apply_effect_status`).
    fn apply_status(&mut self, player: &mut Player) {
        let p = &mut player.motion;
        let modifiers = self.effects.modifiers();
        if modifiers != self.applied {
            for (attr, id, _, op) in &self.applied {
                let _ = p.set_modifier(attr, id, 0.0, op, false);
            }
            for (attr, id, amount, op) in &modifiers {
                let _ = p.set_modifier(attr, id, *amount, op, true);
            }
            self.applied = modifiers;
        }
        if self.effects.amplifier("absorption").is_none() && p.health.absorption() > 0.0 {
            let _ = p.set_health(0.0, true);
        }
        let mut status = self.effects.status();
        status.protection = std::mem::take(&mut p.status.protection);
        p.status = status;
    }

    /// One game tick: the player's effects (`LivingEntity.tickEffects`; all
    /// gone on death), the potions in flight, the clouds.
    pub fn tick(&mut self, player: &mut Player, facts: Option<&BlockFacts>, mut particles: Option<&mut Particles>, creative: bool) {
        if player.motion.health.dead_or_dying() {
            self.effects.clear();
        }
        for a in self.effects.tick() {
            self.apply_action(player, a, creative);
        }
        self.apply_status(player);
        self.tick_thrown(player, facts, &mut particles, creative);
        self.tick_clouds(player, &mut particles, creative);
    }

    fn tick_thrown(&mut self, player: &mut Player, facts: Option<&BlockFacts>, particles: &mut Option<&mut Particles>, creative: bool) {
        let mut thrown = std::mem::take(&mut self.thrown);
        let mut landed = Vec::new();
        let full = |p: Vec3| {
            let state = player.world.block(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32);
            facts.is_some_and(|f| f.get(state).full_collision)
        };
        thrown.retain_mut(|t| {
            t.age += 1;
            t.previous = t.position;
            // its motion: gravity 0.05, slowed in water
            let water = facts.is_some_and(|f| f.get(player.world.block(t.position.x.floor() as i32, t.position.y.floor() as i32, t.position.z.floor() as i32)).fluid == Fluid::Water);
            let inertia = if water { 0.8 } else { 0.99 };
            t.velocity = Vec3::new(t.velocity.x * inertia, (t.velocity.y - 0.05) * inertia, t.velocity.z * inertia);
            // a block hit along the step (sampled), or out of the world
            for i in 1..=4 {
                let f = f64::from(i) / 4.0;
                let p = Vec3::new(t.position.x + t.velocity.x * f, t.position.y + t.velocity.y * f, t.position.z + t.velocity.z * f);
                if full(p) {
                    landed.push((t.stack.clone(), p, t.age));
                    return false;
                }
            }
            t.position = t.position.add_vector(t.velocity);
            t.age < 1200 && t.position.y > -128.0
        });
        self.thrown = thrown;
        for (stack, at, age) in landed {
            self.splash(player, &stack, at, age, particles, creative);
        }
    }

    /// `AbstractThrownPotion.onHit`: the break's particles (level event 2007
    /// for a potion with instant effects, 2002 otherwise), then a lingering
    /// potion's cloud or the splash on the player in range.
    fn splash(&mut self, player: &mut Player, stack: &ItemStack, at: Vec3, age: u32, particles: &mut Option<&mut Particles>, creative: bool) {
        let block = [at.x, at.y, at.z].map(|v| v.floor() as i32);
        let potion = stack.potion().and_then(defs::potion);
        let instant_effects = potion.is_some_and(|d| d.effects.iter().any(|(id, ..)| defs::effect(id).is_some_and(|e| e.instant)));
        let color = defs::potion_color(stack.potion());
        if let Some(p) = particles.as_deref_mut() {
            p.potion_splash(block, color, instant_effects);
        }
        let Some(def) = potion else { return };
        if &*stack.item == "minecraft:lingering_potion" {
            // radius 3, wait 10, 600 ticks, shrinking to nothing; a potion
            // with no effects leaves none
            if !def.effects.is_empty() {
                self.clouds.push(Cloud { at: [at.x, at.y, at.z], radius: 3.0, age: 0, duration: 600, effects: def.effects.to_vec(), radius_per_tick: -3.0 / 600.0, color, player_until: None });
            }
            return;
        }
        // ThrownSplashPotion.applySplash on the player
        let Some(d2) = splash_distance_sqr(at, age, player_bounds(player)) else { return };
        let intensity = 1.0 - d2.sqrt() / 4.0;
        for (id, duration, amp) in def.effects {
            if defs::effect(id).is_some_and(|e| e.instant) {
                if let Some(a) = instant(id, *amp, intensity) {
                    // indirect magic: the thrown potion's
                    let a = match a {
                        EffectAction::Hurt("minecraft:magic", amount) => EffectAction::Hurt("minecraft:indirect_magic", amount),
                        a => a,
                    };
                    self.apply_action(player, a, creative);
                }
            } else {
                let d = (intensity * f64::from(*duration) + 0.5) as i32;
                if d > 20
                    && let Some(e) = defs::effect(id)
                {
                    self.add_effect(player, EffectInstance::new(e.id, d, *amp));
                }
            }
        }
    }

    /// `AreaEffectCloud.tick`: its particles, then (after its wait) it
    /// shrinks, and every 5 ticks affects the player inside its box and
    /// radius unless they were in the last 20 ticks, which takes some of
    /// its radius.
    fn tick_clouds(&mut self, player: &mut Player, particles: &mut Option<&mut Particles>, creative: bool) {
        let mut clouds = std::mem::take(&mut self.clouds);
        clouds.retain_mut(|c| {
            c.age += 1;
            if c.age - LINGERING_WAIT >= c.duration {
                return false;
            }
            let waiting = c.age < LINGERING_WAIT;
            if let Some(p) = particles.as_deref_mut() {
                p.cloud(c.at, c.radius, waiting, c.color);
            }
            if waiting {
                return true;
            }
            c.radius += c.radius_per_tick;
            if c.radius < 0.5 {
                return false;
            }
            if c.age % 5 != 0 {
                return true;
            }
            if c.player_until.is_some_and(|u| c.age >= u) {
                c.player_until = None;
            }
            let r = f64::from(c.radius);
            let area = Aabb::new(Vec3::new(c.at[0] - r, c.at[1], c.at[2] - r), Vec3::new(c.at[0] + r, c.at[1] + 0.5, c.at[2] + r));
            let pos = player.motion.position;
            let (dx, dz) = (pos.x - c.at[0], pos.z - c.at[2]);
            if c.player_until.is_none() && player_bounds(player).intersects(area) && dx * dx + dz * dz <= f64::from(c.radius * c.radius) {
                c.player_until = Some(c.age + REAPPLICATION_DELAY);
                // instant effects at half strength (`applyInstantaneousEffect`
                // with 0.5, indirect magic), the others at the lingering
                // item's 0.25 duration scale (`withScaledDuration`)
                for (id, duration, amp) in &c.effects {
                    let Some(e) = defs::effect(id) else { continue };
                    if e.instant {
                        if let Some(a) = instant(id, *amp, 0.5) {
                            let a = match a {
                                EffectAction::Hurt("minecraft:magic", amount) => EffectAction::Hurt("minecraft:indirect_magic", amount),
                                a => a,
                            };
                            self.apply_action(player, a, creative);
                        }
                    } else {
                        let d = if *duration == -1 { -1 } else { ((f64::from(*duration) * 0.25) as i32).max(1) };
                        self.add_effect(player, EffectInstance::new(e.id, d, *amp));
                    }
                }
                // setRadiusOnUse(-0.5)
                c.radius -= 0.5;
                if c.radius < 0.5 {
                    return false;
                }
            }
            true
        });
        self.clouds.append(&mut clouds);
    }

    /// The effects as the HUD's icons (`Hud.extractEffects`).
    pub fn icons(&self) -> Vec<horizon_render_core::hud_overlays::EffectIcon> {
        self.effects.list.iter().map(horizon_render_core::hud_overlays::EffectIcon::from).collect()
    }

    /// The effects saved with the player: (id, duration, amplifier, ambient, particles).
    pub fn saved(&self) -> Vec<(String, i32, i32, bool, bool)> {
        self.effects.saved()
    }
    pub fn load(&mut self, player: &mut Player, saved: &[(String, i32, i32, bool, bool)]) {
        self.effects = PlayerEffects::from_saved(saved);
        self.apply_status(player);
    }
}

impl Particles {
    /// `LevelEventHandler.potionSplashParticles` (2002 with `Effect`, 2007
    /// with `InstantEffect`): eight splash potion crumbs, and a hundred spell
    /// particles in the potion's colour flung out in a disc.
    pub fn potion_splash(&mut self, pos: [i32; 3], color: u32, instant: bool) {
        let ty = if instant { ParticleType::InstantEffect } else { ParticleType::Effect };
        let at = [f64::from(pos[0]) + 0.5, f64::from(pos[1]), f64::from(pos[2]) + 0.5];
        let crumb = ParticleOptions::item(vec!["item/splash_potion".into()]);
        let Some(engine) = self.engine() else { return };
        let crumbs: Vec<[f64; 3]> = (0..8)
            .map(|_| {
                let r = engine.level_random();
                [r.next_gaussian() * 0.15, r.next_double() * 0.2, r.next_gaussian() * 0.15]
            })
            .collect();
        for v in crumbs {
            engine.add(&crumb, at, v);
        }
        let channel = |shift: u32| (color >> shift & 0xFF) as f32 / 255.0;
        let rgb = [channel(16), channel(8), channel(0)];
        for _ in 0..100 {
            let r = engine.level_random();
            let dist = r.next_double() * 4.0;
            let angle = r.next_double() * std::f64::consts::PI * 2.0;
            let velocity = [angle.cos() * dist, 0.01 + r.next_double() * 0.5, angle.sin() * dist];
            let brightness = 0.75 + r.next_float() * 0.25;
            let options = ParticleOptions { color: [rgb[0] * brightness, rgb[1] * brightness, rgb[2] * brightness, 1.0], scale: dist as f32, ..ParticleOptions::simple(ty) };
            engine.add(&options, [at[0] + velocity[0] * 0.1, at[1] + 0.3, at[2] + velocity[2] * 0.1], velocity);
        }
    }

    /// `AreaEffectCloud`'s client tick (horizon-client's `cloud_client_tick`):
    /// while waiting a few particles at its middle, then over its disc,
    /// entity effects in the potion's colour.
    pub fn cloud(&mut self, at: [f64; 3], radius: f32, waiting: bool, color: u32) {
        let Some(engine) = self.engine() else { return };
        if waiting && engine.random().next_boolean() {
            return;
        }
        let (count, spread) = if waiting { (2, 0.2) } else { ((std::f32::consts::PI * radius * radius).ceil() as i32, radius) };
        let c = |shift: u32| (color >> shift & 255) as f32 / 255.0;
        let options = ParticleOptions::colored(ParticleType::EntityEffect, [c(16), c(8), c(0), 1.0]);
        for _ in 0..count {
            let r = engine.random();
            let angle = r.next_float() * std::f32::consts::TAU;
            let distance = r.next_float().sqrt() * spread;
            let p = [at[0] + f64::from(angle.cos() * distance), at[1], at[2] + f64::from(angle.sin() * distance)];
            // while waiting, now and then the plain white one; an entity effect stays still
            let plain = waiting && r.next_boolean();
            let o = if plain { ParticleOptions::colored(ParticleType::EntityEffect, [1.0; 4]) } else { options.clone() };
            // `addAlwaysVisibleParticle`
            engine.add_with(&o, p, [0.0; 3], false, true);
        }
    }
}
