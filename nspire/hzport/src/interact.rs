//! Breaking and placing, per game tick (`MultiPlayerGameMode` /
//! `Minecraft.startAttack`, `continueAttack`, `startUseItem`): the block under
//! the crosshair; creative's instant break; survival's break time from the
//! held tool and the block (`BlockBehaviour.getDestroyProgress`: tool speed /
//! hardness / 30, or / 100 when the block needs a tool the hand lacks), its
//! drops from the loot tables into the inventory. What a break, a right click
//! and every tick do to the blocks is Horizon's block simulation (level.rs):
//! doors open, a door is two blocks, torches go on walls, a torch drops when
//! its wall is broken.
use crate::blocks::{BlockModels, Edits, FLUID, TARGET};
use crate::items::{Inventory, ItemDb, Stack};
use crate::keys;
use crate::level::{Level, face};
use crate::player::Player;
use crate::scene::{Error, SectionMesh};
use horizon_world::level::LevelEvent;

/// `Player.blockInteractionRange`: 4.5, creative 5.
const REACH: f64 = 4.5;
const REACH_CREATIVE: f64 = 5.0;

pub struct Interact {
    pub models: BlockModels,
    pub edits: Edits,
    pub db: ItemDb,
    pub inv: Inventory,
    /// Horizon's block simulation (None without its tables: plain set/clear)
    pub level: Option<Level>,
    /// dropped items (None without their tables: drops go to the inventory)
    pub drops: Option<crate::drops::Drops>,
    /// the looked-at block and the cell in front of it
    pub target: Option<([i32; 3], [i32; 3])>,
    /// where the look ray hits the target's outline shape
    hit: [f64; 3],
    /// survival: the block being broken and how far (0..1)
    breaking: Option<([i32; 3], f32)>,
    /// `destroyDelay` / `rightClickDelay`, ticks
    cooldown: u8,
    air: u32,
    /// lit TNT (`PrimedTnt`), until it explodes
    pub tnt: Vec<crate::tnt::PrimedTnt>,
    /// blocks falling (`FallingBlockEntity`)
    pub falling: Vec<crate::falling::Falling>,
    /// Eyes of Ender in flight, and the world's seed for the strongholds
    pub eyes: Vec<crate::ender::EyeOfEnder>,
    /// firework rockets (one boosting a gliding player is attached)
    pub rockets: Vec<crate::rockets::Rocket>,
    /// the paintings on the walls
    pub paintings: crate::paintings::Paintings,
    /// the cushions (and the one the player sits on)
    pub cushions: crate::cushions::Cushions,
    /// what chests, barrels, hoppers, furnaces... hold
    pub storage: crate::storage::Storage,
    /// a villager or wandering trader used: its id, for the game to open the trading screen
    pub trade_request: Option<u32>,
    /// the world's random sequences of the trade sets (`RandomSequences`)
    pub trade_sequences: horizon_motion_core::random_sequences::RandomSequences,
    /// the game's data folder (what the trading screen reads)
    pub root: std::path::PathBuf,
    /// the world's game rules (rules.rs); `set_rules` passes them on
    pub rules: crate::rules::GameRules,
    /// the player's statistics (stats.rs)
    pub stats: crate::stats::Stats,
    /// an End portal the player stepped in (`EndPortalBlock.entityInside`)
    pub end_travel: bool,
    /// the End's spike crystals to place (end.rs), as their chunks are made
    pub end_crystals: Vec<[f64; 3]>,
    /// the dragon fight while in the End (dragon.rs)
    pub dragon: Option<crate::dragon::Fight>,
    /// the advancements (advance.rs) and the biome names they read
    pub adv: crate::advance::Advancements,
    pub biome_names: std::collections::HashMap<u16, String>,
    /// the explosion being made breaks blocks (not a mob's without mob_griefing)
    explode_blocks: bool,
    /// each spawner's `spawnDelay` (-1: to be drawn), not saved (vanilla's starts at 20)
    spawn_delays: std::collections::HashMap<[i32; 3], i32>,
    pub seed: i64,
    strongholds: Option<Vec<[i32; 2]>>,
    /// arrows in flight or stuck (`AbstractArrow`)
    pub arrows: Vec<horizon_motion_core::projectiles::Projectile>,
    /// Performance's Ambient Effects (torch smoke, drips, falling leaves)
    pub ambient_effects: bool,
    /// the player's experience and the orbs about
    pub xp: crate::xp::Xp,
    /// the thrown items' icons (`ThrownItemRenderer`), by sprite
    thrown_icons: std::collections::HashMap<String, Option<(usize, usize, Vec<u32>)>>,
    /// the held bow being drawn: ticks since `startUsingItem`
    pub drawing: Option<u32>,
    /// particles (None until the GUI pack's sprites are there)
    pub particles: Option<crate::particles::Particles>,
    /// blocks' ambient effects (torch flames, smoke, drips, ...)
    pub ambient: Option<crate::ambient::Ambient>,
    /// the fishing hook (`FishingHook`) and the fishing loot
    pub fishing: crate::fishing::Fishing,
    /// the blocks' loot tables (Silk Touch, Fortune, ...), when present
    pub block_loot: Option<crate::block_loot::BlockLoot>,
    /// what the carts and crystals asked of the level, run in the tick
    cart_fx: Vec<crate::carts::Effect>,
    /// the player's nether portal state (`PortalProcessor`, `portalCooldown`)
    pub portal: horizon_motion_core::nether_portal::PortalState,
    /// the portal block the player went through: the game travels
    pub travel: Option<[i32; 3]>,
    /// the worn items whose modifiers are on the player now, and those
    /// modifiers (`LivingEntity.collectEquipmentChanges`)
    worn_seen: [Option<Stack>; 5],
    worn_applied: Vec<(String, String)>,
    /// ticks spent gliding (the elytra wears a point a second)
    glide_ticks: u32,
    /// the ender pearl's `use_cooldown` left
    throw_cooldown: u32,
    /// the player's effects, a potion being drunk, potions thrown
    pub potions: crate::potions::Potions,
    /// Simulation Distance: the chunks this many around the player tick
    /// (scheduled ticks: fluids, redstone, ...); the others are only shown
    pub simulation: i32,
    /// the chunks the block simulation has now
    simulated: std::collections::HashSet<(i32, i32)>,
    /// Chunk Loading: the milliseconds a frame for the chunks coming in
    pub stream_budget_ms: u32,
    /// the axe's, hoe's and shovel's block transformers, read at their first use
    transformers: Option<horizon_motion_core::block_transform::Transformers>,
    /// the mobs (Horizon's mob code; None without their tables)
    pub mobs: Option<crate::mobs::Mobs>,
    /// ticks since the player last attacked (`attackStrengthTicker`)
    attack_ticks: i32,
    /// the game mode the last tick ran in (chunks coming in between ticks)
    creative: bool,
    /// multiplayer (net.rs): what the player did, for the server (kind,
    /// bytes); None in singleplayer. The world is the server's: what is done
    /// here is shown at once and the server's answer has the last word.
    pub net_out: Option<Vec<(u8, Vec<u8>)>>,
    /// multiplayer: the block being broken as the server was told (and its face)
    net_digging: Option<([i32; 3], u8)>,
}

/// `Direction` 3D data value of the face from `block` to `before` (0 down, 1 up, 2 north, 3 south, 4 west, 5 east).
fn face_id(block: [i32; 3], before: [i32; 3]) -> u8 {
    match [before[0] - block[0], before[1] - block[1], before[2] - block[2]] {
        [0, -1, 0] => 0,
        [0, 1, 0] => 1,
        [0, 0, -1] => 2,
        [0, 0, 1] => 3,
        [-1, 0, 0] => 4,
        _ => 5,
    }
}
fn net_pos(b: [i32; 3], face: u8) -> Vec<u8> {
    let mut v = Vec::with_capacity(13);
    for c in b {
        v.extend_from_slice(&c.to_le_bytes());
    }
    v.push(face);
    v
}

/// `BowItem.getUseDuration`.
const BOW_USE: u32 = 72000;
/// What a bow shoots (`ProjectileWeaponItem.ARROW_ONLY`).
const ARROWS: [&str; 3] = ["minecraft:arrow", "minecraft:tipped_arrow", "minecraft:spectral_arrow"];

impl Interact {
    pub fn new(models: BlockModels, edits: Edits, db: ItemDb, level: Option<Level>, drops: Option<crate::drops::Drops>, player: &Player) -> Self {
        let air = player.default_state("minecraft:air").unwrap_or(0);
        Self {
            models,
            edits,
            db,
            inv: Inventory::default(),
            level,
            drops,
            target: None,
            hit: [0.0; 3],
            breaking: None,
            cooldown: 0,
            air,
            tnt: Vec::new(),
            falling: Vec::new(),
            eyes: Vec::new(),
            rockets: Vec::new(),
            paintings: Default::default(),
            cushions: Default::default(),
            storage: Default::default(),
            spawn_delays: std::collections::HashMap::new(),
            trade_request: None,
            trade_sequences: Default::default(),
            root: std::path::PathBuf::new(),
            rules: Default::default(),
            explode_blocks: true,
            stats: Default::default(),
            end_travel: false,
            end_crystals: Vec::new(),
            dragon: None,
            adv: Default::default(),
            biome_names: Default::default(),
            seed: 0,
            strongholds: None,
            arrows: Vec::new(),
            thrown_icons: Default::default(),
            ambient_effects: true,
            xp: crate::xp::Xp::new({ use horizon_core::random::RandomSource; player.world.random.clone().next_long() }),
            drawing: None,
            particles: None,
            ambient: None,
            fishing: crate::fishing::Fishing::default(),
            block_loot: None,
            cart_fx: Vec::new(),
            portal: Default::default(),
            travel: None,
            worn_seen: [None; 5],
            worn_applied: Vec::new(),
            glide_ticks: 0,
            throw_cooldown: 0,
            potions: crate::potions::Potions::default(),
            simulation: 2,
            stream_budget_ms: STREAM_BUDGET_MS as u32,
            simulated: player.world.chunks.keys().copied().collect(),
            mobs: None,
            transformers: None,
            attack_ticks: 100,
            creative: false,
            net_out: None,
            net_digging: None,
        }
    }

    /// `f` with the mobs and what their tick reads of the game (the item
    /// facts, the biomes); nothing without them.
    pub fn with_mobs<R>(&mut self, player: &mut Player, f: impl FnOnce(&mut crate::mobs::Mobs, &mut crate::mobs::Env) -> R) -> Option<R> {
        let mut mobs = self.mobs.take()?;
        if mobs.dye_mixes.is_empty() {
            mobs.dye_mixes = self.dye_mixes();
        }
        let held = self.inv.selected().map(|s| std::sync::Arc::<str>::from(self.db.items[s.item as usize].id.as_str()));
        let effects: Vec<&'static str> = self.potions.effects.list.iter().map(|e| e.id).collect();
        let r = match (self.drops.as_ref(), self.ambient.as_ref()) {
            (Some(d), Some(a)) => {
                let held_enchants = self.inv.selected().map(|s| self.db.stack(s).enchantments().to_vec()).unwrap_or_default();
                let nether = mobs.nether;
                let gold_armor = self.wearing_gold();
                let mut env = crate::mobs::Env { player, facts: &d.facts, biomes: &a.biomes, creative: self.creative, held, held_enchants, effects, simulation: self.simulation, nether, gold_armor };
                Some(f(&mut mobs, &mut env))
            }
            _ => None,
        };
        self.mobs = Some(mobs);
        r
    }

    /// What the mobs did, carried out: blocks set and broken (kept as edits),
    /// explosions, arrows, dropped items, effects on the player, particles.
    fn apply_mobs(&mut self, player: &mut Player, out: crate::mobs::Outcome, creative: bool, changed: &mut Vec<[i32; 3]>, events: &mut Vec<LevelEvent>) {
        use horizon_world::registry::BlockStateId;
        let named: Vec<([i32; 3], u32)> = out.names.into_iter().filter_map(|(pos, name)| Some((pos, player.default_state(name)?))).collect();
        for (pos, state) in out.sets.into_iter().chain(named) {
            if player.world.set(pos[0], pos[1], pos[2], BlockStateId(state)).is_ok() {
                self.edits.0.insert(pos, state);
                changed.push(pos);
            }
        }
        for (pos, drop) in out.breaks {
            let state = player.world.block(pos[0], pos[1], pos[2]).0;
            if state == self.air {
                continue;
            }
            if drop {
                let name = Self::block_name(player, state);
                let (drops, harvest) = self.db.drops(state, &name, true);
                if harvest {
                    self.give(pos, drops);
                }
            }
            if player.world.set(pos[0], pos[1], pos[2], BlockStateId(self.air)).is_ok() {
                self.edits.0.insert(pos, self.air);
                changed.push(pos);
            }
        }
        for (centre, radius) in out.explosions {
            // `ExplosionInteraction.MOB`: mob_griefing off keeps the blocks
            self.explode_blocks = self.rules.bool("mob_griefing");
            self.explode(player, centre, radius, creative, changed, events);
            self.explode_blocks = true;
        }
        // what the mobs threw (a piglin's barter), stacks with their data
        if let Some(d) = self.drops.as_mut() {
            for (stack, from, v) in out.thrown {
                d.spawn(stack, from, v);
            }
        }
        // `createWitherRose`: on air that can hold it (mobGriefing), else an item
        for at in out.roses {
            let pos = [at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32];
            let rose = player.default_state("minecraft:wither_rose");
            let air = player.world.block(pos[0], pos[1], pos[2]).0 == self.air;
            let placed = air && rose.is_some_and(|rose| self.level.as_mut().is_some_and(|l| l.place_if_survives(&mut player.world, pos, rose, changed, events)));
            if placed {
                if let Some(rose) = rose {
                    self.edits.0.insert(pos, rose);
                }
            } else if let Some(d) = self.drops.as_mut() {
                use horizon_core::random::RandomSource;
                let r = &mut player.world.random;
                let v = [r.next_double() * 0.2 - 0.1, 0.2, r.next_double() * 0.2 - 0.1];
                d.spawn(horizon_motion_core::items::ItemStack::new("minecraft:wither_rose", 1), at, v);
            }
        }
        self.arrows.extend(out.projectiles);
        if let Some(d) = self.drops.as_mut() {
            for (item, count, at) in out.items {
                let r = &mut player.world.random;
                use horizon_core::random::RandomSource;
                let v = [r.next_double() * 0.2 - 0.1, 0.2, r.next_double() * 0.2 - 0.1];
                d.spawn(horizon_motion_core::items::ItemStack { item, count, damage: 0, extra: None }, at, v);
            }
        }
        // wind charges' bursts (game/wind.rs `wind_burst`): pushes only
        for (centre, radius, multiplier) in out.winds {
            let models = &self.models;
            let occludes = |p: [i32; 3]| models.flags(player.world.block(p[0], p[1], p[2]).0) & crate::blocks::OCCLUDES != 0;
            if let Some(m) = self.mobs.as_mut() {
                m.wind_burst(centre, radius, multiplier, &occludes);
            }
            let (lo, hi) = player.bounds();
            let feet = [player.motion.position.x, player.motion.position.y, player.motion.position.z];
            if let Some(v) = crate::mobs::wind_push(centre, f64::from(radius * 2.0), multiplier, feet, player.eye(), lo, hi, &occludes) {
                let m = &mut player.motion;
                m.velocity = horizon_core::geometry::Vec3::new(m.velocity.x + v[0], m.velocity.y + v[1], m.velocity.z + v[2]);
            }
        }
        // sculk.rs `darkness_on_player`: within the radius, unless the
        // darkness has more than DARKNESS_REAPPLY ticks left (unseen icon)
        for (at, radius) in out.darkness {
            let p = player.motion.position;
            let d2 = (p.x - at[0]).powi(2) + (p.y - at[1]).powi(2) + (p.z - at[2]).powi(2);
            if creative || d2 >= radius * radius {
                continue;
            }
            if self.potions.effects.get("darkness").is_some_and(|e| e.duration > horizon_motion_core::mobs::warden::DARKNESS_REAPPLY - 1) {
                continue;
            }
            let mut e = horizon_motion_core::effects::EffectInstance::new("darkness", horizon_motion_core::mobs::warden::DARKNESS_DURATION, 0);
            e.visible = false;
            self.potions.add_effect(player, e);
        }
        // creatures.rs `elder_curse_player`: within 50 blocks, mining fatigue
        // III for 5 minutes unless as strong a one has a minute yet
        for at in out.curses {
            let p = player.motion.position;
            let d2 = (p.x - at[0]).powi(2) + (p.y - at[1]).powi(2) + (p.z - at[2]).powi(2);
            if creative || d2 >= 2500.0 || player.motion.health.dead_or_dying() {
                continue;
            }
            if self.potions.effects.get("mining_fatigue").is_some_and(|e| e.amplifier >= 2 && !e.ends_within(1199)) {
                continue;
            }
            self.potions.add_effect(player, horizon_motion_core::effects::EffectInstance::new("minecraft:mining_fatigue", 6000, 2));
        }
        for (at, amount) in out.orbs {
            self.xp.award(at, amount);
        }
        for (id, ticks, amplifier) in out.effects {
            self.potions.add_effect(player, horizon_motion_core::effects::EffectInstance::new(id, ticks, amplifier));
        }
        if let Some(p) = self.particles.as_mut() {
            for (ty, at, v) in out.particles {
                p.add(ty, at, v);
            }
        }
    }

    /// `Player.getProjectile` for a bow: the first arrow in the inventory.
    fn arrow_slot(&self) -> Option<usize> {
        let sel = self.inv.selected;
        let is_arrow = |i: usize| self.inv.slots[i].is_some_and(|s| ARROWS.contains(&self.db.items[s.item as usize].id.as_str()));
        // the held hand first (an arrow can't be in it while it holds the bow), then in order
        std::iter::once(sel).chain(0..36).find(|&i| is_arrow(i))
    }

    fn holds_bow(&self) -> bool {
        self.inv.selected().is_some_and(|s| self.db.items[s.item as usize].id == "minecraft:bow")
    }

    /// The bow's draw for the hand (`ItemPose::Bow`'s `ticks_used`), `partial` into the tick.
    pub fn bow_pose(&self, partial: f32) -> Option<f32> {
        self.drawing.filter(|_| self.holds_bow()).map(|t| t as f32 + partial - 1.0)
    }

    /// `BowItem.releaseUsing` (Horizon's `release_bow`): power from the
    /// draw's length, an arrow at power x 3 with inaccuracy 1 from just
    /// under the eyes, critical at full power; survival uses the arrow.
    fn release_bow(&mut self, player: &mut Player, ticks: u32, creative: bool) {
        use horizon_motion_core::{arrows::drawn_ammo, items::ItemStack, mobs::Who, projectiles::{Projectile, ProjectileKind}};
        let f = ticks as f32 / 20.0;
        let power = ((f * f + f * 2.0) / 3.0).min(1.0);
        if power < 0.1 {
            return;
        }
        let slot = self.arrow_slot();
        if slot.is_none() && !creative {
            return;
        }
        let ammo = slot
            .and_then(|i| self.inv.slots[i])
            .map_or_else(|| ItemStack::new("minecraft:arrow", 1), |s| ItemStack::new(&self.db.items[s.item as usize].id, 1));
        let eye = player.eye();
        let kind = ProjectileKind::Arrow { base_damage: 2.0, critical: power >= 1.0, effect: None };
        let mut arrow = Projectile::new(kind, horizon_core::geometry::Vec3::new(eye[0], eye[1] - 0.1, eye[2]), Some(Who::Player));
        if let Some(a) = arrow.arrow.as_mut() {
            a.set_item(&drawn_ammo(&ammo, creative));
            a.set_owner(Some(Who::Player));
            a.fired_from_weapon = Some(ItemStack::new("minecraft:bow", 1));
        }
        let (velocity, on_ground) = (player.motion.velocity, player.motion.ground.on_ground);
        let (pitch, yaw) = (player.motion.pitch, player.motion.yaw);
        arrow.shoot_from_rotation(&mut player.world.random, pitch, yaw, 0.0, power * 3.0, 1.0, velocity, on_ground);
        self.arrows.push(arrow);
        if !creative && let Some(i) = slot {
            let held = self.inv.selected;
            self.inv.selected = i;
            self.inv.use_selected(1);
            self.inv.selected = held;
        }
    }

    /// The arrows' tick (`AbstractArrow.tick`), and the stuck ones the
    /// player walks into picked up (`playerTouch`: into the inventory whole).
    fn tick_arrows(&mut self, player: &mut Player, creative: bool) {
        use horizon_motion_core::arrows::{Touch, tick};
        let Some(drops) = self.drops.as_ref() else { return };
        if self.arrows.is_empty() {
            return;
        }
        let dry = |_: horizon_core::position::BlockPos| false;
        let scene = player.arrow_scene(&drops.facts, &dry);
        let (min, max) = player.pickup_box();
        let mut kept = Vec::with_capacity(self.arrows.len());
        // what an arrow can hit: the mobs, and the player (`tick_projectiles`)
        let mut targets: Vec<(horizon_motion_core::mobs::Who, horizon_core::geometry::Aabb)> = self
            .mobs
            .as_ref()
            .map(|m| m.list.iter().filter(|m| m.alive()).map(|m| (horizon_motion_core::mobs::Who::Mob(m.id), m.bounds())).collect())
            .unwrap_or_default();
        {
            let (lo, hi) = player.bounds();
            use horizon_core::geometry::{Aabb, Vec3};
            targets.push((horizon_motion_core::mobs::Who::Player, Aabb::new(Vec3::new(lo[0], lo[1], lo[2]), Vec3::new(hi[0], hi[1], hi[2]))));
        }
        // the ender dragon's parts
        if let Some(f) = self.dragon.as_ref() {
            targets.extend(f.targets().into_iter().map(|(id, b)| (horizon_motion_core::mobs::Who::Mob(id), b)));
        }
        let mut hits = Vec::new();
        for mut a in std::mem::take(&mut self.arrows) {
            let (keep, hit) = tick(&mut a, &scene, &targets);
            if let horizon_motion_core::projectiles::Hit::Entity { who, .. } = hit {
                hits.push((a, who));
                continue;
            }
            // what the tick asks to show: its trail (the rest is sound); taken
            // every tick, as Horizon's game does
            if let Some(st) = a.arrow.as_mut() {
                for e in st.events.drain(..) {
                    if let (horizon_motion_core::arrows::ArrowEvent::Particle { kind, position, velocity }, Some(p)) = (e, self.particles.as_mut()) {
                        use horizon_motion_core::arrows::ArrowParticle;
                        use horizon_render_core::particles::ParticleType;
                        let ty = match kind {
                            ArrowParticle::Bubble => ParticleType::Bubble,
                            ArrowParticle::Crit => ParticleType::Crit,
                            ArrowParticle::Splash => ParticleType::Splash,
                        };
                        p.add(ty, [position.x, position.y, position.z], [velocity.x, velocity.y, velocity.z]);
                    }
                }
            }
            if !keep {
                continue;
            }
            let b = a.bounds();
            let touches = (0..3).all(|i| {
                let (lo, hi) = (b.min_position(), b.max_position());
                let (lo, hi) = ([lo.x, lo.y, lo.z][i], [hi.x, hi.y, hi.z][i]);
                hi > min[i] && lo < max[i]
            });
            if touches && let Some(st) = a.arrow.as_ref() {
                match st.player_touch(creative) {
                    Touch::Give(stack) => {
                        if let Some(item) = self.db.item(&stack.item) {
                            let s = Stack::new(item, stack.count as u8);
                            let mut probe = self.inv.clone();
                            if probe.add(&self.db, s).is_none() {
                                self.inv = probe;
                                continue;
                            }
                        }
                    }
                    Touch::Take => continue,
                    Touch::Ignore => {}
                }
            }
            kept.push(a);
        }
        drop(scene);
        // `AbstractArrow.onHitEntity`: the damage (speed times base, the
        // crit's bonus), then the arrow spent or turned back
        for (mut a, who) in hits {
            let hurt = if let horizon_motion_core::mobs::Who::Mob(id) = who
                && id >= crate::dragon::PART_WHO
            {
                // `AbstractArrow.onHitEntity` on a dragon part
                let mut st = a.arrow.take();
                let amount = match st.as_mut() {
                    Some(s) => a.arrow_damage(&mut s.random),
                    None => a.arrow_damage(&mut player.world.random),
                } + a.bonus.damage;
                a.arrow = st;
                self.dragon.as_mut().is_some_and(|f| f.hit((id - crate::dragon::PART_WHO) as usize, amount, true) == crate::dragon::Hurt::Landed)
            } else {
                self.mobs.as_mut().is_some_and(|m| m.arrow_hit(&mut a, who, player, creative))
            };
            let outcome = if hurt { horizon_motion_core::arrows::EntityHit::Hurt } else { horizon_motion_core::arrows::EntityHit::Refused };
            let dry = |_: horizon_core::position::BlockPos| false;
            let Some(drops) = self.drops.as_ref() else { continue };
            let scene = player.arrow_scene(&drops.facts, &dry);
            if horizon_motion_core::arrows::finish_entity_hit(&mut a, &scene, outcome) {
                self.arrows.push(a);
            }
        }
        self.arrows.extend(kept);
    }

    /// The mobs' thrown projectiles (`ThrownItemRenderer`: the item facing
    /// the camera, the ground display's half a block times the projectile's
    /// scale), `partial` into the tick.
    pub fn draw_thrown(&mut self, r: &mut crate::raster::Raster, cam: &crate::raster::Camera, gui: &mut crate::gui::Gui, partial: f64) {
        // free firework rockets (`FireworkEntityRenderer`: the item, facing the camera)
        if self.rockets.iter().any(|r| !r.attached)
            && let Some(name) = crate::hud::stack_icon(gui, &horizon_motion_core::items::ItemStack::new("minecraft:firework_rocket", 1))
        {
            let icon = self.thrown_icons.entry(name.clone()).or_insert_with(|| gui.sprite_pixels(&name));
            if let Some((w, h, px)) = icon {
                for rk in self.rockets.iter().filter(|r| !r.attached) {
                    let at = rk.previous.lerp(rk.position, partial);
                    r.billboard(cam, [at.x, at.y + 0.125, at.z], 0.5, px, *w, *h);
                }
            }
        }
        // Eyes of Ender (`ThrownItemRenderer` of the eye's item)
        if !self.eyes.is_empty()
            && let Some(name) = crate::hud::stack_icon(gui, &horizon_motion_core::items::ItemStack::new("minecraft:ender_eye", 1))
        {
            let icon = self.thrown_icons.entry(name.clone()).or_insert_with(|| gui.sprite_pixels(&name));
            if let Some((w, h, px)) = icon {
                for e in &self.eyes {
                    let at = e.previous.lerp(e.position, partial);
                    r.billboard(cam, [at.x, at.y, at.z], 0.5, px, *w, *h);
                }
            }
        }
        let Some(m) = self.mobs.as_ref() else { return };
        for p in &m.projectiles {
            let stack = match (p.drawn_item(), p.item_sprite()) {
                (Some(s), _) => s,
                (None, Some(sprite)) if sprite.starts_with("item/") => horizon_motion_core::items::ItemStack::new(&format!("minecraft:{}", &sprite[5..]), 1),
                _ => continue,
            };
            let Some(name) = crate::hud::stack_icon(gui, &stack) else { continue };
            let icon = self.thrown_icons.entry(name.clone()).or_insert_with(|| gui.sprite_pixels(&name));
            let Some((w, h, px)) = icon else { continue };
            let at = p.previous.lerp(p.position, partial);
            r.billboard(cam, [at.x, at.y, at.z], 0.5 * f64::from(p.sprite_scale()), px, *w, *h);
        }
    }

    /// The arrows (`ArrowRenderer`: `ArrowModel` turned to the flight, its
    /// root rolled while it shakes), `partial` into the tick.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_arrows(&self, player: &Player, hand: &mut crate::hand::FirstPerson, r: &mut crate::raster::Raster, cam: &crate::raster::Camera, gui: &mut crate::gui::Gui, partial: f64) {
        let eye = player.eye();
        for a in &self.arrows {
            let l = |p: f64, q: f64| p + (q - p) * partial;
            let at = [l(a.previous.x, a.position.x), l(a.previous.y, a.position.y), l(a.previous.z, a.position.z)];
            let shake = a.arrow.as_ref().map_or(0.0, |s| s.shake as f32 - partial as f32);
            let roll = if shake > 0.0 { -(shake * 3.0).sin() * shake * std::f32::consts::PI / 180.0 } else { 0.0 };
            let m = glam::Mat4::from_rotation_y((a.yaw - 90.0).to_radians())
                * glam::Mat4::from_rotation_z(a.pitch.to_radians())
                * glam::Mat4::from_rotation_x(roll);
            // the light where it is; stuck, its point is inside the block: the
            // brightest cell around
            let c = at.map(|v| v.floor() as i32);
            let light = [[0, 0, 0], [1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]]
                .iter()
                .map(|d| player.world.light(c[0] + d[0], c[1] + d[1], c[2] + d[2]))
                .max_by_key(|l| (l >> 4).max(l & 15))
                .unwrap_or(0);
            hand.draw_entity("entity:arrow", r, cam, gui, m, at, light, eye);
        }
    }

    /// `Player.die` (the port's parts): `Inventory.dropAll` (the slots, the
    /// armour feet first, the off hand; curse of vanishing gone), the
    /// experience's reward as orbs (`getBaseExperienceReward`: 7 a level, at
    /// most 100), the fishing line and the use let go. The score
    /// (`experience.total`) is returned for the death screen.
    pub fn died(&mut self, player: &Player) -> i32 {
        let m = &player.motion;
        let feet = [m.position.x, m.position.y, m.position.z];
        // `Player.drop`: from the eyes less 0.3
        let at = [feet[0], feet[1] + f64::from(m.dimensions.eye_height) - 0.3, feet[2]];
        // `ServerPlayer.die`: deaths, killed by, the time since death
        self.stats.custom("deaths", 1);
        self.stats.reset("time_since_death");
        self.stats.reset("time_since_rest");
        if let Some((_, _, Some(by))) = &player.last_hit {
            self.stats.add("killed_by", by, 1);
            let killer = crate::advance::entity_view(by, feet);
            self.adv_with(player, |a, w, me| a.killed("minecraft:entity_killed_player", me, &killer, w));
        }
        let keep = self.rules.bool("keep_inventory");
        let mut stacks: Vec<Stack> = Vec::new();
        if !keep {
            stacks.extend(self.inv.slots.iter_mut().filter_map(Option::take));
            stacks.extend(self.inv.armor.iter_mut().rev().filter_map(Option::take));
            stacks.extend(self.inv.offhand.take());
        }
        if let Some(d) = self.drops.as_mut() {
            for s in stacks {
                let stack = self.db.stack(s);
                if stack.enchantment_level("minecraft:vanishing_curse") == 0 {
                    d.drop_on_death(stack, at);
                }
            }
        }
        let score = self.xp.experience.total;
        // `LivingEntity.dropExperience`: not with keep_inventory (the levels stay)
        if !keep {
            let reward = self.xp.experience.level.wrapping_mul(7).clamp(0, 100) as u32;
            self.xp.award(feet, reward);
        }
        self.fishing.hook = None;
        self.potions.using = None;
        score
    }

    /// `ServerPlayer.restoreFrom` without keep-inventory: no experience, no
    /// effects; the worn set is read again for the new player.
    pub fn respawned(&mut self, player: &mut Player) {
        self.stats.moved_away();
        // `ServerPlayer.restoreFrom`: keep_inventory keeps the experience
        if !self.rules.bool("keep_inventory") {
            self.xp.experience = Default::default();
        }
        self.potions.load(player, &[]);
        self.worn_seen = [None; 5];
        self.worn_applied.clear();
        self.glide_ticks = 0;
        self.throw_cooldown = 0;
        self.target = None;
    }

    /// The creative hotbar a new world starts with.
    pub fn creative_hotbar(&mut self) {
        let names = [
            "minecraft:grass_block",
            "minecraft:dirt",
            "minecraft:stone",
            "minecraft:cobblestone",
            "minecraft:oak_planks",
            "minecraft:oak_log",
            "minecraft:glass",
            "minecraft:torch",
            "minecraft:oak_door",
        ];
        for (slot, name) in self.inv.slots.iter_mut().zip(names) {
            *slot = self.db.item(name).map(|item| Stack::new(item, 1));
        }
    }

    /// The block under the crosshair, from the eyes at `eye`.
    pub fn aim(&mut self, player: &Player, eye: [f64; 3], creative: bool) {
        let reach = if creative { REACH_CREATIVE } else { REACH };
        let found = crate::blocks::target(&player.world, &mut self.models, eye, player.look(), reach);
        self.target = found.map(|(block, before, _)| (block, before));
        if let Some((_, _, hit)) = found {
            self.hit = hit;
        }
    }

    /// The block's name without its properties (the loot and tool tables' key).
    fn block_name(player: &Player, state: u32) -> String {
        player.state_name(state)
    }

    /// One tick of the break and place keys (`held` now, `pressed` this tick)
    /// and of the block simulation.
    pub fn tick(&mut self, player: &mut Player, meshes: &mut Vec<SectionMesh>, held: u32, pressed: u32, creative: bool) -> Result<(), Error> {
        self.cooldown = self.cooldown.saturating_sub(1);
        self.creative = creative;
        self.tick_worn(player);
        self.throw_cooldown = self.throw_cooldown.saturating_sub(1);
        self.attack_ticks = self.attack_ticks.saturating_add(1);
        // `Minecraft.startAttack`: a mob under the crosshair nearer than the
        // block takes the hit (`entity_interaction_range`: 3, creative 5)
        let (mut held, mut pressed) = (held, pressed);
        if pressed & keys::BREAK != 0 {
            let reach = if creative { 5.0 } else { 3.0 };
            let block = self.target.map(|_| {
                let e = player.eye();
                ((self.hit[0] - e[0]).powi(2) + (self.hit[1] - e[1]).powi(2) + (self.hit[2] - e[2]).powi(2)).sqrt()
            });
            let (eye, look) = (player.eye(), player.look());
            let picked = self.mobs.as_ref().and_then(|m| m.picked(eye, look, reach)).filter(|&(_, t)| block.is_none_or(|b| t < b));
            // an armor stand nearer than the block and the mob (`attack_armor_stand`)
            let stand = self.mobs.as_ref().and_then(|m| m.stands.picked(eye, look, reach)).filter(|&(_, t, _)| block.is_none_or(|b| t < b) && picked.is_none_or(|(_, m)| t < m));
            // a cart or crystal nearer than all of them (`attack_cart`, `EndCrystal.hurtServer`)
            let cart = self.mobs.as_ref().and_then(|m| m.carts.picked(eye, look, reach)).filter(|&(_, t)| block.is_none_or(|b| t < b) && picked.is_none_or(|(_, m)| t < m) && stand.is_none_or(|(_, s, _)| t < s));
            // a painting nearer than all of them (`Painting.hurtServer`: it breaks)
            let painting = self.paintings.picked(eye, look, reach).filter(|&(_, t)| block.is_none_or(|b| t < b) && picked.is_none_or(|(_, m)| t < m) && stand.is_none_or(|(_, s, _)| t < s));
            // a cushion (`Cushion.hurtServer`: killed, its colour dropped)
            let cushion = self.cushions.picked(eye, look, reach).filter(|&(_, t)| block.is_none_or(|b| t < b) && picked.is_none_or(|(_, m)| t < m));
            // a part of the ender dragon (`EnderDragonPart.hurtServer`)
            let dragon_part = self.dragon.as_ref().and_then(|f| f.picked(eye, look, reach)).filter(|&(_, t)| block.is_none_or(|b| t < b) && picked.is_none_or(|(_, m)| t < m));
            if let Some((part, _)) = dragon_part {
                self.attack_dragon(player, part);
                self.attack_ticks = 0;
                held &= !keys::BREAK;
                pressed &= !keys::BREAK;
                self.breaking = None;
            } else if let Some((i, _)) = cushion.filter(|_| painting.is_none()) {
                let (item, at) = self.cushions.remove(i, player);
                if !creative && let Some(d) = self.drops.as_mut() {
                    d.spawn(horizon_motion_core::items::ItemStack::new(&item, 1), at, [0.0, 0.0, 0.0]);
                }
                self.attack_ticks = 0;
                held &= !keys::BREAK;
                pressed &= !keys::BREAK;
                self.breaking = None;
            } else if let Some((i, _)) = painting {
                let at = self.paintings.remove(i);
                if !creative && let Some(d) = self.drops.as_mut() {
                    d.spawn(horizon_motion_core::items::ItemStack::new("minecraft:painting", 1), at, [0.0, 0.0, 0.0]);
                }
                self.attack_ticks = 0;
                held &= !keys::BREAK;
                pressed &= !keys::BREAK;
                self.breaking = None;
            } else if let Some((what, _)) = cart {
                let held_stack = self.inv.selected().map(|s| self.db.stack(s));
                let fire = held_stack.as_ref().is_some_and(|h| h.enchantments().iter().any(|(e, _)| &**e == "minecraft:fire_aspect"));
                let ticks = self.attack_ticks;
                let fx = self.mobs.as_mut().map(|m| match what {
                    crate::carts::Picked::Cart(i) => {
                        // Player.attack's damage, scaled by the attack strength
                        let (damage, speed) = m.weapon(held_stack.as_ref().map(|h| &*h.item));
                        let delay = horizon_motion_core::attack_strength::delay(speed);
                        let scale = ((ticks as f32 + 0.5) / delay).clamp(0.0, 1.0);
                        m.carts.hurt_cart(i, damage * (0.2 + scale * scale * 0.8), creative, fire)
                    }
                    crate::carts::Picked::Crystal(i) => m.carts.hit_crystal(i),
                });
                self.cart_fx.extend(fx.unwrap_or_default());
                self.attack_ticks = 0;
                held &= !keys::BREAK;
                pressed &= !keys::BREAK;
                self.breaking = None;
            } else if let Some((i, _, _)) = stand {
                let broken = self.mobs.as_mut().and_then(|m| m.stands.punch(i, creative));
                if let Some((drops, at)) = broken {
                    for s in drops {
                        if let Some(d) = self.drops.as_mut() {
                            d.spawn(s, at, [0.0, 0.2, 0.0]);
                        }
                    }
                }
                self.attack_ticks = 0;
                held &= !keys::BREAK;
                pressed &= !keys::BREAK;
                self.breaking = None;
            } else if let Some((i, _)) = picked {
                let ticks = self.attack_ticks;
                self.with_mobs(player, |m, env| m.attack(i, env, ticks));
                self.attack_ticks = 0;
                held &= !keys::BREAK;
                pressed &= !keys::BREAK;
                self.breaking = None;
            }
        }
        let (mut changed, mut events) = (Vec::new(), Vec::new());
        // `Minecraft.startUseItem`: a mob under the crosshair nearer than the
        // block is used first (`interact_mob`); when it takes the click,
        // nothing else uses it
        if pressed & keys::PLACE != 0 && self.mobs.is_some() {
            let reach = if creative { 5.0 } else { 3.0 };
            let block = self.target.map(|_| {
                let e = player.eye();
                ((self.hit[0] - e[0]).powi(2) + (self.hit[1] - e[1]).powi(2) + (self.hit[2] - e[2]).powi(2)).sqrt()
            });
            let (eye, look) = (player.eye(), player.look());
            let picked = self.mobs.as_ref().and_then(|m| m.picked(eye, look, reach)).filter(|&(_, t)| block.is_none_or(|b| t < b));
            // an armor stand nearer than the block and the mob (`interact_armor_stand`)
            let stand = self.mobs.as_ref().and_then(|m| m.stands.picked(eye, look, reach)).filter(|&(_, t, _)| block.is_none_or(|b| t < b) && picked.is_none_or(|(_, m)| t < m));
            // a cart nearer than all of them (`interact_cart`)
            let cart = self.mobs.as_ref().and_then(|m| m.carts.picked(eye, look, reach)).filter(|&(_, t)| block.is_none_or(|b| t < b) && picked.is_none_or(|(_, m)| t < m) && stand.is_none_or(|(_, s, _)| t < s));
            // a cushion nearer than the block and the mob: sit (`Cushion.interact`, not sneaking)
            let cushion = self.cushions.picked(eye, look, reach).filter(|&(_, t)| block.is_none_or(|b| t < b) && picked.is_none_or(|(_, m)| t < m));
            if let Some((i, _)) = cushion.filter(|_| held & keys::SINK == 0 && !self.riding_cart()) {
                if self.cushions.sit(i) {
                    pressed &= !keys::PLACE;
                    held &= !keys::PLACE;
                    self.cooldown = 4;
                }
            } else if let Some((crate::carts::Picked::Cart(i), _)) = cart {
                let item = self.inv.selected().map(|s| self.db.items[s.item as usize].id.clone());
                let feet = player.motion.position;
                let sneaking = held & keys::SINK != 0;
                if let Some((done, consume)) = self.mobs.as_mut().map(|m| m.carts.interact(i, item.as_deref(), feet, sneaking))
                    && done
                {
                    if consume && !creative {
                        self.inv.use_selected(1);
                    }
                    pressed &= !keys::PLACE;
                    held &= !keys::PLACE;
                    self.cooldown = 4;
                }
            } else if let Some((i, _, point)) = stand {
                let sel = self.inv.selected;
                let held_stack = self.inv.slots[sel].map(|s| self.db.stack(s));
                let slot = held_stack.as_ref().and_then(|h| self.mobs.as_ref().and_then(|m| m.uses.equip.get(&*h.item).cloned()));
                let not_tag = held_stack.as_ref().is_none_or(|h| &*h.item != "minecraft:name_tag");
                if not_tag && let Some(after) = self.mobs.as_mut().and_then(|m| m.stands.interact(i, point, held_stack, slot.as_deref(), creative)) {
                    self.inv.slots[sel] = after.and_then(|s| self.db.from_stack(&s));
                    pressed &= !keys::PLACE;
                    held &= !keys::PLACE;
                    self.cooldown = 4;
                }
            }
        }
        // a minecart on a rail (`MinecartItem.useOn`), an end crystal on
        // obsidian or bedrock (`EndCrystalItem.useOn`)
        if pressed & keys::PLACE != 0
            && let Some((block, _)) = self.target
            && let Some(id) = self.inv.selected().map(|s| self.db.items[s.item as usize].id.clone())
            && (crate::carts::CartKind::from_id(&id).is_some() || id == "minecraft:end_crystal")
            && let Some(d) = self.drops.as_ref()
            && let Some(m) = self.mobs.as_mut()
        {
            let w = crate::carts::CartWorld { world: &player.world, registry: player.registry(), facts: &d.facts, collisions: player.collisions() };
            let placed = if id == "minecraft:end_crystal" {
                let (lo, hi) = player.bounds();
                let mut others = vec![horizon_core::geometry::Aabb::new(horizon_core::geometry::Vec3::new(lo[0], lo[1], lo[2]), horizon_core::geometry::Vec3::new(hi[0], hi[1], hi[2]))];
                others.extend(m.list.iter().map(|x| x.bounds()));
                m.carts.place_crystal(&w, block, &others)
            } else {
                m.carts.place_cart(&w, block, &id)
            };
            if placed {
                if !creative {
                    self.inv.use_selected(1);
                }
                pressed &= !keys::PLACE;
                held &= !keys::PLACE;
                self.cooldown = 4;
            }
        }
        // a cushion on the top of the block aimed at (`CushionItem.useOn`)
        if pressed & keys::PLACE != 0 && self.cooldown == 0
            && let Some((b, f)) = self.target
            && f[1] == b[1] + 1
            && let Some(colour) = self.inv.selected().and_then(|s| crate::cushions::colour_of(&self.db.items[s.item as usize].id))
        {
            let models = &self.models;
            let solid = |s: u32| models.flags(s) & crate::blocks::OCCLUDES != 0;
            let air = self.air;
            let ground = |s: u32| s != air && !matches!(player.state_name(s).as_str(), "minecraft:water" | "minecraft:lava" | "minecraft:cave_air" | "minecraft:void_air");
            let name = player.state_name(player.world.block(b[0], b[1], b[2]).0);
            let replaceable = matches!(name.as_str(), "minecraft:short_grass" | "minecraft:tall_grass" | "minecraft:fern" | "minecraft:large_fern" | "minecraft:dead_bush" | "minecraft:snow");
            let hit = crate::level::hit_point(player.eye(), player.look(), b, f);
            if self.cushions.place(b, hit.y, replaceable, player.motion.yaw, colour, player, &solid, &ground) {
                if !creative {
                    self.inv.use_selected(1);
                }
                pressed &= !keys::PLACE;
                held &= !keys::PLACE;
                self.cooldown = 4;
            }
        }
        // a painting on the wall aimed at (`HangingEntityItem.useOn`)
        if pressed & keys::PLACE != 0 && self.cooldown == 0
            && let Some((b, f)) = self.target
            && self.inv.selected().is_some_and(|s| &*self.db.items[s.item as usize].id == "minecraft:painting")
        {
            let models = &self.models;
            let solid = |s: u32| models.flags(s) & crate::blocks::OCCLUDES != 0;
            let clear = |s: u32| models.flags(s) & crate::blocks::OCCLUDES == 0;
            if self.paintings.place(b, [f[0] - b[0], f[1] - b[1], f[2] - b[2]], player, &solid, &clear) {
                if !creative {
                    self.inv.use_selected(1);
                }
                pressed &= !keys::PLACE;
                held &= !keys::PLACE;
                self.cooldown = 4;
            }
        }
        // an Eye of Ender: into an End portal frame, else thrown (`EnderEyeItem`)
        if pressed & keys::PLACE != 0 && self.cooldown == 0
            && self.inv.selected().is_some_and(|s| &*self.db.items[s.item as usize].id == "minecraft:ender_eye")
            && self.use_ender_eye(player, creative, &mut changed, &mut events)
        {
            pressed &= !keys::PLACE;
            held &= !keys::PLACE;
            self.cooldown = 4;
        }
        // a firework rocket: a boost while gliding, else launched from the block
        // aimed at (`FireworkRocketItem.use` / `useOn`)
        if pressed & keys::PLACE != 0 && self.cooldown == 0
            && let Some(s) = self.inv.selected()
            && &*self.db.items[s.item as usize].id == "minecraft:firework_rocket"
        {
            let stack = self.db.stack(s);
            let (flight, stars) = stack.data().and_then(|d| d.fireworks.clone()).map_or((1, 0), |(f, e)| (f, e.len()));
            let gliding = player.motion.fall_flying;
            let at = if gliding {
                Some(player.motion.position)
            } else {
                self.target.map(|(b, f)| {
                    let n = [f[0] - b[0], f[1] - b[1], f[2] - b[2]];
                    horizon_core::geometry::Vec3::new(
                        f64::from(b[0] + f[0]) / 2.0 + 0.5 + f64::from(n[0]) * 0.15,
                        f64::from(b[1] + f[1]) / 2.0 + 0.5 + f64::from(n[1]) * 0.15 - if n[1] == 1 { 0.5 } else { 0.0 },
                        f64::from(b[2] + f[2]) / 2.0 + 0.5 + f64::from(n[2]) * 0.15,
                    )
                })
            };
            if let Some(at) = at {
                use horizon_core::random::RandomSource;
                let r = &mut player.world.random;
                let mut tri_r = r.clone();
                let rocket = crate::rockets::Rocket::new(at, flight, stars, gliding, &mut |n| r.next_int_bound(n).unwrap_or(0), &mut || (tri_r.next_double() - tri_r.next_double()) * 0.002297);
                self.rockets.push(rocket);
                if !creative {
                    self.inv.use_selected(1);
                }
                pressed &= !keys::PLACE;
                held &= !keys::PLACE;
                self.cooldown = 4;
            }
        }
        // snowballs, eggs, ender pearls thrown (`SnowballItem`, `EggItem`,
        // `EnderpearlItem.use`: `shootFromRotation` at 1.5 from just below the
        // eyes, the pearl a second's cooldown)
        if pressed & keys::PLACE != 0 && self.cooldown == 0 && self.throw_cooldown == 0
            && let Some(id) = self.inv.selected().map(|s| self.db.items[s.item as usize].id.clone())
        {
            use horizon_motion_core::projectiles::{Projectile, ProjectileKind};
            let kind = match id.as_str() {
                "minecraft:snowball" => Some(ProjectileKind::Snowball),
                "minecraft:egg" | "minecraft:blue_egg" | "minecraft:brown_egg" => Some(ProjectileKind::Egg),
                "minecraft:ender_pearl" => Some(ProjectileKind::EnderPearl),
                _ => None,
            };
            if let Some(kind) = kind
                && let Some(m) = self.mobs.as_mut()
            {
                let pearl = matches!(kind, ProjectileKind::EnderPearl);
                let e = player.eye();
                let mut proj = Projectile::new(kind, horizon_core::geometry::Vec3::new(e[0], e[1] - 0.1, e[2]), Some(horizon_motion_core::mobs::Who::Player));
                let (pitch, yaw, v, ground) = (player.motion.pitch, player.motion.yaw, player.motion.velocity, player.motion.ground.on_ground);
                proj.shoot_from_rotation(&mut player.world.random, pitch, yaw, 0.0, 1.5, 1.0, v, ground);
                m.projectiles.push(proj);
                if !creative {
                    self.inv.use_selected(1);
                }
                if pearl {
                    self.throw_cooldown = 20;
                }
                pressed &= !keys::PLACE;
                held &= !keys::PLACE;
                self.cooldown = 4;
            }
        }
        // armour, an elytra, a turtle shell: put on (`Equippable`'s use)
        if pressed & keys::PLACE != 0 && self.cooldown == 0 && self.equip_held() {
            pressed &= !keys::PLACE;
            held &= !keys::PLACE;
            self.cooldown = 4;
        }
        // the armor stand item on a block (`place_armor_stand`)
        if pressed & keys::PLACE != 0
            && let Some((block, before)) = self.target
            && self.inv.selected().is_some_and(|s| self.db.items[s.item as usize].id == "minecraft:armor_stand")
            && let Some(d) = self.drops.as_ref()
            && let Some(m) = self.mobs.as_mut()
        {
            if before[1] != block[1] - 1 || before[0] != block[0] || before[2] != block[2] {
                let clicked = player.world.block(block[0], block[1], block[2]);
                let at = if d.facts.get(clicked).replaceable { block } else { before };
                let mut scene = horizon_render_core::collisions::SceneCollisions { world: &player.world, binding: player.collisions(), subject: None };
                if m.stands.place(at, player.motion.yaw, &mut scene) && !creative {
                    self.inv.use_selected(1);
                }
            }
            pressed &= !keys::PLACE;
            held &= !keys::PLACE;
            self.cooldown = 4;
        }
        if pressed & keys::PLACE != 0 && self.mobs.is_some() {
            let reach = if creative { 5.0 } else { 3.0 };
            let block = self.target.map(|_| {
                let e = player.eye();
                ((self.hit[0] - e[0]).powi(2) + (self.hit[1] - e[1]).powi(2) + (self.hit[2] - e[2]).powi(2)).sqrt()
            });
            let (eye, look) = (player.eye(), player.look());
            let picked = self.mobs.as_ref().and_then(|m| m.picked(eye, look, reach)).filter(|&(_, t)| block.is_none_or(|b| t < b));
            if let Some((i, _)) = picked {
                let item = self.inv.selected().map(|s| self.db.items[s.item as usize].id.clone()).unwrap_or_default();
                let sneaking = held & keys::SINK != 0;
                // `Villager.mobInteract` / `WanderingTrader.mobInteract`: the trading
                // screen (a spawn egg, a name tag go to the mob's own use)
                let trader = self.mobs.as_ref().and_then(|m| m.list.get(i)).filter(|m| {
                    use horizon_motion_core::mobs::Species;
                    matches!(m.species(), Species::Villager | Species::WanderingTrader) && m.alive() && item != "minecraft:villager_spawn_egg" && item != "minecraft:name_tag"
                });
                if let Some(m) = trader {
                    self.trade_request = Some(m.id);
                    pressed &= !keys::PLACE;
                    held &= !keys::PLACE;
                    self.cooldown = 4;
                }
            }
            if self.trade_request.is_none() && let Some((i, _)) = picked {
                let item = self.inv.selected().map(|s| self.db.items[s.item as usize].id.clone()).unwrap_or_default();
                let sneaking = held & keys::SINK != 0;
                if let Some((used, out)) = self.with_mobs(player, |m, env| {
                    let mut out = crate::mobs::Outcome::default();
                    let used = m.interact(i, &item, env, &mut out, sneaking);
                    (used, out)
                }) && used.handled
                {
                    self.apply_mobs(player, out, creative, &mut changed, &mut events);
                    // ItemUtils.createFilledResult, or one of the stack used
                    match used.give {
                        Some(g) => self.filled_result(g, creative),
                        None if used.consume && !creative => self.inv.use_selected(1),
                        None => {}
                    }
                    if used.wear && !creative {
                        self.wear_selected(1);
                    }
                    pressed &= !keys::PLACE;
                    held &= !keys::PLACE;
                    self.cooldown = 4;
                }
            }
        }
        if let Some(level) = &mut self.level {
            let chunks: Vec<(i32, i32)> = self.simulated.iter().copied().collect();
            level.tick(&mut player.world, &chunks, &mut changed, &mut events);
        }
        // the bow: drawn while the use key is held (`startUsingItem`), shot
        // when it is let go (`releaseUsingItem`); another item stops it
        if !self.holds_bow() {
            self.drawing = None;
        }
        if let Some(t) = self.drawing {
            if held & keys::PLACE != 0 && t < BOW_USE {
                self.drawing = Some(t + 1);
            } else {
                self.drawing = None;
                self.release_bow(player, t, creative);
            }
        } else if pressed & keys::PLACE != 0 && self.holds_bow() && (creative || self.arrow_slot().is_some()) {
            self.drawing = Some(0);
        }
        // potions: drinking while the use key is held, thrown or a bottle
        // filled when it is pressed (`PotionItem`, `ThrowablePotionItem`,
        // `BottleItem`)
        let mut pressed = pressed;
        let mut held = held;
        if self.potion_use(player, held, pressed, creative) {
            pressed &= !keys::PLACE;
            held &= !keys::PLACE;
        }
        // a fishing rod: the use key casts or reels in (`FishingRodItem.use`)
        if pressed & keys::PLACE != 0 && self.holds_rod() {
            self.use_rod(player, creative);
            pressed &= !keys::PLACE;
        }
        let held = if self.drawing.is_some() || self.holds_rod() { held & !keys::PLACE } else { held };
        let pressed = if self.drawing.is_some() { pressed & !keys::PLACE } else { pressed };
        if let Some((block, before)) = self.target {
            self.keys(player, meshes, held, pressed, creative, block, before, &mut changed, &mut events)?;
        } else {
            self.breaking = None;
            // nothing aimed at: the held item's own use (a bucket has its own ray)
            if pressed & keys::PLACE != 0 && self.use_bucket(player, creative, held & keys::SINK != 0, &mut changed, &mut events) {
                self.cooldown = 4;
            }
        }
        // the entities after the blocks: primed TNT, whose fuse ending explodes
        let mut i = 0;
        while i < self.tnt.len() {
            if self.tnt[i].tick(player) {
                let centre = self.tnt.remove(i).centre();
                self.explode(player, centre, crate::tnt::POWER, creative, &mut changed, &mut events);
            } else {
                i += 1;
            }
        }
        // falling blocks: one move each, landing in their own tick
        self.tick_falling(player, creative, &mut changed, &mut events);
        // firework rockets: boost or fly, then burst (`FireworkRocketEntity.explode`:
        // 5 + 2 a star to the one it boosted, to those within 5 blocks by distance)
        let mut i = 0;
        while i < self.rockets.len() {
            match self.rockets[i].tick(player) {
                crate::rockets::RocketStep::Flying => i += 1,
                crate::rockets::RocketStep::Burst { at, attached, stars } => {
                    self.rockets.remove(i);
                    if stars > 0 && !creative && !player.motion.spectator {
                        let damage = 5.0 + 2.0 * stars as f32;
                        let p = player.motion.position;
                        let d = ((p.x - at.x).powi(2) + (p.y - at.y).powi(2) + (p.z - at.z).powi(2)).sqrt();
                        let amount = if attached { damage } else if d <= 5.0 { damage * ((5.0 - d) / 5.0).sqrt() as f32 } else { 0.0 };
                        if amount > 0.0 {
                            let _ = player.hurt_caused_by("minecraft:fireworks", amount, false, 0);
                        }
                    }
                }
            }
        }
        // the furnaces cook
        self.tick_storage(player, meshes);
        // the spawners near the player make their mobs
        self.tick_spawners(player);
        // the cushion sat on holds the player (sneak gets up), and cushions
        // without support break (every 100 ticks)
        if self.cushions.seated.is_some() {
            self.cushions.ride(player, held & keys::SINK != 0);
        }
        {
            let models = &self.models;
            let solid = |s: u32| models.flags(s) & crate::blocks::OCCLUDES != 0;
            let air = self.air;
            let reg = player.registry();
            let names = |s: u32| reg.state(horizon_world::registry::BlockStateId(s)).map_or(String::new(), |st| st.name.as_str().to_string());
            let ground = |s: u32| s != air && !matches!(names(s).as_str(), "minecraft:water" | "minecraft:lava" | "minecraft:cave_air" | "minecraft:void_air");
            let fire = |s: u32| matches!(names(s).as_str(), "minecraft:fire" | "minecraft:soul_fire");
            let dropped = self.cushions.tick(player, &solid, &ground, &fire);
            for (item, at) in dropped {
                if let Some(d) = self.drops.as_mut() {
                    d.spawn(horizon_motion_core::items::ItemStack::new(&item, 1), at, [0.0, 0.0, 0.0]);
                }
            }
        }
        // paintings whose wall went fall off (every 100 ticks)
        {
            let models = &self.models;
            let solid = |s: u32| models.flags(s) & crate::blocks::OCCLUDES != 0;
            let clear = |s: u32| models.flags(s) & crate::blocks::OCCLUDES == 0;
            for at in self.paintings.tick(player, &solid, &clear) {
                if let Some(d) = self.drops.as_mut() {
                    d.spawn(horizon_motion_core::items::ItemStack::new("minecraft:painting", 1), at, [0.0, 0.0, 0.0]);
                }
            }
        }
        // Eyes of Ender: fly, then drop or shatter (`EyeOfEnder.tick`)
        let mut i = 0;
        while i < self.eyes.len() {
            match self.eyes[i].tick() {
                crate::ender::EyeStep::Flying => i += 1,
                crate::ender::EyeStep::Dropped(at) => {
                    self.eyes.remove(i);
                    if let Some(d) = self.drops.as_mut() {
                        let stack = horizon_motion_core::items::ItemStack::new("minecraft:ender_eye", 1);
                        d.spawn(stack, at, [0.0, 0.2, 0.0]);
                    }
                }
                crate::ender::EyeStep::Shattered(at) => {
                    self.eyes.remove(i);
                    // LevelEventHandler 2003: the eye's crumbs
                    if let Some(p) = self.particles.as_mut()
                        && let Some(state) = player.default_state("minecraft:ender_eye").or(player.default_state("minecraft:end_portal_frame"))
                    {
                        p.destroy(&mut self.models, player, at.map(|v| v.floor() as i32), state);
                    }
                }
            }
        }
        // nether portals: `NetherPortalBlock.entityInside` for the blocks the
        // player's box is in, then `Entity.handlePortal` (80 ticks in one,
        // 1 in creative: `playersNetherPortalDefaultDelay`/`CreativeDelay`;
        // the player's `getDimensionChangingDelay` is 10)
        {
            let (lo, hi) = player.bounds();
            let e = 1.0e-7;
            let registry = player.registry();
            'cells: for x in (lo[0] + e).floor() as i32..=(hi[0] - e).floor() as i32 {
                for y in (lo[1] + e).floor() as i32..=(hi[1] - e).floor() as i32 {
                    for z in (lo[2] + e).floor() as i32..=(hi[2] - e).floor() as i32 {
                        let st = player.world.block(x, y, z);
                        if registry.state(st).is_some_and(|s| &*s.name == "minecraft:nether_portal") {
                            self.portal.set_inside(horizon_core::position::BlockPos::new(x, y, z), 10);
                            break 'cells;
                        }
                        // `EndPortalBlock.entityInside`: its shape (the lower 3/4)
                        // touched, the player goes, unless just arrived
                        if registry.state(st).is_some_and(|s| &*s.name == "minecraft:end_portal") && lo[1] < f64::from(y) + 0.75 && self.portal.cooldown == 0 && !self.riding() {
                            self.end_travel = true;
                            break 'cells;
                        }
                    }
                }
            }
            let transition = if creative { 1 } else { 80 };
            if let Some(entry) = self.portal.handle(!self.riding(), transition, 10) {
                self.travel = Some([entry.x, entry.y, entry.z]);
            }
        }
        // the dragon fight (dragon.rs)
        if self.dragon.is_some() {
            self.tick_dragon(player, meshes, creative);
        }
        // the End spikes' crystals of chunks just made (`EndSpikeFeature`: on
        // the bedrock, their bottom shown); the fight places them itself
        if self.dragon.as_ref().is_some_and(|f| f.crystals_placed) {
            self.end_crystals.clear();
        }
        if !self.end_crystals.is_empty()
            && let Some(m) = self.mobs.as_mut()
        {
            for at in std::mem::take(&mut self.end_crystals) {
                if !m.carts.crystals.iter().any(|c| (c.position.x - at[0]).abs() < 0.5 && (c.position.y - at[1]).abs() < 0.5 && (c.position.z - at[2]).abs() < 0.5) {
                    m.carts.crystals.push(crate::carts::Crystal { position: horizon_core::geometry::Vec3::new(at[0], at[1], at[2]), show_bottom: true, time: 0 });
                }
            }
        }
        // the minecarts (`tick_carts`, the ridden one `tick_cart_riding`) and
        // the end crystals
        if let (Some(m), Some(d)) = (self.mobs.as_mut(), self.drops.as_ref())
            && (!m.carts.list.is_empty() || !m.carts.crystals.is_empty())
        {
            let w = crate::carts::CartWorld { world: &player.world, registry: player.registry(), facts: &d.facts, collisions: player.collisions() };
            if m.carts.riding.is_some() && pressed & keys::SINK != 0 {
                if let Some(at) = m.carts.dismount(&w) {
                    self.cart_fx.push(crate::carts::Effect::Dismount(at));
                }
            }
            // ServerPlayer.getLastClientMoveIntent: (left, forward) turned by the yaw
            let left = f64::from(i8::from(held & keys::LEFT != 0) - i8::from(held & keys::RIGHT != 0));
            let forward = f64::from(i8::from(held & keys::FORWARD != 0) - i8::from(held & keys::BACK != 0));
            let len = left.hypot(forward);
            let (left, forward) = if len > 1.0 { (left / len, forward / len) } else { (left, forward) };
            let r = player.motion.yaw.to_radians();
            let (s, co) = (f64::from(r.sin()), f64::from(r.cos()));
            let intent = [left * co - forward * s, forward * co + left * s];
            let (lo, hi) = player.bounds();
            let bounds = horizon_core::geometry::Aabb::new(horizon_core::geometry::Vec3::new(lo[0], lo[1], lo[2]), horizon_core::geometry::Vec3::new(hi[0], hi[1], hi[2]));
            let (fx, seat) = m.carts.tick(&w, player.motion.position, bounds, intent);
            self.cart_fx.extend(fx);
            if let Some(seat) = seat {
                let p = &mut player.motion;
                p.position = seat;
                p.velocity = horizon_core::geometry::Vec3::ZERO;
                p.fall_distance = 0.0;
            }
        }
        self.run_cart_fx(player, creative, &mut changed, &mut events);
        // the mobs (`tick_creatures`), and what they did (phases 21-29 mark
        // the tick's parts in an out-of-memory report)
        crate::phase(21);
        // multiplayer: the server's entities, moved where it says (no AI here)
        if self.net_out.is_some() {
            if let Some(m) = self.mobs.as_mut() {
                m.puppet_tick();
            }
        } else if let Some(out) = self.with_mobs(player, |m, env| {
            let mut out = crate::mobs::Outcome::default();
            m.tick(env, &mut out);
            out
        }) {
            crate::phase(22);
            self.apply_mobs(player, out, creative, &mut changed, &mut events);
        }
        // piglins walk to dropped gold and take it (game/piglins.rs `piglin_pickups`)
        if let (Some(m), Some(d)) = (self.mobs.as_mut(), self.drops.as_mut())
            && m.list.iter().any(|x| x.species() == horizon_motion_core::mobs::Species::Piglin)
            && !d.items.is_empty()
        {
            let view: Vec<(std::sync::Arc<str>, [f64; 3], i32, u32)> = d.items.iter().map(|e| (e.stack.item.clone(), [e.position.x, e.position.y, e.position.z], e.pickup_delay as i32, e.stack.count)).collect();
            let mut taken = m.piglin_pickups(&view);
            taken.sort_by(|a, b| b.0.cmp(&a.0));
            for (j, n) in taken {
                let e = &mut d.items[j];
                e.stack.count = e.stack.count.saturating_sub(n);
                if e.stack.count == 0 {
                    d.items.remove(j);
                }
            }
        }
        crate::phase(23);
        self.apply(player, meshes, &changed, events);
        crate::phase(24);
        self.tick_arrows(player, creative);
        crate::phase(25);
        if let Some(d) = self.drops.as_ref() {
            self.xp.tick(player, &d.facts);
        }
        // the armor stands (`tick_armor_stands`): a burnt one drops its gear
        if let (Some(m), Some(d)) = (self.mobs.as_mut(), self.drops.as_mut()) {
            for (drops, at) in m.stands.tick(&player.world, &d.facts, player.registry(), player.collisions(), player.fluids()) {
                for s in drops {
                    d.spawn(s, at, [0.0, 0.2, 0.0]);
                }
            }
        }
        // the enchanting tables' books
        if let Some(h) = self.mobs.as_mut().and_then(|m| m.heads.as_mut()) {
            let p = player.motion.position;
            h.tick([p.x, p.y, p.z]);
        }
        let rod = self.holds_rod();
        crate::phase(26);
        self.fishing.tick(player, self.drops.as_ref(), self.particles.as_mut(), rod);
        self.potions.tick(player, self.drops.as_ref().map(|d| &d.facts), self.particles.as_mut(), creative);
        crate::phase(27);
        self.tick_particles(player, creative);
        crate::phase(28);
        if let Some(drops) = &mut self.drops {
            for (item, n) in drops.tick(player, &mut self.inv, &self.db) {
                self.stats.add("picked_up", &self.db.items[item as usize].id, n as i32);
            }
        }
        // the statistics: time, distances, kills, damage
        let feet = player.world.block(player.motion.position.x.floor() as i32, player.motion.position.y.floor() as i32, player.motion.position.z.floor() as i32);
        let in_water = player.state_name(feet.0) == "minecraft:water";
        self.stats.tick(player, self.riding_cart(), in_water);
        if player.damage_taken > 0.0 {
            self.stats.custom("damage_taken", (player.damage_taken * 10.0).round() as i32);
            player.damage_taken = 0.0;
        }
        let mut kills = Vec::new();
        if let Some(m) = self.mobs.as_mut() {
            for (id, at) in std::mem::take(&mut m.player_kills) {
                self.stats.add("killed", &id, 1);
                self.stats.custom("mob_kills", 1);
                kills.push((id, at));
            }
            if m.damage_dealt > 0.0 {
                self.stats.custom("damage_dealt", (m.damage_dealt * 10.0).round() as i32);
                m.damage_dealt = 0.0;
            }
        }
        // the advancements: the inventory, the player's tick and place, kills
        self.adv_tick(player, &kills);
        crate::phase(2);
        Ok(())
    }

    /// The use key with a potion, a splash or lingering potion or a glass
    /// bottle in the hand; true when it was theirs.
    fn potion_use(&mut self, player: &mut Player, held: u32, pressed: u32, creative: bool) -> bool {
        let sel = self.inv.selected;
        let stack = self.inv.selected().map(|s| self.db.stack(s));
        // drinking: on while the key is held and the potion stays in the hand
        if let Some((slot, _)) = self.potions.using {
            let drinkable = stack.as_ref().is_some_and(|s| &*s.item == "minecraft:potion" || &*s.item == "minecraft:ominous_bottle");
            if slot != sel || held & keys::PLACE == 0 || !drinkable {
                self.potions.using = None;
                return false;
            }
            let stack = stack.unwrap();
            if let Some((left, bottle)) = self.potions.tick_drinking(player, &stack, creative) {
                // `ConsumeItemTrigger`
                let it = crate::advance::item_view(&stack);
                self.adv_with(player, |a, w, me| a.item("minecraft:consume_item", me, &it, w));
                if let Some(left) = left {
                    self.inv.slots[sel] = if left.count == 0 { None } else { self.db.from_stack(&left) };
                }
                if let Some(bottle) = bottle.and_then(|b| self.db.from_stack(&b))
                    && let Some(rest) = self.inv.add(&self.db, bottle)
                    && let Some(d) = self.drops.as_mut()
                {
                    d.spawn(self.db.stack(rest), player.eye(), [0.0, 0.1, 0.0]);
                }
            }
            return true;
        }
        if pressed & keys::PLACE == 0 {
            return false;
        }
        let Some(stack) = stack else { return false };
        if &*stack.item == "minecraft:glass_bottle" {
            // BottleItem.use: a water source looked at fills it with water
            let eye = player.eye();
            let dir = player.look();
            let Some((hit, _)) = pick_fluid(player, eye, dir, 5.0) else { return false };
            if player.state_name(player.world.block(hit[0], hit[1], hit[2]).0) != "minecraft:water" && player.state_prop(player.world.block(hit[0], hit[1], hit[2]).0, "waterlogged") != Some("true") {
                return false;
            }
            let water = horizon_motion_core::items::ItemStack::new("minecraft:potion", 1).with_potion("minecraft:water");
            let Some(water) = self.db.from_stack(&water) else { return false };
            if creative {
                let _ = self.inv.add(&self.db, water);
            } else {
                self.inv.use_selected(1);
                if self.inv.slots[sel].is_none() {
                    self.inv.slots[sel] = Some(water);
                } else if let Some(rest) = self.inv.add(&self.db, water)
                    && let Some(d) = self.drops.as_mut()
                {
                    d.throw(eye, player.motion.yaw, player.motion.pitch, self.db.stack(rest));
                }
            }
            return true;
        }
        match self.potions.use_item(player, &stack, sel) {
            Some(crate::potions::Used::Thrown) => {
                if !creative {
                    self.inv.use_selected(1);
                }
                true
            }
            Some(crate::potions::Used::Drinking) => true,
            None => false,
        }
    }
    /// The hand's pose: a bow drawn, a potion being drunk (`ItemUseAnimation.DRINK`).
    pub fn use_pose(&self, partial: f32) -> Option<horizon_motion_core::first_person::ItemPose> {
        use horizon_motion_core::first_person::ItemPose;
        if let Some(ticks_used) = self.bow_pose(partial) {
            return Some(ItemPose::Bow { ticks_used });
        }
        let (_, ticks) = self.potions.using?;
        Some(ItemPose::Eat { remaining: 32.0 - ticks as f32, duration: 32.0, partial })
    }
    /// The thrown potions (`ThrownItemRenderer`: their icon facing the camera).
    pub fn draw_potions(&self, r: &mut crate::raster::Raster, cam: &crate::raster::Camera, gui: &mut crate::gui::Gui, partial: f32) {
        for t in &self.potions.thrown {
            let Some(name) = crate::hud::stack_icon(gui, &t.stack) else { continue };
            if let Some((w, h, px)) = gui.sprite_pixels(&name) {
                let p = t.previous.lerp(t.position, f64::from(partial));
                r.billboard(cam, [p.x, p.y, p.z], 0.5, &px, w, h);
            }
        }
    }

    fn holds_rod(&self) -> bool {
        self.inv.selected().is_some_and(|s| self.db.items[s.item as usize].id == "minecraft:fishing_rod")
    }
    /// `FishingRodItem.use`: cast, or reel in; reeling in wears the rod
    /// (`hurtAndBreak`: Unbreaking skips a point at 1 in level + 1).
    fn use_rod(&mut self, player: &mut Player, creative: bool) {
        let Some(s) = self.inv.selected() else { return };
        let rod = self.db.stack(s);
        let damage = self.fishing.use_rod(player, self.drops.as_mut(), &rod);
        if damage == 0 || creative {
            return;
        }
        let unbreaking = rod.enchantment_level("minecraft:unbreaking");
        let mut worn = rod.clone();
        for _ in 0..damage {
            if unbreaking == 0 || horizon_core::random::RandomSource::next_int_bound(&mut player.world.random, unbreaking as i32 + 1).unwrap_or(0) == 0 {
                worn.damage += 1;
            }
        }
        let sel = self.inv.selected;
        // a fishing rod lasts 64 uses (`max_damage`)
        self.inv.slots[sel] = if worn.damage >= 64 { None } else { self.db.from_stack(&worn) };
    }

    /// The bobber, into the world image (`FishingHookRenderer`).
    pub fn draw_fishing(&self, r: &mut crate::raster::Raster, cam: &crate::raster::Camera, gui: &mut crate::gui::Gui, partial: f32) {
        self.fishing.draw_bobber(r, cam, gui, partial);
    }
    /// The held item's model name for the hand: a rod whose line is out is
    /// drawn cast (`FishingRodCast`).
    pub fn hand_item(&self) -> Option<String> {
        let s = self.inv.selected()?;
        let id = &self.db.items[s.item as usize].id;
        if let Some(p) = self.db.stack(s).potion() {
            // a potion-coloured item: its potion's own model
            return Some(format!("{id}#{p}"));
        }
        Some(if id == "minecraft:fishing_rod" && self.fishing.hook.is_some() { format!("{id}#cast") } else { id.clone() })
    }

    /// The held item's own use on a block the block didn't take (`Item.useOn`):
    /// flint and steel and fire charges light candles and campfires or set
    /// fire, bone meal grows, honeycomb waxes copper, an axe strips, scrapes
    /// and unwaxes, a hoe tills, a shovel flattens a path (Horizon's game.rs
    /// `use_tool`, `use_bone_meal`, `use_block_transformer`). True when used.
    #[allow(clippy::too_many_arguments)]
    fn use_item_on(&mut self, player: &mut Player, block: [i32; 3], before: [i32; 3], creative: bool, changed: &mut Vec<[i32; 3]>, events: &mut Vec<LevelEvent>) -> bool {
        use horizon_core::geometry::Direction;
        let Some(stack) = self.inv.selected() else { return false };
        let id = self.db.items[stack.item as usize].id.clone();
        let item = id.strip_prefix("minecraft:").unwrap_or(&id);
        let clicked = player.world.block(block[0], block[1], block[2]).0;
        let name = Self::block_name(player, clicked);
        let in_tag = |mobs: &Option<crate::mobs::Mobs>, tag: &str| mobs.as_ref().is_some_and(|m| m.block_tags.get(tag).is_some_and(|s| s.contains(&name)));
        if self.level.is_none() {
            return false;
        }
        match item {
            "flint_and_steel" | "fire_charge" => {
                // `can_light`: an unlit candle, candle cake or campfire
                let lit = player.state_prop(clicked, "lit");
                let dry_unlit = lit == Some("false") && player.state_prop(clicked, "waterlogged") == Some("false");
                let lights = ((in_tag(&self.mobs, "minecraft:campfires") || in_tag(&self.mobs, "minecraft:candles")) && dry_unlit)
                    || (in_tag(&self.mobs, "minecraft:candle_cakes") && lit == Some("false"));
                let level = self.level.as_mut().unwrap();
                let done = if lights {
                    match player.state_with(clicked, "lit", "true") {
                        Some(state) => level.set_block(&mut player.world, block, state, changed, events),
                        None => false,
                    }
                } else {
                    // `Player.getDirection`: the way the player faces
                    let forward = match ((player.motion.yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) {
                        0 => Direction::South,
                        1 => Direction::West,
                        2 => Direction::North,
                        _ => Direction::East,
                    };
                    level.light_fire(&mut player.world, before, forward, changed, events)
                };
                if done && !creative {
                    if item == "fire_charge" {
                        self.inv.use_selected(1);
                    } else {
                        self.wear_selected(1);
                    }
                }
                done
            }
            "bone_meal" => {
                let level = self.level.as_mut().unwrap();
                let used = level.use_bone_meal(&mut player.world, block, face(block, before), changed, events);
                if used && !creative {
                    self.inv.use_selected(1);
                }
                used
            }
            _ => {
                let transformer = self.mobs.as_ref().and_then(|m| m.uses.transformers.get(&id).cloned());
                if transformer.is_none() && item != "honeycomb" {
                    return false;
                }
                let registry = player.registry();
                if self.transformers.is_none() {
                    let Some(root) = self.mobs.as_ref().map(|m| m.root.clone()) else { return false };
                    let files: Vec<(String, Vec<u8>)> = ["axe", "hoe", "shovel"]
                        .iter()
                        .filter_map(|n| Some((n.to_string(), horizon_core::nspire_fs::read(&root.join(format!("data/minecraft/block_transformer/{n}.json"))).ok()?)))
                        .collect();
                    self.transformers = horizon_motion_core::block_transform::Transformers::from_files(&files, registry).ok();
                }
                let Some(transformers) = self.transformers.as_ref() else { return false };
                struct Column<'w> {
                    world: &'w horizon_render_core::world::World,
                    registry: &'w horizon_world::registry::BlockRegistry,
                    pos: [i32; 3],
                }
                impl horizon_motion_core::block_transform::Around for Column<'_> {
                    fn state(&self, o: [i32; 3]) -> horizon_world::chunk::BlockState {
                        let id = self.world.block(self.pos[0] + o[0], self.pos[1] + o[1], self.pos[2] + o[2]);
                        self.registry.state(id).cloned().unwrap_or_else(|| horizon_world::chunk::BlockState { name: "minecraft:air".into(), properties: Default::default() })
                    }
                }
                let (new, damage, loot) = if item == "honeycomb" {
                    // `HoneycombItem.getWaxed`
                    let Some(old) = registry.state(horizon_world::registry::BlockStateId(clicked)) else { return false };
                    let Some(waxed) = transformers.waxed(registry, old) else { return false };
                    let Ok(new) = registry.resolve(&waxed) else { return false };
                    (new, 0, None)
                } else {
                    let face_name = match [before[0] - block[0], before[1] - block[1], before[2] - block[2]] {
                        [0, -1, 0] => "down",
                        [0, 1, 0] => "up",
                        [0, 0, -1] => "north",
                        [0, 0, 1] => "south",
                        [-1, 0, 0] => "west",
                        _ => "east",
                    };
                    let around = Column { world: &player.world, registry, pos: block };
                    let Some(tags) = self.mobs.as_ref().map(|m| &m.block_tags) else { return false };
                    let Some((_, t, state)) = transformers.apply_tags(tags, registry, transformer.as_deref().unwrap_or(""), face_name, &around) else { return false };
                    let Ok(new) = registry.resolve(&state) else { return false };
                    (new, t.damage, t.loot.clone())
                };
                let level = self.level.as_mut().unwrap();
                if !level.set_block(&mut player.world, block, new.0, changed, events) {
                    return false;
                }
                // a hoe on rooted dirt: the roots come off
                if loot.as_deref() == Some("minecraft:till/rooted_dirt")
                    && let Some(d) = self.drops.as_mut()
                {
                    d.pop(before, "minecraft:hanging_roots", 1);
                }
                if !creative {
                    if item == "honeycomb" {
                        self.inv.use_selected(1);
                    } else {
                        self.wear_selected(damage);
                    }
                }
                true
            }
        }
    }

    /// The item `id` put in the hand and used on `block` (tests): `use_item_on`
    /// and what it changed carried out. Whether it was used.
    pub fn use_item_at(&mut self, player: &mut Player, meshes: &mut Vec<SectionMesh>, id: &str, block: [i32; 3], before: [i32; 3], creative: bool) -> bool {
        let sel = self.inv.selected;
        self.inv.slots[sel] = self.db.item(id).map(|i| Stack::new(i, 1));
        let (mut changed, mut events) = (Vec::new(), Vec::new());
        let used = self.use_item_on(player, block, before, creative, &mut changed, &mut events);
        self.apply(player, meshes, &changed, events);
        used
    }

    /// Tests: `id` placed against `block` toward `before` (`use_or_place`),
    /// then whether it completed a golem or a wither. True when placed.
    pub fn place_at(&mut self, player: &mut Player, meshes: &mut Vec<SectionMesh>, id: &str, block: [i32; 3], before: [i32; 3], creative: bool) -> bool {
        let sel = self.inv.selected;
        self.inv.slots[sel] = self.db.item(id).map(|i| Stack::new(i, 1));
        let (mut changed, mut events) = (Vec::new(), Vec::new());
        let mut placed = None;
        if let Some(level) = self.level.as_mut() {
            let who = player.who(false, creative);
            let hit = horizon_core::geometry::Vec3::new(f64::from(block[0] + before[0]) / 2.0 + 0.5, f64::from(block[1] + before[1]) / 2.0 + 0.5, f64::from(block[2] + before[2]) / 2.0 + 0.5);
            placed = level.use_or_place(&mut player.world, &who, block, face(block, before), hit, Some(id), &mut changed, &mut events).1;
        }
        if let Some(state) = placed {
            let at = if player.world.block(before[0], before[1], before[2]).0 == state.0 { before } else { block };
            self.check_built(player, at, &mut changed, &mut events);
        }
        self.apply(player, meshes, &changed, events);
        placed.is_some()
    }

    /// `ItemStack.hurtAndBreak` on the held item: `amount` of wear (Unbreaking
    /// skips a point at 1 in level + 1), gone once past its durability.
    fn wear_selected(&mut self, amount: u32) {
        let Some(s) = self.inv.selected() else { return };
        let mut stack = self.db.stack(s);
        let Some(max) = self.mobs.as_ref().and_then(|m| m.uses.durability.get(&*stack.item).copied()) else { return };
        // Unbreaking: each point skipped unless `nextInt(level + 1) == 0`
        // (armour's chance differs; a held tool's is this)
        let unbreaking = stack.enchantments().iter().find(|(e, _)| &**e == "minecraft:unbreaking").map_or(0, |(_, l)| *l);
        let amount = if unbreaking == 0 {
            amount
        } else {
            use horizon_core::random::RandomSource;
            (0..amount).filter(|_| self.xp.roll(unbreaking as i32 + 1) == 0).count() as u32
        };
        stack.damage += amount;
        let sel = self.inv.selected;
        if stack.damage >= max {
            // `ItemStack.hurtAndBreak`: the item's broken statistic
            self.stats.add("broken", &stack.item, 1);
        }
        self.inv.slots[sel] = if stack.damage >= max { None } else { self.db.from_stack(&stack) };
    }

    /// A broken block's loot: popped into the world (`Block.popResource`), or
    /// straight into the inventory without the dropped-item tables.
    fn give(&mut self, at: [i32; 3], stacks: Vec<Stack>) {
        for s in stacks {
            match &mut self.drops {
                Some(drops) => drops.pop(at, &self.db.items[s.item as usize].id, u32::from(s.count)),
                None => {
                    let _ = self.inv.add(&self.db, s);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn keys(
        &mut self,
        player: &mut Player,
        meshes: &mut Vec<SectionMesh>,
        held: u32,
        pressed: u32,
        creative: bool,
        block: [i32; 3],
        before: [i32; 3],
        changed: &mut Vec<[i32; 3]>,
        events: &mut Vec<LevelEvent>,
    ) -> Result<(), Error> {
        if held & keys::BREAK != 0 {
            let state = player.world.block(block[0], block[1], block[2]).0;
            let hardness = self.models.hardness.get(state as usize).copied().unwrap_or(0);
            if creative {
                if pressed & keys::BREAK != 0 || self.cooldown == 0 {
                    // multiplayer: creative breaks on the start (`ServerPlayerGameMode.handleBlockBreakAction`)
                    if let Some(out) = self.net_out.as_mut() {
                        out.push((crate::net::EV_DIG_START, net_pos(block, face_id(block, before))));
                    }
                    self.destroy(player, meshes, block, true, true, changed, events)?;
                    self.cooldown = 5;
                }
            } else if hardness != 255 && self.cooldown == 0 {
                // multiplayer: the server is told a block is being broken, then done
                if let Some(out) = self.net_out.as_mut() && self.net_digging.is_none_or(|(b, _)| b != block) {
                    if let Some((b, f)) = self.net_digging.take() {
                        out.push((crate::net::EV_DIG_ABORT, net_pos(b, f)));
                    }
                    let f = face_id(block, before);
                    out.push((crate::net::EV_DIG_START, net_pos(block, f)));
                    self.net_digging = Some((block, f));
                }
                let name = Self::block_name(player, state);
                let tool = self.inv.selected().map(|s| s.item);
                let (mut speed, correct) = self.db.mining(tool, &name);
                // Efficiency (`mining_efficiency`): level² + 1 more on a tool that is fast here
                let efficiency = self.inv.selected().map_or(0, |s| self.db.stack(s).enchantments().iter().find(|(e, _)| &**e == "minecraft:efficiency").map_or(0, |(_, l)| *l));
                if efficiency > 0 && speed > 1.0 {
                    speed += (efficiency * efficiency + 1) as f32;
                }
                let (drops, harvest) = self.db.drops(state, &name, correct);
                let step = if hardness == 0 {
                    1.0
                } else {
                    // `Player.getDestroySpeed`'s Haste and Mining Fatigue
                    speed * self.potions.effects.mining_speed_factor() / (f32::from(hardness) / 10.0) / if harvest { 30.0 } else { 100.0 }
                };
                let progress = match self.breaking {
                    Some((at, p)) if at == block => p + step,
                    _ => step,
                };
                if progress >= 1.0 {
                    if let Some(out) = self.net_out.as_mut() {
                        let f = self.net_digging.take().map_or(face_id(block, before), |(_, f)| f);
                        out.push((crate::net::EV_DIG_FINISH, net_pos(block, f)));
                    }
                    self.destroy(player, meshes, block, false, correct, changed, events)?;
                    // `Block.playerDestroy`: the block's mined statistic
                    self.stats.add("mined", &name, 1);
                    // block_drops off: nothing (`Block.dropResources` checks the rule);
                    // multiplayer: the server drops them
                    if harvest && self.rules.bool("block_drops") && self.net_out.is_none() {
                        // `Block.getDrops`: the block's loot table with the held tool
                        let held_stack = self.inv.selected().map(|s| self.db.stack(s));
                        let rolled = self.block_loot.as_mut().and_then(|l| l.player_drops(player.registry(), state, &name, held_stack.as_ref(), &mut player.world.random));
                        let drops = match rolled {
                            Some(r) => r.iter().filter(|s| s.count > 0).filter_map(|s| self.db.from_stack(s)).collect(),
                            None => drops,
                        };
                        self.give(block, drops);
                        // Block.spawnAfterBreak: an ore's experience (not with Silk Touch)
                        let silk = self.inv.selected().is_some_and(|s| self.db.stack(s).enchantments().iter().any(|(e, _)| &**e == "minecraft:silk_touch"));
                        if !silk {
                            let xp = self.xp.block_experience(&name);
                            if xp > 0 {
                                self.xp.award([f64::from(block[0]) + 0.5, f64::from(block[1]) + 0.5, f64::from(block[2]) + 0.5], xp);
                            }
                        }
                    }
                    self.breaking = None;
                    self.cooldown = 5;
                } else {
                    self.breaking = Some((block, progress));
                    // `Minecraft.continueAttack`: a crumb off the face each tick
                    if let Some(p) = self.particles.as_mut() {
                        let d = [before[0] - block[0], before[1] - block[1], before[2] - block[2]];
                        p.crack(&mut self.models, player, block, d, state);
                    }
                }
            }
        } else {
            self.breaking = None;
            if let Some((b, f)) = self.net_digging.take()
                && let Some(out) = self.net_out.as_mut()
            {
                out.push((crate::net::EV_DIG_ABORT, net_pos(b, f)));
            }
        }
        // multiplayer: a right click on a block goes to the server
        // (`MultiPlayerGameMode.useItemOn`); shown here at once as well
        if held & keys::PLACE != 0
            && (pressed & keys::PLACE != 0 || self.cooldown == 0)
            && let Some(out) = self.net_out.as_mut()
        {
            let mut d = net_pos(block, face_id(block, before));
            for i in 0..3 {
                d.push(((self.hit[i] - f64::from(block[i])).clamp(0.0, 1.0) * 255.0) as u8);
            }
            out.push((crate::net::EV_USE_ON, d));
        }
        if pressed & keys::PLACE != 0
            && let Some(kind) = self.inv.selected().and_then(|s| self.db.items[s.item as usize].id.strip_suffix("_spawn_egg").map(str::to_string))
        {
            // SpawnEggItem.useOn: the mob on the face clicked (a block that
            // has no collision, the cell itself)
            let at = [f64::from(before[0]) + 0.5, f64::from(before[1]), f64::from(before[2]) + 0.5];
            let spawned = self.with_mobs(player, |m, env| {
                let facts = m.biome_facts(&env.player.world, env.biomes, before[0], before[1], before[2]);
                m.spawn_from_egg(&kind, at, &facts)
            });
            if spawned.flatten().is_some() && !creative {
                self.inv.use_selected(1);
            }
            self.cooldown = 4;
            return Ok(());
        }
        if held & keys::PLACE != 0 && (pressed & keys::PLACE != 0 || self.cooldown == 0) {
            let item = self.inv.selected().map(|s| self.db.items[s.item as usize].id.clone());
            if let Some(level) = &mut self.level {
                let who = player.who(held & keys::SINK != 0, creative);
                let (done, placed) = level.use_or_place(
                    &mut player.world,
                    &who,
                    block,
                    face(block, before),
                    horizon_core::geometry::Vec3 { x: self.hit[0], y: self.hit[1], z: self.hit[2] },
                    item.as_deref(),
                    changed,
                    events,
                );
                if let Some(state) = placed {
                    // `BlockItem.useOn`: the item's used statistic, `placed_block`
                    if let Some(id) = item.as_deref() {
                        self.stats.add("used", id, 1);
                        let at = if player.world.block(before[0], before[1], before[2]).0 == state.0 { before } else { block };
                        let it = horizon_motion_core::advancements::ItemView { id: id.to_string(), count: 1, ..Default::default() };
                        self.adv_with(player, |a, w, me| a.block("minecraft:placed_block", me, at, &it, w));
                    }
                    if !creative {
                        self.inv.use_selected(1);
                    }
                }
                // a golem's head or a wither skull may complete one
                if let Some(state) = placed {
                    let at = if player.world.block(before[0], before[1], before[2]).0 == state.0 { before } else { block };
                    self.check_built(player, at, changed, events);
                }
                // the block didn't take the click: the item's use (`Item.use`)
                let used = !done && placed.is_none() && (self.use_bucket(player, creative, held & keys::SINK != 0, changed, events) || self.use_item_on(player, block, before, creative, changed, events));
                if done || used || item.is_some() {
                    self.cooldown = 4;
                }
            } else if let Some(stack) = self.inv.selected() {
                // no simulation tables: the item's block, as it is by default
                let block_name = &self.db.items[stack.item as usize].block;
                if let Some(state) = (!block_name.is_empty()).then(|| player.default_state(block_name)).flatten() {
                    let there = player.world.block(before[0], before[1], before[2]).0;
                    let flags = self.models.flags(there);
                    let free = there == self.air || flags & FLUID != 0 || flags & TARGET == 0;
                    if before != block && free && !player.overlaps(before) {
                        self.models.set_block(&mut player.world, meshes, before, state)?;
                        self.edits.0.insert(before, state);
                        if !creative {
                            self.inv.use_selected(1);
                        }
                    }
                }
                self.cooldown = 4;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn destroy(
        &mut self,
        player: &mut Player,
        meshes: &mut Vec<SectionMesh>,
        block: [i32; 3],
        creative: bool,
        correct: bool,
        changed: &mut Vec<[i32; 3]>,
        events: &mut Vec<LevelEvent>,
    ) -> Result<(), Error> {
        match &mut self.level {
            Some(level) => {
                level.destroy(&mut player.world, block, creative, correct, changed, events);
            }
            None => {
                self.models.set_block(&mut player.world, meshes, block, self.air)?;
                self.edits.0.insert(block, self.air);
            }
        }
        Ok(())
    }

    /// The chunk `cx cz` just came in as it was made: the player's changes
    /// to it put back, and the meshes of those changed and of those beside
    /// it in the chunks around mended (lone-block meshes, `BlockModels::remesh`).
    pub fn restore_edits(&mut self, world: &mut horizon_render_core::world::World, meshes: &mut Vec<SectionMesh>, cx: i32, cz: i32) {
        let (x0, z0) = (cx * 16, cz * 16);
        let (mut changed, mut near) = (Vec::new(), Vec::new());
        for (&p, &state) in &self.edits.0 {
            let inside = p[0].div_euclid(16) == cx && p[2].div_euclid(16) == cz;
            if inside {
                let _ = world.set(p[0], p[1], p[2], horizon_world::registry::BlockStateId(state));
                changed.push(p);
            } else if (x0 - 15..x0 + 31).contains(&p[0]) && (z0 - 15..z0 + 31).contains(&p[2]) && world.loaded(p[0], p[2]) {
                // light from an edit next door reaches 15 blocks
                near.push(p);
                // (a block two off reaches the faces it shades)
                if (x0 - 2..=x0 + 17).contains(&p[0]) && (z0 - 2..=z0 + 17).contains(&p[2]) {
                    changed.push(p);
                }
            }
        }
        if !changed.is_empty() || !near.is_empty() {
            // the chunk's light is the file's, made before the edits
            self.models.mend(world, meshes, &changed, &near, true);
        }
    }

    /// `BucketItem.use`: an empty bucket picks up the fluid source or
    /// waterlogged block it aims at (its own ray: the block outline or a
    /// source fluid, the nearer); a filled one empties into the block the
    /// aimed face leads to, a water bucket into a waterloggable block itself.
    /// Creative keeps the bucket it used. True when it did something.
    fn use_bucket(&mut self, player: &mut Player, creative: bool, sneaking: bool, changed: &mut Vec<[i32; 3]>, events: &mut Vec<LevelEvent>) -> bool {
        let Some(stack) = self.inv.selected() else { return false };
        let id = self.db.items[stack.item as usize].id.clone();
        let Some(level) = self.level.as_mut() else { return false };
        if id == "minecraft:bucket" {
            let (eye, dir) = (player.eye(), player.look());
            let reach = if creative { REACH_CREATIVE } else { REACH };
            let dist = |p: [f64; 3]| (0..3).map(|a| (p[a] - eye[a]).powi(2)).sum::<f64>();
            let block = self.target.map(|(b, _)| (b, dist(self.hit)));
            let fluid = pick_fluid(player, eye, dir, reach).map(|(b, p)| (b, dist(p)));
            let pos = match (block, fluid) {
                (Some(b), Some(f)) => if b.1 <= f.1 { b.0 } else { f.0 },
                (b, f) => match b.or(f) {
                    Some(x) => x.0,
                    None => return false,
                },
            };
            let Some(filled) = level.bucket_pickup(&mut player.world, pos, creative, changed, events) else { return false };
            self.filled_result(filled, creative);
            return true;
        }
        let Some((content, sound, _mob)) = horizon_render_core::items::bucket_contents(&id) else { return false };
        // (a fish bucket pours its water; the fish would be a mob, and there are none here)
        let Some((block, before)) = self.target else { return false };
        let clicked = player.world.block(block[0], block[1], block[2]).0;
        let at = if content.is_water() && level.is_liquid_container(clicked) { block } else { before };
        if !level.bucket_empty(&mut player.world, at, content, sound, sneaking, creative, changed, events) {
            return false;
        }
        // `BucketItem.getEmptySuccessItem`
        if !creative && let Some(empty) = self.db.item("minecraft:bucket") {
            self.inv.slots[self.inv.selected] = Some(Stack::new(empty, 1));
        }
        true
    }

    /// `ServerExplosion.explode` (Horizon's `server_explode`): the blocks it
    /// reaches, the player hurt and pushed (before any block goes), then the
    /// blocks shuffled and broken: their loot each surviving the blast one
    /// time in `radius` (`survives_explosion`), TNT primed on a short fuse.
    fn explode(&mut self, player: &mut Player, centre: [f64; 3], radius: f32, creative: bool, changed: &mut Vec<[i32; 3]>, events: &mut Vec<LevelEvent>) {
        use horizon_core::random::RandomSource;
        let models = &self.models;
        let mut targets = crate::tnt::exploded_positions(player, centre, radius, &|s| models.resistance(s));
        if !self.explode_blocks {
            targets.clear();
        }
        let (min, max) = player.bounds();
        let seen = crate::tnt::seen_percent(centre, min, max, &|p| models.flags(player.world.block(p[0], p[1], p[2]).0) & crate::blocks::OCCLUDES != 0);
        crate::tnt::hurt_player(player, centre, radius, creative, seen);
        if let Some(f) = self.dragon.as_mut() {
            f.explosion(centre, radius);
        }
        if let Some(m) = self.mobs.as_mut() {
            let occludes = |p: [i32; 3]| models.flags(player.world.block(p[0], p[1], p[2]).0) & crate::blocks::OCCLUDES != 0;
            m.explosion(centre, radius, &occludes);
            self.cart_fx.extend(m.carts.explosion(centre, radius));
        }
        // Util.shuffle(list, level.random)
        for i in (2..=targets.len()).rev() {
            let j = player.world.random.next_int_bound(i as i32).unwrap_or(0) as usize;
            targets.swap(i - 1, j);
        }
        let small = radius < 2.0;
        if let Some(p) = self.particles.as_mut() {
            p.explosion(player, centre, small, targets.len(), radius);
        }
        let first_event = events.len();
        let Some(level) = self.level.as_mut() else { return };
        let mut loot: Vec<([i32; 3], Stack)> = Vec::new();
        for pos in targets {
            let state = player.world.block(pos[0], pos[1], pos[2]).0;
            if state == self.air {
                continue;
            }
            let name = player.state_name(state);
            let tnt = name == "minecraft:tnt";
            if !tnt {
                // the loot table under a decaying explosion (`survives_explosion`,
                // `explosion_decay`); without the tables, the fixed drops each
                // surviving one time in `radius`
                let block_name = name.split('[').next().unwrap_or(&name).to_string();
                let rolled = self.block_loot.as_mut().and_then(|l| l.exploded_drops(player.registry(), state, &block_name, radius, &mut player.world.random));
                let (drops, decayed) = match rolled {
                    Some(r) => (r.iter().filter(|s| s.count > 0).filter_map(|s| self.db.from_stack(s)).collect(), true),
                    None => (self.db.drops(state, &name, false).0, false),
                };
                for s in drops {
                    if decayed || player.world.random.next_float() < 1.0 / radius {
                        // ServerExplosion.addOrAppendStack: onto a stack of the same item
                        match loot.iter_mut().find(|(_, l)| l.item == s.item && u16::from(l.count) + u16::from(s.count) <= 16) {
                            Some((_, l)) => l.count += s.count,
                            None => loot.push((pos, s)),
                        }
                    }
                }
            }
            level.destroy(&mut player.world, pos, true, true, changed, events);
            // TntBlock.wasExploded
            if tnt && self.rules.bool("tnt_explodes") {
                let rot = player.world.random.next_double() * std::f64::consts::TAU;
                let fuse = player.world.random.next_int_bound(20).unwrap_or(0) + 10;
                self.tnt.push(crate::tnt::PrimedTnt::new(pos, rot, fuse));
            }
        }
        // ServerExplosion sets the blocks to air: no destroy effect of each
        let mut i = first_event;
        while i < events.len() {
            if matches!(events[i], LevelEvent::LevelEvent { id: 2001, .. }) {
                events.remove(i);
            } else {
                i += 1;
            }
        }
        for (pos, s) in loot {
            self.give(pos, vec![s]);
        }
    }

    /// What the carts and crystals asked for: blasts (which can set off
    /// more), their drops, the rider let off.
    fn run_cart_fx(&mut self, player: &mut Player, creative: bool, changed: &mut Vec<[i32; 3]>, events: &mut Vec<LevelEvent>) {
        let mut n = 0;
        while let Some(fx) = self.cart_fx.pop() {
            n += 1;
            if n > 64 {
                self.cart_fx.clear();
                break;
            }
            match fx {
                crate::carts::Effect::Explode(at, power) => self.explode(player, at, power, creative, changed, events),
                crate::carts::Effect::Drops(items, at) => {
                    if let Some(d) = self.drops.as_mut() {
                        for s in items {
                            d.spawn(s, at, [0.0, 0.1, 0.0]);
                        }
                    }
                }
                crate::carts::Effect::Dismount(at) => {
                    let p = &mut player.motion;
                    p.position = horizon_core::geometry::Vec3::new(at[0], at[1], at[2]);
                    p.velocity = horizon_core::geometry::Vec3::ZERO;
                }
            }
        }
    }

    /// Cart effects to run in the next tick (tests).
    pub fn queue_cart_fx(&mut self, fx: Vec<crate::carts::Effect>) {
        self.cart_fx.extend(fx);
    }

    /// Through a portal into this dimension: the nearest nether portal to
    /// where the player stands (`PortalForcer.findClosestPortalPosition`:
    /// within 16 blocks going into the Nether, 128 out of it, over the
    /// chunks held), else one built there (`createPortal`, facing `x_axis`
    /// as the one gone through); the player put in its middle.
    pub fn arrive(&mut self, player: &mut Player, meshes: &mut Vec<SectionMesh>, nether: bool, x_axis: bool) {
        use horizon_core::position::BlockPos;
        use horizon_world::level::portal_travel::{BorderBounds, closest_portal};
        let registry = player.registry();
        let is_portal = |id: u32| registry.state(horizon_world::registry::BlockStateId(id)).is_some_and(|s| &*s.name == "minecraft:nether_portal");
        let mut portals = Vec::new();
        for (&(cx, cz), chunk) in &player.world.chunks {
            for (i, section) in chunk.sections.iter().enumerate() {
                if !section.blocks.maybe_has(|id| is_portal(id)) {
                    continue;
                }
                let y0 = chunk.min_y() + i as i32 * 16;
                for k in 0..4096 {
                    let (x, y, z) = (cx * 16 + (k & 15), y0 + (k >> 8), cz * 16 + ((k >> 4) & 15));
                    if is_portal(player.world.block(x, y, z).0) {
                        portals.push(BlockPos::new(x, y, z));
                    }
                }
            }
        }
        let p = player.motion.position;
        let approx = BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32);
        let border = BorderBounds { min_x: -2.9999984e7, min_z: -2.9999984e7, max_x: 2.9999984e7, max_z: 2.9999984e7 };
        let found = closest_portal(&portals, approx, nether, &border, -4, 19);
        let (mut changed, mut events) = (Vec::new(), Vec::new());
        // the portal's bottom corner, its axis and width
        let spot = match found {
            Some(b) => {
                let axis_x = player.state_prop(player.world.block(b.x, b.y, b.z).0, "axis") == Some("x");
                let (dx, dz) = if axis_x { (1, 0) } else { (0, 1) };
                let mut c = b;
                while is_portal(player.world.block(c.x, c.y - 1, c.z).0) {
                    c = BlockPos::new(c.x, c.y - 1, c.z);
                }
                while is_portal(player.world.block(c.x - dx, c.y, c.z - dz).0) {
                    c = BlockPos::new(c.x - dx, c.y, c.z - dz);
                }
                let mut w = 1;
                while w < 21 && is_portal(player.world.block(c.x + dx * w, c.y, c.z + dz * w).0) {
                    w += 1;
                }
                Some((c, axis_x, w))
            }
            None => {
                let logical = if nether { 128 } else { 384 };
                let made = self.level.as_mut().and_then(|l| l.create_portal(&mut player.world, [approx.x, approx.y, approx.z], x_axis, logical, &mut changed, &mut events));
                made.map(|r| (r.min_corner, x_axis, r.axis1_size))
            }
        };
        if let Some((c, axis_x, w)) = spot {
            let half = f64::from(w) / 2.0;
            let (x, z) = if axis_x { (f64::from(c.x) + half, f64::from(c.z) + 0.5) } else { (f64::from(c.x) + 0.5, f64::from(c.z) + half) };
            let m = &mut player.motion;
            m.position = horizon_core::geometry::Vec3::new(x, f64::from(c.y), z);
            m.velocity = horizon_core::geometry::Vec3::ZERO;
            m.fall_distance = 0.0;
        }
        self.apply(player, meshes, &changed, events);
    }

    /// What the worn armour and the off hand do (game.rs `apply_equipment`,
    /// `glider_worn`, `hurt_armor`, the elytra's wear): their attribute
    /// modifiers on the player when they change, the glider flag, the
    /// durability they lose to hits (max(1, damage / 4) a piece, not to fire
    /// for a fire-resistant one) and gliding (1 a second).
    fn tick_worn(&mut self, player: &mut Player) {
        let now = [self.inv.armor[0], self.inv.armor[1], self.inv.armor[2], self.inv.armor[3], self.inv.offhand];
        if now != self.worn_seen {
            for (attribute, id) in std::mem::take(&mut self.worn_applied) {
                let _ = player.motion.set_modifier(&attribute, &id, 0.0, "add_value", false);
            }
            let slots = ["head", "chest", "legs", "feet", "offhand"];
            for (s, slot) in now.iter().zip(slots) {
                let Some(s) = s else { continue };
                let Some(worn) = self.db.worn.get(&self.db.items[s.item as usize].id) else { continue };
                for (attribute, id, amount, op, group) in &worn.modifiers {
                    let applies = match group.as_str() {
                        "any" => true,
                        "armor" => slot != "offhand",
                        "hand" => slot == "offhand",
                        g => g == slot,
                    };
                    if applies && player.motion.set_modifier(attribute, id, *amount, op, true).is_ok() {
                        self.worn_applied.push((attribute.clone(), id.clone()));
                    }
                }
            }
            self.worn_seen = now;
        }
        // `glider_worn`: an elytra on the chest that isn't broken
        let max = |id: &str| self.mobs.as_ref().and_then(|m| m.uses.durability.get(id).copied());
        player.motion.glider = self.inv.armor[1].is_some_and(|s| {
            let st = self.db.stack(s);
            self.db.worn.get(&*st.item).is_some_and(|w| w.glider) && max(&st.item).is_none_or(|m| st.damage + 1 < m)
        });
        // the elytra's wear: a point each 20 ticks of gliding (`ElytraItem.elytraFlightTick`)
        if player.motion.fall_flying && player.motion.glider {
            self.glide_ticks += 1;
            if self.glide_ticks % 20 == 0 {
                self.wear_worn(1, 1, false);
            }
        } else {
            self.glide_ticks = 0;
        }
        for (damage, fire) in std::mem::take(&mut player.armor_hurt) {
            if damage <= 0.0 {
                continue;
            }
            let amount = ((damage / 4.0) as u32).max(1);
            for k in 0..4 {
                self.wear_worn(k, amount, fire);
            }
        }
    }
    /// A worn piece losing `amount` durability (Unbreaking: armour ignores a
    /// point 60% of `level / (level + 1)` of the time); broken, it is gone.
    fn wear_worn(&mut self, k: usize, amount: u32, fire: bool) {
        let Some(s) = self.inv.armor[k] else { return };
        let mut stack = self.db.stack(s);
        let Some(max) = self.mobs.as_ref().and_then(|m| m.uses.durability.get(&*stack.item).copied()) else { return };
        // netherite doesn't burn (`damage_resistant` is_fire)
        if fire && stack.item.contains("netherite") {
            return;
        }
        let unbreaking = stack.enchantments().iter().find(|(e, _)| &**e == "minecraft:unbreaking").map_or(0, |(_, l)| *l);
        let amount = if unbreaking == 0 {
            amount
        } else {
            (0..amount).filter(|_| self.xp.roll(1000) as f32 >= 600.0 * unbreaking as f32 / (unbreaking as f32 + 1.0)).count() as u32
        };
        stack.damage += amount;
        self.inv.armor[k] = if stack.damage >= max { None } else { self.db.from_stack(&stack) };
    }
    /// `Equippable` use (`swapWithEquipmentSlot`): the held armour, elytra
    /// or other swappable wearable put on, what was there into the hand.
    fn equip_held(&mut self) -> bool {
        let sel = self.inv.selected;
        let Some(s) = self.inv.slots[sel] else { return false };
        let id = &self.db.items[s.item as usize].id;
        let Some(slot) = self.db.equip.get(id) else { return false };
        if !self.db.worn.get(id).is_some_and(|w| w.swappable) {
            return false;
        }
        let Some(k) = crate::items::ARMOR_SLOTS.iter().position(|n| n == slot) else { return false };
        let one = Stack { count: 1, ..s };
        let old = self.inv.armor[k];
        if old.is_some_and(|o| o == one) {
            return false;
        }
        self.inv.armor[k] = Some(one);
        self.inv.slots[sel] = if s.count > 1 {
            if let Some(o) = old {
                let _ = self.inv.add(&self.db, o);
            }
            Some(Stack { count: s.count - 1, ..s })
        } else {
            old
        };
        true
    }

    /// Whether the player wears a piece in `#piglin_safe_armor` (gold).
    pub fn wearing_gold(&self) -> bool {
        self.inv.armor.iter().flatten().any(|s| {
            let id = &self.db.items[s.item as usize].id;
            id.starts_with("minecraft:golden_")
        })
    }

    /// Whether this tick's keys swing the main hand (`Minecraft.startAttack`
    /// swings at every click, at air too; `continueAttack` while a block is
    /// being broken; a use swings when it acts on a block or a mob, or
    /// throws or puts on the held item, never for one held down to use:
    /// food, potions, bows, shields...). Asked before `tick`.
    pub fn wants_swing(&self, player: &Player, held: u32, pressed: u32) -> bool {
        if pressed & keys::BREAK != 0 {
            return true;
        }
        if held & keys::BREAK != 0 && self.target.is_some() {
            return true;
        }
        if pressed & keys::PLACE == 0 {
            return false;
        }
        let item = self.inv.selected().map(|s| self.db.items[s.item as usize].id.as_str()).unwrap_or("");
        let held_use = item.ends_with("potion") && item != "minecraft:splash_potion" && item != "minecraft:lingering_potion"
            || matches!(item, "minecraft:bow" | "minecraft:crossbow" | "minecraft:shield" | "minecraft:spyglass" | "minecraft:goat_horn" | "minecraft:trident" | "minecraft:honey_bottle" | "minecraft:milk_bucket" | "minecraft:brush")
            || self.mobs.as_ref().is_some_and(|m| m.uses.nutrition.contains_key(item));
        if held_use {
            return false;
        }
        let throws = item.ends_with("_cushion") || matches!(item, "minecraft:painting" | "minecraft:snowball" | "minecraft:egg" | "minecraft:blue_egg" | "minecraft:brown_egg" | "minecraft:ender_pearl" | "minecraft:ender_eye" | "minecraft:firework_rocket" | "minecraft:splash_potion" | "minecraft:lingering_potion" | "minecraft:fishing_rod")
            || self.db.worn.get(item).is_some_and(|w| w.swappable);
        let reach = if self.creative { 5.0 } else { 3.0 };
        let mob = self.mobs.as_ref().and_then(|m| m.picked(player.eye(), player.look(), reach)).is_some();
        throws || mob || self.target.is_some()
    }

    /// How far through a portal the player is, 0..1 (the purple screen).
    pub fn portal_progress(&self, creative: bool) -> f32 {
        let t = self.portal.process.as_ref().map_or(0, |p| p.time);
        (t as f32 / if creative { 1.0 } else { 80.0 }).min(1.0)
    }

    /// Whether the player sits in a minecart (its own movement doesn't run).
    pub fn riding(&self) -> bool {
        self.riding_cart() || self.cushions.seated.is_some()
    }
    fn riding_cart(&self) -> bool {
        self.mobs.as_ref().is_some_and(|m| m.carts.riding.is_some())
    }

    /// The particles' tick (after the entities, as `Minecraft.tick` has it).
    fn tick_particles(&mut self, player: &Player, creative: bool) {
        let changed = std::mem::take(&mut self.models.changed);
        if let Some(a) = self.ambient.as_mut() {
            a.changed(&player.world, &changed);
        }
        if let Some(h) = self.mobs.as_mut().and_then(|m| m.heads.as_mut()) {
            h.changed(&player.world, &changed);
        }
        if let (Some(p), Some(d)) = (self.particles.as_mut(), self.drops.as_ref()) {
            // `ClientLevel.animateTick`, then the engine's tick
            if let (true, Some(a), Some(engine)) = (self.ambient_effects, self.ambient.as_mut(), p.engine()) {
                let held = self.inv.selected().map(|s| self.db.items[s.item as usize].id.clone());
                a.tick(engine, player, &d.facts, &mut self.models, player.registry(), creative, held.as_deref());
            }
            p.tick(player, &d.facts);
        }
    }

    /// The ambient effects (`ambient.rs`), with the campfires of the chunks held.
    pub fn set_ambient(&mut self, mut ambient: crate::ambient::Ambient, world: &horizon_render_core::world::World) {
        ambient.set_biomes(&self.models.tints);
        // the biomes where fire burns out sooner (`FireBlock.tick`)
        if let Some(level) = self.level.as_mut() {
            level.fire_burnout = ambient.biomes.list.iter().map(|b| b.increased_fire_burnout).collect();
        }
        for &(x, z) in world.chunks.keys() {
            ambient.chunk_loaded(world, x, z);
        }
        self.ambient = Some(ambient);
    }

    /// The particles into the image.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_particles(&mut self, player: &Player, r: &mut crate::raster::Raster, cam: &crate::raster::Camera, gui: &mut crate::gui::Gui, eye: [f64; 3], partial: f32) {
        if let Some(p) = self.particles.as_mut() {
            p.draw(r, cam, gui, player, eye, partial);
        }
    }

    /// `PistonHeadRenderer`: each block a piston moves, slid along its
    /// progress `partial` into the tick (`getXOff`: the movement direction
    /// times progress - 1 extending, 1 - progress retracting). The head is
    /// short up to half way; a retracting piston shows its base extended
    /// where it stands and its head sliding in.
    pub fn draw_pistons(&mut self, player: &Player, r: &mut crate::raster::Raster, atlas: &crate::atlas::Atlas, cam: &crate::raster::Camera, partial: f64) {
        use horizon_core::geometry::Direction;
        let Some(level) = &self.level else { return };
        let moving: Vec<_> = level.moving_pistons().to_vec();
        for (pos, m) in moving {
            let progress = m.progress_o + (m.progress - m.progress_o) * partial.min(1.0) as f32;
            let along = if m.extending { progress - 1.0 } else { 1.0 - progress };
            let step = match m.movement_direction() {
                Direction::Down => [0, -1, 0],
                Direction::Up => [0, 1, 0],
                Direction::North => [0, 0, -1],
                Direction::South => [0, 0, 1],
                Direction::West => [-1, 0, 0],
                Direction::East => [1, 0, 0],
            };
            let off = step.map(|s| f64::from(s as f32 * along));
            let at = |o: [f64; 3]| [f64::from(pos.x) + 0.5 + o[0], f64::from(pos.y) + 0.5 + o[1], f64::from(pos.z) + 0.5 + o[2]];
            let light = player.world.light(pos.x, pos.y, pos.z);
            let moved = m.moved_state.0;
            let name = player.state_name(moved);
            let mut draw = |state: u32, centre: [f64; 3]| {
                let mesh = self.models.entity_mesh(state, centre, 1.0, light, false);
                r.entity(atlas, &mesh, cam);
            };
            if name == "minecraft:piston_head" {
                let short = if progress <= 0.5 { "true" } else { "false" };
                draw(player.state_with(moved, "short", short).unwrap_or(moved), at(off));
            } else if m.source && !m.extending {
                let kind = if name == "minecraft:sticky_piston" { "sticky" } else { "normal" };
                let facing = player.state_prop(moved, "facing").unwrap_or("north");
                let head = player
                    .default_state("minecraft:piston_head")
                    .and_then(|h| player.state_with(h, "type", kind))
                    .and_then(|h| player.state_with(h, "facing", facing))
                    .and_then(|h| player.state_with(h, "short", if progress >= 0.5 { "true" } else { "false" }));
                if let Some(head) = head {
                    draw(head, at(off));
                }
                draw(player.state_with(moved, "extended", "true").unwrap_or(moved), at([0.0; 3]));
            } else {
                draw(moved, at(off));
            }
        }
    }

    /// The primed TNT, `partial` into the tick (`TntRenderer`).
    /// `EnderEyeItem.useOn` on an End portal frame without an eye (the
    /// twelfth lights the portal), else `EnderEyeItem.use`: thrown towards
    /// the nearest stronghold (none in the Nether: nothing happens).
    fn use_ender_eye(&mut self, player: &mut Player, creative: bool, changed: &mut Vec<[i32; 3]>, events: &mut Vec<LevelEvent>) -> bool {
        use horizon_world::registry::BlockStateId;
        let reg = player.registry();
        if let Some((pos, _)) = self.target
            && let Some(state) = reg.state(player.world.block(pos[0], pos[1], pos[2])).cloned()
            && state.name == "minecraft:end_portal_frame"
        {
            if state.properties.get("eye").map(|v| v.as_str()) == Some("true") {
                return true;
            }
            let mut filled = state;
            filled.properties.insert("eye".into(), "true".into());
            let Some(id) = reg.id(&filled) else { return false };
            let set = match self.level.as_mut() {
                Some(level) => level.set_block(&mut player.world, pos, id.0, changed, events),
                None => player.world.set(pos[0], pos[1], pos[2], id).is_ok(),
            };
            if !set {
                return false;
            }
            changed.push(pos);
            if !creative {
                self.inv.use_selected(1);
            }
            let look = |p: [i32; 3]| {
                let s = reg.state(player.world.block(p[0], p[1], p[2]))?;
                Some((s.name.as_str().to_string(), s.properties.get("eye").map(|v| v.as_str().to_string()), s.properties.get("facing").map(|v| v.as_str().to_string())))
            };
            if let Some(c) = crate::ender::portal_ring_center(pos, &look)
                && let Some(portal) = player.default_state("minecraft:end_portal")
            {
                for dz in -1..=1 {
                    for dx in -1..=1 {
                        let p = [c[0] + dx, c[1], c[2] + dz];
                        if player.world.set(p[0], p[1], p[2], BlockStateId(portal)).is_ok() {
                            changed.push(p);
                        }
                    }
                }
            }
            return true;
        }
        // no strongholds in the Nether
        if !self.models.lighting.sky {
            return false;
        }
        let seed = self.seed;
        let rings = self.strongholds.get_or_insert_with(|| crate::ender::stronghold_chunks(seed));
        let m = &player.motion;
        let Some(target) = crate::ender::nearest(rings, [m.position.x, m.position.y, m.position.z]) else { return false };
        let start = glam::DVec3::new(m.position.x, m.position.y + f64::from(m.dimensions.height) * 0.5, m.position.z);
        let survive = self.xp.roll(5) > 0;
        self.eyes.push(crate::ender::EyeOfEnder::new(start, target, survive));
        if !creative {
            self.inv.use_selected(1);
        }
        true
    }

    /// game.rs `tick_falling` + `finish_falling_block`: each falling block
    /// moves; one that lands is placed through the block simulation (or
    /// breaks and drops its item), hurting what it lands on if it does
    /// damage (anvils, dripstone), an anvil maybe wearing.
    fn tick_falling(&mut self, player: &mut Player, creative: bool, changed: &mut Vec<[i32; 3]>, events: &mut Vec<LevelEvent>) {
        use horizon_world::level::Landing;
        if self.falling.is_empty() {
            return;
        }
        let (bottom, top) = if self.models.lighting.sky { (-64, 320) } else { (0, 256) };
        let falling = std::mem::take(&mut self.falling);
        for mut f in falling {
            // only where the land is loaded (ServerLevel's entity-ticking chunks)
            if !player.world.loaded(f.position.x.floor() as i32, f.position.z.floor() as i32) {
                self.falling.push(f);
                continue;
            }
            match f.tick(player, bottom, top) {
                crate::falling::Step::Falling => self.falling.push(f),
                crate::falling::Step::Dropped(at) => {
                    let name = Self::block_name(player, f.state);
                    if let Some(d) = self.drops.as_mut() {
                        d.pop([at.x.floor() as i32, at.y.floor() as i32, at.z.floor() as i32], &name, 1);
                    }
                }
                crate::falling::Step::Landed(pos) => {
                    let name = Self::block_name(player, f.state);
                    if let Some(impact) = f.damage.impact(f.fall_distance) {
                        if impact.amount > 0.0 {
                            let stalactite = matches!(name.as_str(), "minecraft:pointed_dripstone");
                            let kind = if stalactite { "minecraft:falling_stalactite" } else if name.ends_with("anvil") { "minecraft:falling_anvil" } else { "minecraft:falling_block" };
                            let (lo, hi) = player.bounds();
                            if !creative && !player.motion.spectator && f.hits(lo, hi) {
                                let _ = player.hurt_caused_by(kind, impact.amount, false, 0);
                            }
                            if let Some(m) = self.mobs.as_mut() {
                                let mob_kind = if stalactite { horizon_motion_core::mobs::DamageKind::FallingStalactite } else { horizon_motion_core::mobs::DamageKind::FallingBlock };
                                horizon_motion_core::falling_block::hurt_mobs_with_kind(&mut m.list, f.position, impact.amount, mob_kind);
                            }
                        }
                        // AnvilBlock.damage: a chance to wear a step, or break
                        if name.ends_with("anvil") && impact.wear_chance > 0.0 && self.xp.roll(1000) < (impact.wear_chance * 1000.0) as i32 {
                            let reg = player.registry();
                            if let Some(mut s) = reg.state(horizon_world::registry::BlockStateId(f.state)).cloned() {
                                if horizon_motion_core::falling_block::wear_anvil(&mut s) {
                                    f.state = reg.resolve(&s).map_or(f.state, |x| x.0);
                                } else {
                                    f.damage.cancel_drop = true;
                                }
                            }
                        }
                    }
                    if f.damage.cancel_drop {
                        continue;
                    }
                    let landing = match self.level.as_mut() {
                        Some(level) => level.falling_block_landed(&mut player.world, pos, f.state, changed, events),
                        None => {
                            // no block simulation: set it where there is room
                            let air = self.air;
                            if player.world.block(pos[0], pos[1], pos[2]).0 == air && player.world.set(pos[0], pos[1], pos[2], horizon_world::registry::BlockStateId(f.state)).is_ok() {
                                changed.push(pos);
                                Landing::Placed(horizon_world::registry::BlockStateId(f.state))
                            } else {
                                Landing::Broken
                            }
                        }
                    };
                    match landing {
                        Landing::Placed(_) => {}
                        Landing::Continue => self.falling.push(f),
                        Landing::Broken => {
                            if let Some(d) = self.drops.as_mut() {
                                d.pop(pos, &name, 1);
                            }
                        }
                    }
                }
            }
        }
    }

    /// Using a block that holds items (`ChestBlock.useWithoutItem` and the
    /// like): its screen, None when it doesn't open (a chest under a solid
    /// block, `ChestBlock.isChestBlockedAt`).
    pub fn open_holder(&mut self, player: &Player, b: [i32; 3]) -> Option<crate::container::Container> {
        use crate::container::{Container, Kind};
        use crate::storage::Holder;
        let state = player.world.block(b[0], b[1], b[2]).0;
        let name = player.state_name(state);
        let holder = Holder::of(&name)?;
        let short = name.trim_start_matches("minecraft:").trim_start_matches("waxed_").to_string();
        let chest_like = short == "chest" || short == "trapped_chest" || short == "ender_chest" || short.ends_with("copper_chest");
        let above = player.world.block(b[0], b[1] + 1, b[2]).0;
        if chest_like && self.models.flags(above) & crate::blocks::OCCLUDES != 0 {
            return None;
        }
        let ender = short == "ender_chest";
        // a double chest: the other half (ChestBlock.getConnectedDirection:
        // a left half joins clockwise of its facing, a right half the other way)
        let mut blocks = vec![b];
        if chest_like && !ender {
            let kind = player.state_prop(state, "type").unwrap_or("single");
            let facing = player.state_prop(state, "facing").unwrap_or("north");
            let clockwise = |f: &str| match f {
                "north" => [1, 0],
                "east" => [0, 1],
                "south" => [-1, 0],
                _ => [0, -1],
            };
            let step = clockwise(facing);
            let other = match kind {
                "left" => Some([b[0] + step[0], b[1], b[2] + step[1]]),
                "right" => Some([b[0] - step[0], b[1], b[2] - step[1]]),
                _ => None,
            };
            if let Some(o) = other
                && player.state_name(player.world.block(o[0], o[1], o[2]).0) == name
            {
                // the right half's slots first (`DoubleBlockCombiner`'s FIRST)
                blocks = if kind == "right" { vec![b, o] } else { vec![o, b] };
            }
        }
        for &p in &blocks {
            self.unpack_loot(p, player);
        }
        let mut items = Vec::new();
        for &p in &blocks {
            items.extend(self.storage.items(p, holder, ender));
        }
        let kind = match holder {
            Holder::Chest => Kind::Chest(3 * blocks.len() as u8),
            Holder::Hopper => Kind::Hopper,
            Holder::Dispenser => Kind::Dispenser,
            Holder::Furnace(k) => Kind::Furnace(k),
        };
        // `ChestBlock.getOpenChestStat` and the others' interaction statistics
        let stat = match short.as_str() {
            "ender_chest" => "open_enderchest",
            "barrel" => "open_barrel",
            "trapped_chest" => "trigger_trapped_chest",
            "hopper" => "inspect_hopper",
            "dispenser" => "inspect_dispenser",
            "dropper" => "inspect_dropper",
            "furnace" => "interact_with_furnace",
            "smoker" => "interact_with_smoker",
            "blast_furnace" => "interact_with_blast_furnace",
            s if s.ends_with("shulker_box") => "open_shulker_box",
            _ => "open_chest",
        };
        self.stats.custom(stat, 1);
        let mut c = Container::open_block(kind, items, Holder::title(&name, blocks.len() == 2), blocks, &self.db);
        c.ender = ender;
        c.no_boxes = short.ends_with("shulker_box");
        if let Holder::Furnace(_) = holder {
            c.fuels = self.db.items.iter().map(|i| self.storage.cooking.is_fuel(&i.id)).collect();
        }
        Some(c)
    }

    /// `BonusChestFeature.place`: in the spawn's chunk, its columns in a
    /// shuffled order, the first whose top (`MOTION_BLOCKING_NO_LEAVES`) is
    /// open gets a chest of `chests/spawn_bonus_chest` and torches on the
    /// sides that hold one. Returns where it went.
    pub fn place_bonus_chest(&mut self, player: &mut Player, meshes: &mut Vec<SectionMesh>, spawn: [i32; 3], seed: i64) -> Option<[i32; 3]> {
        use horizon_core::random::{LegacyRandom, RandomSource};
        let mut random = LegacyRandom::new(seed);
        let chest = player.default_state("minecraft:chest")?;
        let torch = player.default_state("minecraft:torch")?;
        let mobs = self.mobs.as_ref()?;
        let tagged = |tag: &str, name: &str| mobs.block_tags.get(tag).is_some_and(|t| t.contains(name));
        let fluid = |name: &str| name == "minecraft:water" || name == "minecraft:lava" || name == "minecraft:bubble_column";
        let mut xs: [i32; 16] = std::array::from_fn(|i| (spawn[0] & !15) + i as i32);
        let mut zs: [i32; 16] = std::array::from_fn(|i| (spawn[2] & !15) + i as i32);
        for values in [&mut xs, &mut zs] {
            for end in (2..=16).rev() {
                let other = random.next_int_bound(end).ok()? as usize;
                values.swap(end as usize - 1, other);
            }
        }
        let world = &player.world;
        let top = world.top_y() - 1;
        // the heightmap: above the highest block that stops motion (not leaves) or holds a fluid
        let height = |x: i32, z: i32| -> i32 {
            let mut y = top;
            while y >= world.bottom_y() {
                let st = world.block(x, y, z).0;
                let name = player.state_name(st);
                let wet = player.state_prop(st, "waterlogged") == Some("true");
                if fluid(&name) || wet || tagged("minecraft:blocks_motion_in_heightmap_no_leaves", &name) {
                    return y + 1;
                }
                y -= 1;
            }
            world.bottom_y()
        };
        let mut found = None;
        'search: for &x in &xs {
            for &z in &zs {
                if !world.loaded(x, z) {
                    continue;
                }
                let y = height(x, z);
                let st = world.block(x, y, z).0;
                let name = player.state_name(st);
                // air, or a block with no collision (grass, a flower)
                let open = name == "minecraft:air" || name == "minecraft:cave_air" || !tagged("minecraft:blocks_motion_in_heightmap", &name) && !fluid(&name);
                if open {
                    found = Some([x, y, z]);
                    break 'search;
                }
            }
        }
        let p = found?;
        let mut list = vec![(p, chest)];
        // a torch where it survives (`TorchBlock.canSurvive`: a sturdy top under it)
        for [dx, dz] in [[0, -1], [1, 0], [0, 1], [-1, 0]] {
            let at = [p[0] + dx, p[1], p[2] + dz];
            let below = player.world.block(at[0], at[1] - 1, at[2]).0;
            if self.models.flags(below) & crate::blocks::OCCLUDES != 0 {
                list.push((at, torch));
            }
        }
        self.set_blocks(player, meshes, &list);
        let held = self.fill_loot("minecraft:chests/spawn_bonus_chest", &mut random, 27);
        self.storage.put(p, false, &held, &self.db);
        Some(p)
    }

    /// `LootTable.fill`: `table` rolled, the stacks split up and shuffled
    /// into shuffled free slots of an empty container of `size`.
    pub fn fill_loot(&mut self, table: &str, random: &mut horizon_core::random::LegacyRandom, size: usize) -> Vec<Option<crate::items::Stack>> {
        use horizon_core::random::{LegacyRandom, RandomSource};
        let Some(loot) = self.mobs.as_mut().and_then(|m| m.loot.as_mut()) else { return vec![None; size] };
        // with their data (an enchanted book's enchantments, a potion's)
        let rolled = loot.roll_stacks(table, random);
        let mut items: Vec<crate::items::Stack> = rolled.iter().filter_map(|s| self.db.from_stack(s)).collect();
        let next_int = |r: &mut LegacyRandom, a: i32, b: i32| if a >= b { a } else { r.next_int_bound(b - a + 1).unwrap_or(0) + a };
        // `Util.shuffle`
        fn shuffle<T>(r: &mut LegacyRandom, v: &mut [T]) {
            for i in (2..=v.len()).rev() {
                let j = r.next_int_bound(i as i32).unwrap_or(0) as usize;
                v.swap(i - 1, j);
            }
        }
        let mut slots: Vec<usize> = (0..size).collect();
        shuffle(random, &mut slots);
        // shuffleAndSplitItems
        let mut splittable: Vec<crate::items::Stack> = Vec::new();
        items.retain(|s| {
            if s.count > 1 {
                splittable.push(*s);
                false
            } else {
                s.count > 0
            }
        });
        while slots.len() as i32 - items.len() as i32 - splittable.len() as i32 > 0 && !splittable.is_empty() {
            let k = next_int(random, 0, splittable.len() as i32 - 1) as usize;
            let mut stack = splittable.remove(k);
            let half = next_int(random, 1, i32::from(stack.count) / 2);
            let mut split = stack;
            split.count = half as _;
            stack.count -= half as u8;
            for s in [stack, split] {
                if s.count > 1 && random.next_boolean() { splittable.push(s) } else { items.push(s) }
            }
        }
        items.extend(splittable);
        shuffle(random, &mut items);
        let mut held: Vec<Option<crate::items::Stack>> = vec![None; size];
        for s in items {
            let Some(slot) = slots.pop() else { break };
            held[slot] = Some(s);
        }
        held
    }

    /// A structure's container opened or broken: its loot rolled into it
    /// first (`RandomizableContainer.unpackLootTable`, the table's seed).
    pub fn unpack_loot(&mut self, p: [i32; 3], player: &Player) {
        let Some((table, seed)) = self.storage.loot.remove(&p) else { return };
        self.storage.unpacked.insert(p);
        let name = player.state_name(player.world.block(p[0], p[1], p[2]).0);
        let Some(holder) = crate::storage::Holder::of(&name) else { return };
        let size = holder.slots();
        let mut random = horizon_core::random::LegacyRandom::new(seed);
        let held = self.fill_loot(&table, &mut random, size);
        let _ = self.storage.items(p, holder, false);
        self.storage.put(p, false, &held, &self.db);
    }

    /// What the structures of a chunk just made left: their containers'
    /// loot (rolled when opened), spawners, and (once) their mobs.
    pub fn structures_placed(&mut self, player: &mut Player, chunk: (i32, i32), placed: crate::structures::Placed) {
        for (p, table, seed) in placed.loot {
            if !self.storage.unpacked.contains(&p) && !self.storage.map.contains_key(&p) {
                self.storage.loot.insert(p, (table, seed));
            }
        }
        for (p, id) in placed.spawners {
            self.storage.spawners.insert(p, id);
        }
        // (only when the mobs can come: else when the chunk is made again)
        let ready = self.mobs.is_some() && self.drops.is_some() && self.ambient.is_some();
        if placed.entities.is_empty() || !ready || !self.storage.peopled.insert(chunk) {
            return;
        }
        for e in placed.entities {
            use horizon_world::nbt::Tag;
            if std::env::var_os("HZ_SDEBUG").is_some() {
                eprintln!("structures: mob nbt keys {:?} id {:?} pos {:?}", e.keys().map(|k| k.to_string_lossy()).collect::<Vec<_>>(), e.get(&"id".into()), e.get(&"Pos".into()));
            }
            let Some(Tag::String(id)) = e.get(&"id".into()) else { continue };
            let id = id.to_string().unwrap_or_default();
            let Some(Tag::List(pos)) = e.get(&"Pos".into()) else { continue };
            let at: Vec<f64> = pos.iter().filter_map(|t| if let Tag::Double(d) = t { Some(f64::from_bits(*d)) } else { None }).collect();
            if at.len() != 3 {
                continue;
            }
            let at = [at[0], at[1], at[2]];
            self.with_mobs(player, |m, env| {
                let facts = m.biome_facts(&env.player.world, env.biomes, at[0] as i32, at[1] as i32, at[2] as i32);
                let got = m.spawn_from_egg(&id, at, &facts);
                if std::env::var_os("HZ_SDEBUG").is_some() {
                    eprintln!("structures: mob {id} at {at:?}: {got:?}");
                }
                if let Some(mid) = got
                    && let Some(x) = m.list.iter_mut().find(|x| x.id == mid)
                {
                    // structure mobs stay (`setPersistenceRequired`)
                    x.persistent = true;
                }
            });
        }
    }


    /// Before an open block screen takes the keys: its slots as the block
    /// has them now (a furnace cooks on), and a furnace's progress.
    pub fn holder_refresh(&mut self, c: &mut crate::container::Container) {
        let Some(&first) = c.blocks.first() else { return };
        if let crate::container::Kind::Furnace(k) = c.kind {
            let items = self.storage.items(first, crate::storage::Holder::Furnace(k), false);
            c.set_block_items(&items);
            if let Some(f) = self.storage.furnace(first) {
                c.furnace = [f.lit_remaining, f.lit_total, f.cooking_timer, f.cooking_total];
            }
        }
    }

    /// After: the slots back into the block(s); a furnace's result taken
    /// pays its experience (`AbstractFurnaceBlockEntity.awardUsedRecipesAndPopExperience`).
    pub fn holder_store(&mut self, c: &crate::container::Container, player: &Player, result_before: u8) {
        let items = c.block_items();
        let n = items.len() / c.blocks.len().max(1);
        for (k, &p) in c.blocks.iter().enumerate() {
            self.storage.put(p, c.ender, &items[k * n..(k + 1) * n], &self.db);
        }
        if let crate::container::Kind::Furnace(_) = c.kind {
            let after = items.get(2).copied().flatten().map_or(0, |s| s.count);
            if after < result_before
                && let Some(&p) = c.blocks.first()
            {
                // `FurnaceResultSlot.checkTakeAchievements`: crafted
                if let Some(id) = self.storage.items(p, crate::storage::Holder::Furnace(match c.kind { crate::container::Kind::Furnace(k) => k, _ => 0 }), false).get(2).copied().flatten().or(items.get(2).copied().flatten()).map(|s| self.db.items[s.item as usize].id.clone()) {
                    self.stats.add("crafted", &id, i32::from(result_before - after));
                }
                // the experience as whole orbs: the fraction a chance of one more
                let xp = self.storage.take_xp(p);
                let mut whole = xp.floor() as u32;
                if self.xp.roll(1000) < ((xp - xp.floor()) * 1000.0) as i32 {
                    whole += 1;
                }
                let m = &player.motion;
                self.xp.award([m.position.x, m.position.y + 0.5, m.position.z], whole);
            }
        }
    }

    /// `f` with the advancements, the port's world as their predicates see
    /// it, and the player (holding what is selected).
    pub fn adv_with(&mut self, player: &Player, f: impl FnOnce(&mut crate::advance::Advancements, &crate::advance::Look, &horizon_motion_core::advancements::EntityView)) {
        let (own_items, own_blocks) = (std::mem::take(&mut self.adv.item_tags), std::mem::take(&mut self.adv.block_tags));
        let names = &self.biome_names;
        let biome = |p: [i32; 3]| player.world.chunks.get(&(p[0] >> 4, p[2] >> 4)).and_then(|c| names.get(&c.biome(p[0], p[1], p[2])).cloned()).unwrap_or_default();
        let look = crate::advance::Look {
            player,
            nether: self.mobs.as_ref().is_some_and(|m| m.nether),
            block_tags: self.mobs.as_ref().map(|m| &m.block_tags),
            item_tags: self.mobs.as_ref().map(|m| &m.uses.tags),
            biome: &biome,
            own_item_tags: Some(&own_items),
            own_block_tags: Some(&own_blocks),
        };
        let held = self.inv.selected().map(|s| crate::advance::item_view(&self.db.stack(s)));
        let me = crate::advance::player_view(player, held, self.creative);
        f(&mut self.adv, &look, &me);
        drop(look);
        self.adv.item_tags = own_items;
        self.adv.block_tags = own_blocks;
    }

    /// The advancements' tick: the inventory trigger, tick and location, the
    /// kills, then what was awarded: its experience and loot.
    fn adv_tick(&mut self, player: &mut Player, kills: &[(String, [f64; 3])]) {
        let (own_items, own_blocks) = (std::mem::take(&mut self.adv.item_tags), std::mem::take(&mut self.adv.block_tags));
        let stacks: Vec<Option<horizon_motion_core::items::ItemStack>> = self.inv.slots.iter().chain(self.inv.armor.iter()).chain(std::iter::once(&self.inv.offhand)).map(|s| s.map(|s| self.db.stack(s))).collect();
        let db = &self.db;
        let max = |id: &str| db.item(id).map_or(64, |i| u32::from(db.max(i)));
        let names = &self.biome_names;
        let p: &Player = player;
        let biome = |q: [i32; 3]| p.world.chunks.get(&(q[0] >> 4, q[2] >> 4)).and_then(|c| names.get(&c.biome(q[0], q[1], q[2])).cloned()).unwrap_or_default();
        let look = crate::advance::Look {
            player: p,
            nether: self.mobs.as_ref().is_some_and(|m| m.nether),
            block_tags: self.mobs.as_ref().map(|m| &m.block_tags),
            item_tags: self.mobs.as_ref().map(|m| &m.uses.tags),
            biome: &biome,
            own_item_tags: Some(&own_items),
            own_block_tags: Some(&own_blocks),
        };
        let held = self.inv.selected().map(|s| crate::advance::item_view(&self.db.stack(s)));
        let me = crate::advance::player_view(p, held, self.creative);
        self.adv.inventory(&stacks, &max, &look);
        self.adv.tick(&me, &look);
        for (id, at) in kills {
            let target = crate::advance::entity_view(id, *at);
            self.adv.killed("minecraft:player_killed_entity", &me, &target, &look);
        }
        drop(look);
        self.adv.item_tags = own_items;
        self.adv.block_tags = own_blocks;
        // `AdvancementRewards.grant`
        if self.adv.xp > 0 {
            let m = &player.motion;
            let at = [m.position.x, m.position.y, m.position.z];
            self.xp.award(at, self.adv.xp as u32);
            self.adv.xp = 0;
        }
        for table in std::mem::take(&mut self.adv.loot) {
            let mut random = horizon_core::random::LegacyRandom::new(horizon_core::random::RandomSource::next_long(&mut player.world.random));
            let got = self.mobs.as_mut().and_then(|m| m.loot.as_mut()).map(|l| l.roll_stacks(&table, &mut random)).unwrap_or_default();
            for s in got {
                if let Some(st) = self.db.from_stack(&s)
                    && let Some(rest) = self.inv.add(&self.db, st)
                    && let Some(d) = self.drops.as_mut()
                {
                    d.spawn(self.db.stack(rest), player.eye(), [0.0, 0.1, 0.0]);
                }
            }
        }
    }

    /// The world's game rules set (opened, changed by `/gamerule` or the
    /// Game Rules screen), passed to what reads them: the block simulation,
    /// the player's damage and regeneration, the mobs.
    pub fn set_rules(&mut self, rules: crate::rules::GameRules, player: &mut Player) {
        crate::rules::sync_player(&rules, player);
        if let Some(l) = self.level.as_mut() {
            l.rules = crate::rules::level_rules(&rules);
        }
        if let Some(m) = self.mobs.as_mut() {
            m.spawning = rules.bool("spawn_mobs");
            m.spawn_monsters = rules.bool("spawn_monsters");
            m.mob_drops = rules.bool("mob_drops");
        }
        self.rules = rules;
    }

    /// The trade sets' random sequences, saved with the dimension.
    pub fn save_trades(&self, path: &std::path::Path) {
        use horizon_world::nbt::{self, JavaString, Limits, NamedTag};
        let named = NamedTag { name: JavaString::from(""), tag: self.trade_sequences.to_nbt() };
        if let Ok(bytes) = nbt::write_named(&named, Limits::default()) {
            let _ = std::fs::write(path, bytes);
        }
    }
    pub fn load_trades(&mut self, path: &std::path::Path) {
        use horizon_world::nbt::{self, Limits};
        if let Ok(bytes) = std::fs::read(path)
            && let Ok((named, _)) = nbt::read_named(&bytes, Limits::default())
        {
            self.trade_sequences = horizon_motion_core::random_sequences::RandomSequences::from_nbt(&named.tag);
        }
    }

    /// The trading screen with the mob `id` (`Villager.mobInteract`): None
    /// when it doesn't trade (a baby or a villager without offers shakes
    /// its head, a sleeping one doesn't answer). Its offers are made on first
    /// use (`AbstractVillager.getOffers`).
    pub fn open_merchant(&mut self, player: &mut Player, id: u32) -> Option<crate::container::Container> {
        use horizon_motion_core::mobs::{Species, render::{PROFESSIONS, VILLAGER_TYPES}, villager};
        let root = self.root.clone();
        let seed = self.seed;
        let mobs = self.mobs.as_mut()?;
        let index = mobs.list.iter().position(|m| m.id == id)?;
        let m = &mobs.list[index];
        let species = m.species();
        let is_villager = species == Species::Villager;
        if m.extra.flag2 || (is_villager && villager::sleeping(m)) {
            return None;
        }
        if m.is_baby() {
            if is_villager {
                let mut events = Vec::new();
                villager::set_unhappy(&mut mobs.list[index], &mut events);
            }
            return None;
        }
        let m = &mobs.list[index];
        let profession = if is_villager { PROFESSIONS[m.extra.variant2 as usize % PROFESSIONS.len()] } else { "wandering_trader" };
        // no trades of its own (none, nitwit): it shakes its head
        let Some(data) = crate::trading::TradeData::load(&root, profession) else {
            if is_villager {
                let mut events = Vec::new();
                villager::set_unhappy(&mut mobs.list[index], &mut events);
            }
            return None;
        };
        let m = &mobs.list[index];
        let variant = format!("minecraft:{}", VILLAGER_TYPES[m.extra.variant as usize % VILLAGER_TYPES.len()]);
        let origin = [m.position.x, m.position.y, m.position.z];
        let level = if is_villager { i32::from(m.extra.variant3.max(1)).min(5) } else { 1 };
        // the offers, made the first time
        if m.extra.trade.as_ref().is_none_or(|t| t.unset) {
            let offers = if is_villager {
                let set = horizon_motion_core::merchant::Trades::set_for(profession, level);
                if data.trades.sets.contains_key(&set) { crate::trading::make_offers(&data, &mut self.trade_sequences, seed, &set, &variant, origin) } else { Vec::new() }
            } else {
                let mut v = Vec::new();
                for set in ["buying", "uncommon", "common"] {
                    v.extend(crate::trading::make_offers(&data, &mut self.trade_sequences, seed, &format!("minecraft:wandering_trader/{set}"), &variant, origin));
                }
                v
            };
            let t = mobs.list[index].extra.trade.get_or_insert_default();
            t.offers = offers;
            t.unset = false;
        }
        let m = &mobs.list[index];
        let trade = m.extra.trade.as_deref().cloned().unwrap_or_default();
        if trade.offers.is_empty() {
            if is_villager {
                let mut events = Vec::new();
                villager::set_unhappy(&mut mobs.list[index], &mut events);
            }
            return None;
        }
        let mut session = horizon_motion_core::merchant::Session::new(trade.offers, is_villager);
        session.xp = trade.xp;
        session.level = level;
        session.profession = format!("minecraft:{profession}");
        session.variant = variant;
        session.random = m.random.clone();
        session.origin = origin;
        session.ambient_sound_time = m.ambient_timer;
        if is_villager {
            for seq in horizon_motion_core::merchant::Session::sequences_needed(&data.trades, &session.profession, level) {
                let r = self.trade_sequences.lend(&seq, seed);
                session.sequences.insert(seq, r);
            }
        }
        // startTrading: the special prices for this player (no reputation kept in the port)
        session.update_special_prices();
        let name = match &m.custom_name {
            Some(n) => n.clone(),
            None if is_villager => horizon_render_core::lang::get_or(&format!("entity.minecraft.villager.{profession}"), profession),
            None => horizon_render_core::lang::get_or("entity.minecraft.wandering_trader", "Wandering Trader"),
        };
        // `Villager.startTrading`: talked to
        if is_villager {
            self.stats.custom("talked_to_villager", 1);
        }
        // setTradingPlayer: the villager stays and looks at the player
        mobs.list[index].extra.flag2 = true;
        let _ = player;
        let merchant = crate::trading::Merchant { session, scroll: 0, result: None, data, mob: id, name };
        Some(crate::container::Container::open_merchant(merchant, &self.db))
    }

    /// After the trading screen took the keys: what the trades did (the
    /// experience orbs, a level-up's regeneration), the mob's state kept.
    pub fn merchant_events(&mut self, c: &mut crate::container::Container, player: Option<&Player>) {
        use horizon_motion_core::merchant::Event;
        let Some(m) = c.merchant.as_mut() else { return };
        let events = std::mem::take(&mut m.session.events);
        let origin = m.session.origin;
        let mut traded = Vec::new();
        let villager_kind = if m.session.villager { "minecraft:villager" } else { "minecraft:wandering_trader" };
        let (id, level, villager) = (m.mob, m.session.level, m.session.villager);
        for e in events {
            match e {
                Event::Orb(v) => self.xp.award([origin[0], origin[1] + 0.5, origin[2]], v.max(0) as u32),
                Event::Traded(i) => {
                    self.stats.custom("traded_with_villager", 1);
                    traded.extend(m.session.offers.get(i).map(|o| o.result.clone()));
                }
                Event::LevelUp(_) => {
                    if let Some(mob) = self.mobs.as_mut().and_then(|ms| ms.list.iter_mut().find(|x| x.id == id)) {
                        mob.add_effect("minecraft:regeneration", 200, 0);
                    }
                }
                _ => {}
            }
        }
        if villager && let Some(mob) = self.mobs.as_mut().and_then(|ms| ms.list.iter_mut().find(|x| x.id == id)) {
            mob.extra.variant3 = level.clamp(1, 5) as u8;
        }
        // `TradeTrigger`, for each trade made
        if let Some(p) = player {
            for r in traded {
                let it = crate::advance::item_view(&r);
                let v = crate::advance::entity_view(villager_kind, origin);
                self.adv_with(p, |a, w, me| a.traded(me, &v, &it, w));
            }
        }
    }

    /// `Villager.setTradingPlayer(null)`: the offers, experience and level
    /// back on the mob, the borrowed sequences back to the world.
    pub fn merchant_closed(&mut self, c: &mut crate::container::Container, player: Option<&Player>) {
        self.merchant_events(c, player);
        let Some(m) = c.merchant.as_mut() else { return };
        for (id, r) in std::mem::take(&mut m.session.sequences) {
            self.trade_sequences.give_back(id, r);
        }
        let Some(mob) = self.mobs.as_mut().and_then(|ms| ms.list.iter_mut().find(|x| x.id == m.mob)) else { return };
        if m.session.villager {
            mob.extra.variant3 = m.session.level.clamp(1, 5) as u8;
        }
        mob.extra.flag2 = false;
        mob.random = m.session.random.clone();
        mob.ambient_timer = m.session.ambient_sound_time;
        let t = mob.extra.trade.get_or_insert_default();
        t.xp = m.session.xp;
        t.offers = m.session.offers.clone();
    }

    /// `BaseSpawner.serverTick` for the spawners near the player (within its
    /// `requiredPlayerRange`, 16): every `spawnDelay` (200-799 ticks, 20 at
    /// first) up to `spawnCount` (4) mobs within `spawnRange` (4) of it, while
    /// fewer than `maxNearbyEntities` (6) of its kind are around.
    fn tick_spawners(&mut self, player: &mut Player) {
        if self.storage.spawners.is_empty() || self.mobs.is_none() || !self.rules.bool("spawner_blocks_work") {
            return;
        }
        let p = player.motion.position;
        let near: Vec<([i32; 3], String)> = self
            .storage
            .spawners
            .iter()
            .filter(|(b, _)| {
                let d = |a: f64, c: i32| a - (f64::from(c) + 0.5);
                d(p.x, b[0]).powi(2) + d(p.y, b[1]).powi(2) + d(p.z, b[2]).powi(2) < 16.0 * 16.0
            })
            .map(|(b, id)| (*b, id.clone()))
            .collect();
        for (b, id) in near {
            // the block is still a spawner
            if player.state_name(player.world.block(b[0], b[1], b[2]).0) != "minecraft:spawner" {
                self.storage.spawners.remove(&b);
                continue;
            }
            let delay = self.spawn_delays.entry(b).or_insert(20);
            if *delay > 0 {
                *delay -= 1;
                continue;
            }
            fn air(player: &Player, x: i32, y: i32, z: i32) -> bool {
                player.state_name(player.world.block(x, y, z).0).ends_with("air")
            }
            // where each of the 4 would go
            let mut spots = Vec::new();
            let mut new_delay = 0;
            if let Some(m) = self.mobs.as_mut() {
                use horizon_core::random::RandomSource;
                let r = &mut m.random;
                for _ in 0..4 {
                    let x = f64::from(b[0]) + (r.next_double() - r.next_double()) * 4.0 + 0.5;
                    let y = f64::from(b[1] + r.next_int_bound(3).unwrap_or(0) - 1);
                    let z = f64::from(b[2]) + (r.next_double() - r.next_double()) * 4.0 + 0.5;
                    spots.push([x, y, z]);
                }
                new_delay = 200 + r.next_int_bound(600).unwrap_or(0);
            }
            let kind = if id.contains(':') { id.clone() } else { format!("minecraft:{id}") };
            let mut spawned = false;
            for at in spots {
                // free where it stands (`noCollision`), as the spawner checks
                let (x, y, z) = (at[0].floor() as i32, at[1] as i32, at[2].floor() as i32);
                if !air(player, x, y, z) || !air(player, x, y + 1, z) || air(player, x, y - 1, z) {
                    continue;
                }
                let crowded = self.mobs.as_ref().is_some_and(|m| {
                    m.list
                        .iter()
                        .filter(|o| !o.removed && o.kind.id == kind && (o.position.x - f64::from(b[0])).abs() <= 4.5 && (o.position.y - f64::from(b[1])).abs() <= 1.5 && (o.position.z - f64::from(b[2])).abs() <= 4.5)
                        .count()
                        >= 6
                });
                if crowded {
                    break;
                }
                let made = self.with_mobs(player, |m, env| {
                    let facts = m.biome_facts(&env.player.world, env.biomes, x, y, z);
                    m.spawn(&kind, at, false, &facts)
                });
                spawned |= made.flatten().is_some();
            }
            if let Some(d) = self.spawn_delays.get_mut(&b) {
                // a spawn (or a full place) draws the next delay; nothing: tried again
                *d = if spawned { new_delay } else { 1 };
            }
        }
    }

    /// The furnaces' tick (`AbstractFurnaceBlockEntity.serverTick`), their
    /// `lit` state set as they light and go out.
    pub fn tick_storage(&mut self, player: &mut Player, meshes: &mut Vec<SectionMesh>) {
        let world = &player.world;
        let lit = self.storage.tick(&self.db, &|p| world.loaded(p[0], p[2]));
        if lit.is_empty() {
            return;
        }
        let reg = player.registry();
        let mut changed = Vec::new();
        for (p, on) in lit {
            let Some(mut st) = reg.state(player.world.block(p[0], p[1], p[2])).cloned() else { continue };
            if st.properties.get("lit").is_none() {
                continue;
            }
            st.properties.insert("lit".into(), if on { "true" } else { "false" }.into());
            if let Some(id) = reg.id(&st)
                && player.world.set(p[0], p[1], p[2], id).is_ok()
            {
                changed.push(p);
            }
        }
        self.apply(player, meshes, &changed, Vec::new());
    }

    /// The cushions, drawn with the entity textures and their model.
    pub fn draw_cushions(&mut self, player: &Player, r: &mut crate::raster::Raster, cam: &crate::raster::Camera) {
        if self.cushions.list.is_empty() {
            return;
        }
        let Some(m) = self.mobs.as_mut() else { return };
        let Some(model) = m.models.get(crate::mobs::CUSHION_MODEL).cloned() else { return };
        let mut quads = std::mem::take(&mut m.quads);
        self.cushions.draw(&model, r, cam, player, &mut m.textures, &mut quads);
        m.quads = quads;
    }

    /// The paintings, drawn with the entity textures.
    pub fn draw_paintings(&mut self, player: &Player, r: &mut crate::raster::Raster, cam: &crate::raster::Camera) {
        if self.paintings.list.is_empty() {
            return;
        }
        let Some(m) = self.mobs.as_mut() else { return };
        let mut quads = std::mem::take(&mut m.quads);
        self.paintings.draw(r, cam, player, &mut m.textures, &mut quads);
        m.quads = quads;
    }

    pub fn draw_tnt(&mut self, player: &Player, r: &mut crate::raster::Raster, atlas: &crate::atlas::Atlas, cam: &crate::raster::Camera, partial: f64) {
        // FallingBlockRenderer: the block's model where it is
        for f in &self.falling {
            let centre = f.centre(partial);
            let light = player.world.light(centre[0].floor() as i32, centre[1].floor() as i32, centre[2].floor() as i32);
            let mesh = self.models.entity_mesh(f.state, centre, 1.0, light, false);
            r.entity(atlas, &mesh, cam);
        }
        let Some(state) = player.default_state("minecraft:tnt") else { return };
        for t in &self.tnt {
            let (centre, scale, lit) = t.look(partial);
            let light = player.world.light(centre[0].floor() as i32, centre[1].floor() as i32, centre[2].floor() as i32);
            let mesh = self.models.entity_mesh(state, centre, scale, light, lit);
            r.entity(atlas, &mesh, cam);
        }
    }

    /// `CarvedPumpkinBlock.trySpawnGolem` and `WitherSkullBlock.checkSpawn`
    /// (game/golems.rs, game/wither.rs) for the block just placed at `at`: a
    /// carved pumpkin or jack o'lantern on two snow blocks makes a snow
    /// golem, on a T of iron blocks an iron golem; three wither skeleton
    /// skulls on a T of soul sand or soul soil (not in Peaceful) a wither.
    /// The pattern's blocks clear (with their crumbs) and the mob appears.
    fn check_built(&mut self, player: &mut Player, at: [i32; 3], changed: &mut Vec<[i32; 3]>, events: &mut Vec<LevelEvent>) {
        use horizon_motion_core::block_pattern::{IRON_GOLEM_FULL, SNOW_GOLEM_FULL, WITHER_FULL};
        let name = |p: [i32; 3]| player.state_name(player.world.block(p[0], p[1], p[2]).0);
        let placed = name(at);
        let air = |p: [i32; 3]| matches!(name(p).as_str(), "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air");
        let head = |p: [i32; 3]| matches!(name(p).as_str(), "minecraft:carved_pumpkin" | "minecraft:jack_o_lantern");
        let skull = |p: [i32; 3]| matches!(name(p).as_str(), "minecraft:wither_skeleton_skull" | "minecraft:wither_skeleton_wall_skull");
        let difficulty = self.mobs.as_ref().map_or(2, |m| m.difficulty);
        // (kind, cleared cells, where it stands, yaw)
        let built = if head(at) {
            if let Some(m) = SNOW_GOLEM_FULL.find(at, |c, p| if c == '^' { head(p) } else { name(p) == "minecraft:snow_block" }) {
                let b = m.block(0, 2, 0);
                Some(("minecraft:snow_golem", m.front_cells(), [f64::from(b[0]) + 0.5, f64::from(b[1]) + 0.05, f64::from(b[2]) + 0.5], 0.0))
            } else {
                IRON_GOLEM_FULL
                    .find(at, |c, p| match c {
                        '^' => head(p),
                        '#' => name(p) == "minecraft:iron_block",
                        _ => air(p),
                    })
                    .map(|m| {
                        let b = m.block(1, 2, 0);
                        ("minecraft:iron_golem", m.front_cells(), [f64::from(b[0]) + 0.5, f64::from(b[1]) + 0.05, f64::from(b[2]) + 0.5], 0.0)
                    })
            }
        } else if skull(at) && difficulty != 0 {
            WITHER_FULL
                .find(at, |c, p| match c {
                    '^' => skull(p),
                    '#' => matches!(name(p).as_str(), "minecraft:soul_sand" | "minecraft:soul_soil"),
                    _ => air(p),
                })
                .map(|m| {
                    let b = m.block(1, 2, 0);
                    let yaw = if matches!(m.forwards, horizon_core::geometry::Direction::West | horizon_core::geometry::Direction::East) { 0.0 } else { 90.0 };
                    ("minecraft:wither", m.front_cells(), [f64::from(b[0]) + 0.5, f64::from(b[1]) + 0.55, f64::from(b[2]) + 0.5], yaw)
                })
        } else {
            None
        };
        let _ = placed;
        let Some((kind, cells, stand, yaw)) = built else { return };
        // clearPatternBlocks: each cell air, with its destroy event (2001)
        if let Some(level) = self.level.as_mut() {
            for &p in &cells {
                let state = player.world.block(p[0], p[1], p[2]).0;
                level.set_block(&mut player.world, p, self.air, changed, events);
                events.push(LevelEvent::LevelEvent { id: 2001, pos: horizon_core::position::BlockPos::new(p[0], p[1], p[2]), data: state as i32 });
            }
        }
        // EntityType.create(TRIGGERED) and snapTo
        self.with_mobs(player, |m, env| {
            let facts = m.biome_facts(&env.player.world, env.biomes, stand[0].floor() as i32, stand[1].floor() as i32, stand[2].floor() as i32);
            let Some(id) = m.spawn(kind, stand, true, &facts) else { return };
            if let Some(b) = m.list.iter_mut().find(|b| b.id == id) {
                for y in [&mut b.yaw, &mut b.previous_yaw, &mut b.body_yaw, &mut b.previous_body_yaw, &mut b.head_yaw, &mut b.previous_head_yaw] {
                    *y = yaw;
                }
                match kind {
                    // setPlayerCreated(true)
                    "minecraft:iron_golem" => b.extra.player_created = true,
                    "minecraft:wither" => horizon_motion_core::mobs::wither::make_invulnerable(b),
                    _ => {}
                }
            }
        });
    }

    /// `anvil_used` (`AnvilMenu.onTake`'s level part): outside creative a 12%
    /// chance (`AnvilBlock.damage`) to wear the anvil a stage, or break a
    /// damaged one.
    pub fn anvil_used(&mut self, player: &mut Player, meshes: &mut Vec<SectionMesh>, pos: [i32; 3], creative: bool) {
        use horizon_core::random::RandomSource;
        let state = player.world.block(pos[0], pos[1], pos[2]).0;
        let name = player.state_name(state);
        if creative || player.world.random.next_float() >= 0.12 {
            return;
        }
        let next = match name.as_str() {
            "minecraft:anvil" => player.default_state("minecraft:chipped_anvil").and_then(|s| player.state_prop(state, "facing").and_then(|f| player.state_with(s, "facing", f))),
            "minecraft:chipped_anvil" => player.default_state("minecraft:damaged_anvil").and_then(|s| player.state_prop(state, "facing").and_then(|f| player.state_with(s, "facing", f))),
            "minecraft:damaged_anvil" => Some(self.air),
            _ => None,
        };
        if let Some(next) = next {
            let _ = player.world.set(pos[0], pos[1], pos[2], horizon_world::registry::BlockStateId(next));
            self.edits.0.insert(pos, next);
            self.apply(player, meshes, &[pos], Vec::new());
        }
    }

    /// `dye_color_mix_in_recipes` for every two dyes: what crafting them
    /// together makes, when that is a dye (a marker entry when none mix).
    fn dye_mixes(&self) -> std::collections::HashMap<(u8, u8), u8> {
        const DYES: [&str; 16] = ["white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "light_gray", "cyan", "purple", "blue", "brown", "green", "red", "black"];
        let mut mixes = std::collections::HashMap::new();
        mixes.insert((255, 255), 255);
        let ids: Vec<Option<u16>> = DYES.iter().map(|d| self.db.item(&format!("minecraft:{d}_dye"))).collect();
        for a in 0..16u8 {
            for b in 0..16u8 {
                let (Some(x), Some(y)) = (ids[a as usize], ids[b as usize]) else { continue };
                let grid = [Some(Stack::new(x, 1)), Some(Stack::new(y, 1)), None, None];
                if let Some(r) = self.db.craft(&grid, 2)
                    && let Some(c) = ids.iter().position(|i| *i == Some(r.item))
                {
                    mixes.insert((a, b), c as u8);
                }
            }
        }
        mixes
    }

    /// The blocks the mobs wear and carry (`Mobs::worn_blocks`), as block models.
    pub fn draw_mob_blocks(&mut self, player: &Player, r: &mut crate::raster::Raster, atlas: &crate::atlas::Atlas, cam: &crate::raster::Camera, partial: f64) {
        let camera = [f64::from(cam.x) / 256.0, f64::from(cam.y) / 256.0, f64::from(cam.z) / 256.0];
        // the ender dragon, its beam and fireballs
        if let (Some(f), Some(m)) = (self.dragon.as_ref(), self.mobs.as_mut())
            && let Some(model) = m.models.get(crate::mobs::DRAGON_MODEL)
        {
            f.draw(r, cam, &mut m.textures, &mut m.quads, model, &m.carts.crystals, partial as f32);
        }
        // the minecarts with their display blocks, and the end crystals
        if let (Some(m), Some(d)) = (self.mobs.as_mut(), self.drops.as_ref())
            && (!m.carts.list.is_empty() || !m.carts.crystals.is_empty())
        {
            let w = crate::carts::CartWorld { world: &player.world, registry: player.registry(), facts: &d.facts, collisions: player.collisions() };
            let m = &mut *m;
            m.carts.draw(&w, r, cam, &mut m.textures, &mut m.quads, partial as f32);
            for (state, t, light, white) in m.carts.display_blocks(&w, cam, partial as f32, f64::from(r.view)) {
                let mesh = self.models.matrix_mesh(state, t, camera, light, white);
                r.entity(atlas, &mesh, cam);
            }
        }
        let Some(m) = self.mobs.as_ref() else { return };
        for w in m.worn_blocks(cam, &player.world, partial as f32, f64::from(r.view)) {
            let state = match w.block {
                Ok(name) => match player.default_state(name) {
                    Some(s) => s,
                    None => continue,
                },
                Err(state) => state,
            };
            let mesh = self.models.matrix_mesh(state, w.t, camera, w.light, w.hurt);
            r.entity(atlas, &mesh, cam);
        }
    }

    /// The dragon fight's tick (dragon.rs), and what it asks of the level
    /// and the player.
    fn tick_dragon(&mut self, player: &mut Player, meshes: &mut Vec<SectionMesh>, creative: bool) {
        use horizon_core::geometry::{Aabb, Vec3};
        let (Some(fight), Some(d)) = (self.dragon.as_mut(), self.drops.as_ref()) else { return };
        let no_tags = std::collections::HashMap::new();
        let (tags, crystals, peaceful, drops): (&std::collections::HashMap<String, std::collections::HashSet<String>>, &[crate::carts::Crystal], bool, bool) = match self.mobs.as_ref() {
            Some(m) => (&m.block_tags, &m.carts.crystals, m.difficulty == 0, m.mob_drops),
            None => (&no_tags, &[], false, true),
        };
        let (lo, hi) = player.bounds();
        let view = crate::dragon::PlayerView {
            position: player.motion.position,
            bounds: Aabb::new(Vec3::new(lo[0], lo[1], lo[2]), Vec3::new(hi[0], hi[1], hi[2])),
            alive: player.motion.health.health() > 0.0,
            creative,
        };
        let ctx = crate::dragon::Ctx { world: &player.world, facts: &d.facts, tags, crystals, player: view, peaceful, griefing: self.rules.bool("mob_griefing"), drops };
        let fx = fight.tick(&ctx);
        let mut sets = Vec::new();
        for f in fx {
            match f {
                crate::dragon::Fx::Hurt(kind, amount, from) => {
                    if creative {
                        continue;
                    }
                    player.attacker = Some("minecraft:ender_dragon".into());
                    if let Some(o) = player.hurt_caused_by(kind, amount, true, 0)
                        && o.hurt
                        && o.knockback
                        && let Some(from) = from
                    {
                        // knocked back 0.4 away from the dragon
                        let p = &player.motion;
                        let (xd, zd) = (from[0] - p.position.x, from[2] - p.position.z);
                        let yaw = p.yaw;
                        player.motion.health.indicate_damage(xd, zd, yaw);
                        let l = (xd * xd + zd * zd).sqrt().max(1e-4);
                        let v = player.motion.velocity;
                        let ground = player.motion.ground.on_ground;
                        player.motion.velocity = Vec3::new(v.x / 2.0 - xd / l * 0.4, if ground { (v.y / 2.0 + 0.4).min(0.4) } else { v.y }, v.z / 2.0 - zd / l * 0.4);
                    }
                }
                crate::dragon::Fx::Push(push, hurt) => {
                    let v = player.motion.velocity;
                    player.motion.velocity = Vec3::new(v.x + push.x, v.y + push.y, v.z + push.z);
                    if hurt && !creative {
                        player.attacker = Some("minecraft:ender_dragon".into());
                        let _ = player.hurt_caused_by("minecraft:mob_attack", 5.0, true, 0);
                    }
                }
                crate::dragon::Fx::Set(p, name, prop) => {
                    let Some(mut s) = player.default_state(name) else { continue };
                    if let Some((k, v)) = prop {
                        s = player.state_with(s, k, v).unwrap_or(s);
                    }
                    // the last write to a place wins (the podium's pillar over its ring)
                    sets.retain(|(q, _)| *q != p);
                    sets.push((p, s));
                }
                crate::dragon::Fx::Orbs(at, n) => self.xp.award(at, n),
                crate::dragon::Fx::Particle(ty, at, v) => {
                    if let Some(p) = self.particles.as_mut() {
                        p.add(ty, at, v);
                    }
                }
                crate::dragon::Fx::Crystals(list) => {
                    if let Some(m) = self.mobs.as_mut() {
                        for at in list {
                            if !m.carts.crystals.iter().any(|c| (c.position.x - at[0]).abs() < 0.5 && (c.position.y - at[1]).abs() < 0.5 && (c.position.z - at[2]).abs() < 0.5) {
                                m.carts.crystals.push(crate::carts::Crystal { position: Vec3::new(at[0], at[1], at[2]), show_bottom: true, time: 0 });
                            }
                        }
                    }
                }
                crate::dragon::Fx::Killed(at) => {
                    if let Some(m) = self.mobs.as_mut() {
                        m.player_kills.push(("minecraft:ender_dragon".into(), at));
                    }
                }
            }
        }
        sets.retain(|&(p, s)| player.world.loaded(p[0], p[2]) && player.world.block(p[0], p[1], p[2]).0 != s);
        if !sets.is_empty() {
            self.set_blocks(player, meshes, &sets);
        }
    }

    /// `Player.attack` on a part of the dragon: the weapon's damage by the
    /// attack strength, the critical hit, Sharpness.
    fn attack_dragon(&mut self, player: &mut Player, part: usize) {
        let held = self.inv.selected().map(|s| self.db.stack(s));
        let (damage, speed) = self.mobs.as_ref().map_or((1.0, horizon_motion_core::attack_strength::BASE_ATTACK_SPEED), |m| m.weapon(held.as_ref().map(|h| &*h.item)));
        let delay = horizon_motion_core::attack_strength::delay(speed);
        let scale = ((self.attack_ticks as f32 + 0.5) / delay).clamp(0.0, 1.0);
        let mut amount = damage * (0.2 + scale * scale * 0.8);
        let p = &player.motion;
        if scale > 0.9 && !p.ground.on_ground && p.fall_distance > 0.0 && !p.fluids.was_touching_water && !p.sprinting {
            amount *= 1.5;
        }
        let sharpness = held.as_ref().and_then(|h| h.enchantments().iter().find(|(e, _)| &**e == "minecraft:sharpness").map(|(_, l)| *l)).unwrap_or(0);
        if sharpness > 0 {
            amount += (0.5 * sharpness as f32 + 0.5) * scale;
        }
        let landed = self.dragon.as_mut().is_some_and(|f| f.hit(part, amount, false) == crate::dragon::Hurt::Landed);
        if landed && let Some(m) = self.mobs.as_mut() {
            m.damage_dealt += amount;
        }
    }

    /// `ItemUtils.createFilledResult`: the filled item replaces one of the
    /// held stack (into the inventory when more are left); creative keeps
    /// the stack and adds the filled one unless the inventory has it.
    fn filled_result(&mut self, filled: &str, creative: bool) {
        let Some(item) = self.db.item(filled) else { return };
        let new = Stack::new(item, 1);
        if creative {
            if !self.inv.slots.iter().flatten().any(|s| s.item == item) {
                let _ = self.inv.add(&self.db, new);
            }
            return;
        }
        let sel = self.inv.selected;
        match &mut self.inv.slots[sel] {
            Some(s) if s.count > 1 => {
                s.count -= 1;
                if let Some(left) = self.inv.add(&self.db, new)
                    && let Some(d) = self.drops.as_mut()
                {
                    d.pop([0, 0, 0], filled, u32::from(left.count));
                }
            }
            slot => *slot = Some(new),
        }
    }

    /// The simulation's writes into the meshes and the edit log; its drops
    /// (`Block.dropResources`: a torch whose wall went) into the inventory.
    /// `/setblock` and `/fill`: the states set where loaded, kept as edits,
    /// relit and remeshed once. How many changed.
    pub fn set_blocks(&mut self, player: &mut Player, meshes: &mut Vec<SectionMesh>, list: &[([i32; 3], u32)]) -> usize {
        let (mut changed, mut events) = (Vec::new(), Vec::new());
        let mut n = 0;
        for &(p, state) in list {
            if !player.world.loaded(p[0], p[2]) {
                continue;
            }
            // through the block simulation when there is one: the neighbours
            // update and the block's own ticks start (sand falls, water flows)
            let set = match self.level.as_mut() {
                Some(level) => level.set_block(&mut player.world, p, state, &mut changed, &mut events),
                None => player.world.set(p[0], p[1], p[2], horizon_world::registry::BlockStateId(state)).is_ok(),
            };
            if set {
                changed.push(p);
                n += 1;
            }
        }
        self.apply(player, meshes, &changed, events);
        n
    }

    fn apply(&mut self, player: &mut Player, meshes: &mut Vec<SectionMesh>, changed: &[[i32; 3]], events: Vec<LevelEvent>) {
        // a holder broken or replaced: what it held drops
        // (`Containers.dropContents` from `BlockBehaviour.affectNeighborsAfterRemoval`)
        for &p in changed {
            // a structure's container broken before it was opened: its loot
            // drops (not suspicious sand's or gravel's: that loot is brushed out)
            if self.storage.loot.get(&p).is_some_and(|(t, _)| !t.contains("archaeology/")) {
                let name = player.state_name(player.world.block(p[0], p[1], p[2]).0);
                if crate::storage::Holder::of(&name).is_none()
                    && let Some((table, seed)) = self.storage.loot.remove(&p)
                {
                    self.storage.unpacked.insert(p);
                    let mut random = horizon_core::random::LegacyRandom::new(seed);
                    for s in self.fill_loot(&table, &mut random, 27).into_iter().flatten() {
                        if let Some(d) = self.drops.as_mut() {
                            let stack = self.db.stack(s);
                            d.drop_on_death(stack, [f64::from(p[0]) + 0.5, f64::from(p[1]) + 0.5, f64::from(p[2]) + 0.5]);
                        }
                    }
                }
            }
            if self.storage.map.contains_key(&p) {
                let name = player.state_name(player.world.block(p[0], p[1], p[2]).0);
                if crate::storage::Holder::of(&name).is_none() {
                    for s in self.storage.remove(p) {
                        if let Some(d) = self.drops.as_mut() {
                            let stack = self.db.stack(s);
                            d.drop_on_death(stack, [f64::from(p[0]) + 0.5, f64::from(p[1]) + 0.5, f64::from(p[2]) + 0.5]);
                        }
                    }
                }
            }
        }
        if !changed.is_empty() {
            self.models.remesh(&mut player.world, meshes, changed);
            for &p in changed {
                if player.world.loaded(p[0], p[2]) {
                    self.edits.0.insert(p, player.world.block(p[0], p[1], p[2]).0);
                }
            }
        }
        for event in events {
            // TntBlock.prime: the block went, a PrimedTnt with an 80-tick fuse comes
            // LevelEventHandler 2001 (`addDestroyBlockEffect`): the block's crumbs
            if let LevelEvent::LevelEvent { id: 2001, pos, data } = event {
                if let Some(p) = self.particles.as_mut() {
                    p.destroy(&mut self.models, player, [pos.x, pos.y, pos.z], data as u32);
                }
                continue;
            }
            // FallingBlockEntity.fall: the block went; the entity falls from there
            if let LevelEvent::FallingBlock { pos, state, hurt_per_distance } = event {
                let name = Self::block_name(player, state.0);
                self.falling.push(crate::falling::Falling::new([pos.x, pos.y, pos.z], state.0, &name, hurt_per_distance));
                continue;
            }
            if let LevelEvent::PrimeTnt { pos, rot } = event {
                // `TntBlock.prime`: not while tnt_explodes is off
                if self.rules.bool("tnt_explodes") {
                    self.tnt.push(crate::tnt::PrimedTnt::new([pos.x, pos.y, pos.z], rot, 80));
                }
                continue;
            }
            if let LevelEvent::DropResources { state, pos } = event {
                let name = Self::block_name(player, state.0);
                let (drops, harvest) = self.db.drops(state.0, &name, false);
                if harvest {
                    self.give([pos.x, pos.y, pos.z], drops);
                }
            }
        }
    }

    /// `LevelRenderer`'s crack on the block being broken: destroy stage
    /// `(int) (progress * 10)`, at most 9, once there is any progress.
    pub fn draw_crack(&mut self, player: &Player, r: &mut crate::raster::Raster, atlas: &crate::atlas::Atlas, cam: &crate::raster::Camera) {
        let Some((at, progress)) = self.breaking else { return };
        if progress <= 0.0 {
            return;
        }
        let layer = self.models.destroy[((progress * 10.0) as usize).min(9)];
        if layer == u16::MAX {
            return;
        }
        let state = player.world.block(at[0], at[1], at[2]).0;
        let mesh = self.models.crack_mesh(state, at, layer);
        r.crack(atlas, &mesh, cam);
    }

    /// The block under the crosshair and its outline shape (`getShape`), for
    /// the selection box.
    pub fn outline(&mut self, player: &Player) -> Option<([i32; 3], std::rc::Rc<crate::blocks::Shape>)> {
        let (b, _) = self.target?;
        let state = player.world.block(b[0], b[1], b[2]).0;
        Some((b, self.models.shape(state)))
    }

    /// How far the block being broken is (0..1).
    pub fn progress(&self) -> Option<f32> {
        self.breaking.map(|(_, p)| p)
    }
}

/// The chunks around the player as they walk: those out of the window go
/// (their meshes, scheduled ticks and dropped items with them), and the
/// nearest missing one of the area comes in from flash, one a frame, with
/// the player's changes to it.
/// What one `stream` call did, for the log: the chunks it finished, each
/// with its ms (blocks, light, meshes, inflating, edits, from its start to
/// done), the chunks let go, and its own time.
pub struct Streamed {
    pub done: Vec<((i32, i32), [u32; 6])>,
    pub dropped: usize,
    pub ms: u32,
}

/// Per frame, the time the chunks coming in may take (one chunk is read a
/// step at a time over several frames, as NumBlocks makes one a frame).
const STREAM_BUDGET_MS: u128 = 20;
/// Nearer than this (blocks) to a chunk that isn't in, it is read in whole
/// at once: the player never walks into one that is missing.
const URGENT_BLOCKS: f64 = 6.0;

pub fn stream(scene: &mut crate::scene::Scene, player: &mut Player, inter: &mut Interact) -> Result<Streamed, Error> {
    let out = if scene.endless.is_some() { stream_endless(scene, player, inter, false)? } else { stream_stored(scene, player, inter)? };
    sync_simulation(player, inter);
    Ok(out)
}

/// Simulation Distance: the block simulation has the loaded chunks that
/// many around the player, no others (`ChunkMap`'s ticking chunks).
fn sync_simulation(player: &Player, inter: &mut Interact) {
    let Some(level) = inter.level.as_mut() else { return };
    let p = player.motion.position;
    let (cx, cz) = ((p.x.floor() as i32).div_euclid(16), (p.z.floor() as i32).div_euclid(16));
    let s = inter.simulation.max(1);
    let wanted = |&(x, z): &(i32, i32)| (x - cx).abs() <= s && (z - cz).abs() <= s;
    let gone: Vec<(i32, i32)> = inter.simulated.iter().copied().filter(|c| !wanted(c) || !player.world.chunks.contains_key(c)).collect();
    for (x, z) in gone {
        level.remove_chunk(x, z);
        inter.simulated.remove(&(x, z));
    }
    for &c in player.world.chunks.keys() {
        if wanted(&c) && inter.simulated.insert(c) {
            level.add_chunk(c.0, c.1);
        }
    }
}

/// Multiplayer: the server's copy of a chunk changed as a whole (its light):
/// let go, so it is asked for and made again.
pub fn net_forget(scene: &mut crate::scene::Scene, player: &mut Player, inter: &mut Interact, x: i32, z: i32) {
    if !player.world.chunks.contains_key(&(x, z)) {
        return;
    }
    unload(scene, player, inter, x, z);
    if let Some(e) = scene.endless.as_mut() {
        e.surface.remove(&(x, z));
        e.meshed.retain(|o| o[0].div_euclid(16) != x || o[2].div_euclid(16) != z);
    }
}

impl Interact {
    /// Multiplayer: a block as the server has it (`ClientboundBlockUpdatePacket`).
    pub fn net_block(&mut self, player: &mut Player, meshes: &mut Vec<SectionMesh>, p: [i32; 3], state: u32) {
        if !player.world.loaded(p[0], p[2]) || player.world.block(p[0], p[1], p[2]).0 == state {
            return;
        }
        let _ = self.models.set_block(&mut player.world, meshes, p, state);
    }
}

/// A chunk let go: its blocks, meshes, occlusion and the entities in it.
fn unload(scene: &mut crate::scene::Scene, player: &mut Player, inter: &mut Interact, x: i32, z: i32) {
    player.world.chunks.remove(&(x, z));
    scene.occlusion.remove_column(x, z);
    scene.meshes.retain(|m| m.origin[0].div_euclid(16) != x || m.origin[2].div_euclid(16) != z);
    let outside = |p: horizon_core::geometry::Vec3| (p.x.floor() as i32).div_euclid(16) == x && (p.z.floor() as i32).div_euclid(16) == z;
    if let Some(d) = inter.drops.as_mut() {
        d.items.retain(|e| !outside(e.position));
    }
    inter.tnt.retain(|t| !outside(t.position));
    if let Some(a) = inter.ambient.as_mut() {
        a.chunk_unloaded(x, z);
    }
    inter.arrows.retain(|a| !outside(a.position));
    let registry = player.registry();
    if let Some(m) = inter.mobs.as_mut() {
        m.chunk_unloaded(x, z, Some(registry));
    }
}

/// An endless world's land as the player goes, NumBlocks' way: the chunks
/// `radius` + 1 around made (a moment each, `endless::Generator`), those
/// `radius` around meshed a section at a time, only the sections near the
/// player's height; what falls behind let go. Nearest first, within a time
/// budget a frame, except what the player is about to reach. `all`: until
/// nothing is left (opening the world).
#[allow(non_snake_case)]
pub fn stream_endless(scene: &mut crate::scene::Scene, player: &mut Player, inter: &mut Interact, all: bool) -> Result<Streamed, Error> {
    // the sections meshed above and below the player's: the Nether's caves
    // have many more faces than the land, and its fog hides past one
    let ABOVE_BELOW = if scene.endless.as_ref().is_some_and(|e| e.nether.is_some()) { 1 } else { crate::endless::ABOVE_BELOW };
    let frame = std::time::Instant::now();
    let mut out = Streamed { done: Vec::new(), dropped: 0, ms: 0 };
    // what the structures of the chunks made before left (loot, spawners, mobs)
    if let Some(e) = scene.endless.as_mut() {
        if let Some(st) = e.structures.as_mut() {
            st.tick();
        }
        for (c, placed) in std::mem::take(&mut e.placed) {
            inter.structures_placed(player, c, placed);
        }
    }
    let p = player.motion.position;
    let (cx, cz) = ((p.x.floor() as i32).div_euclid(16), (p.z.floor() as i32).div_euclid(16));
    let psy = (p.y.floor() as i32).div_euclid(16);
    let r = scene.endless.as_ref().map_or(1, |e| e.radius);
    // the chunks made: the ring past those shown too (their faces and light
    // at the edge), but in the Nether only those shown (a Nether chunk holds
    // ~100 KB: the ring of 16 more did not fit the calculator); an edge
    // section is meshed again once the chunk beside it comes
    let in_nether = scene.endless.as_ref().is_some_and(|e| e.nether.is_some());
    let made = if in_nether { r } else { r + 1 };
    // behind: chunks past the made ring, meshes past the shown ones or the height
    let gone: Vec<(i32, i32)> = player.world.chunks.keys().copied().filter(|&(x, z)| (x - cx).abs() > made || (z - cz).abs() > made).collect();
    out.dropped = gone.len();
    for (x, z) in gone {
        unload(scene, player, inter, x, z);
        if let Some(e) = scene.endless.as_mut() {
            e.surface.remove(&(x, z));
        }
    }
    // the sections kept: those of the chunks shown, near the player's height
    // or the chunk's surface
    let empty = std::collections::HashMap::new();
    let surface = scene.endless.as_ref().map_or(&empty, |e| &e.surface);
    let wanted = |o: &[i32; 3], slack: i32| {
        let (x, sy, z) = (o[0].div_euclid(16), o[1].div_euclid(16), o[2].div_euclid(16));
        let top = surface.get(&(x, z)).is_some_and(|&(lo, hi)| (lo..=hi).contains(&sy));
        (x - cx).abs() <= r && (z - cz).abs() <= r && ((sy - psy).abs() <= ABOVE_BELOW + slack || top)
    };
    let far: Vec<[i32; 3]> = scene.endless.as_ref().map_or(Vec::new(), |e| e.meshed.iter().copied().filter(|o| !wanted(o, 1)).collect());
    let gone_meshes = scene.meshes.iter().any(|m| !wanted(&m.origin, 1));
    if gone_meshes {
        let keep: Vec<bool> = scene.meshes.iter().map(|m| wanted(&m.origin, 1)).collect();
        let mut k = keep.iter();
        scene.meshes.retain(|_| *k.next().unwrap());
    }
    if let Some(e) = scene.endless.as_mut() {
        for o in far {
            e.meshed.remove(&o);
        }
    }
    let near = |x: i32, z: i32| {
        let gap = |q: f64, c: i32| (f64::from(c * 16) - q).max(q - f64::from(c * 16 + 16)).max(0.0);
        gap(p.x, x).max(gap(p.z, z))
    };
    loop {
        let Some(e) = scene.endless.as_mut() else { break };
        // a chunk to make: the nearest missing one
        let mut missing = (cz - made..=cz + made)
            .flat_map(|z| (cx - made..=cx + made).map(move |x| (x, z)))
            .filter(|&(x, z)| !player.world.chunks.contains_key(&(x, z)))
            .min_by_key(|&(x, z)| (x - cx).abs().max((z - cz).abs()) * 64 + (x - cx).abs() + (z - cz).abs());
        // multiplayer: the nearest missing one the server has sent; the
        // nearest others asked for
        let mut from_net = None;
        if let Some(nw) = e.net.as_mut() {
            let mut order: Vec<(i32, i32)> = (cz - made..=cz + made)
                .flat_map(|z| (cx - made..=cx + made).map(move |x| (x, z)))
                .filter(|&(x, z)| !player.world.chunks.contains_key(&(x, z)))
                .collect();
            order.sort_by_key(|&(x, z)| (x - cx).abs().max((z - cz).abs()) * 64 + (x - cx).abs() + (z - cz).abs());
            missing = order.iter().copied().find(|c| nw.chunks.contains_key(c));
            nw.want = order.iter().copied().filter(|c| !nw.chunks.contains_key(c)).take(6).collect();
            if let Some(c) = missing {
                from_net = nw.chunks.remove(&c).map(|data| (data, nw.biome_map.clone()));
            }
        }
        let urgent;
        if let Some((x, z)) = missing {
            urgent = near(x, z) < URGENT_BLOCKS;
            let t = std::time::Instant::now();
            let nether = e.nether.is_some();
            let networked = from_net.is_some();
            let (chunk, surface) = match (e.nether.as_mut(), e.end.as_mut()) {
                _ if networked => {
                    let (data, map) = from_net.take().unwrap();
                    match crate::net::chunk(x, z, &data, &map) {
                        Some(c) => c,
                        None => {
                            // a broken record: asked for again
                            continue;
                        }
                    }
                }
                (Some(n), _) => (n.chunk(x, z)?, n.surface()),
                (None, Some(g)) => {
                    let c = g.chunk(x, z)?;
                    // the spikes' crystals of a chunk made now: placed once
                    for at in std::mem::take(&mut g.crystals) {
                        inter.end_crystals.push(at);
                    }
                    (c, g.surface())
                }
                (None, None) => {
                    let mut placed = crate::structures::Placed::default();
                    let chunk = e.generator.chunk_with(x, z, e.structures.as_mut(), &mut placed);
                    let (lo, mut hi) = e.generator.surface(x, z);
                    if let Some(top) = placed.top {
                        hi = hi.max(top.div_euclid(16));
                    }
                    if placed.pieces > 0 || !placed.loot.is_empty() || !placed.entities.is_empty() {
                        e.placed.push(((x, z), placed));
                    }
                    (chunk, (lo, hi))
                }
            };
            e.surface.insert((x, z), surface);
            player.world.chunks.insert((x, z), std::sync::Arc::new(chunk));
            // the Nether's chunks come unlit: lit by the light engine in the world
            if nether {
                inter.models.lighting.light_chunk(&mut player.world, x, z, 0, 136);
                // the sections beside it meshed before it came: again (their faces into it, its light)
                let beside: Vec<[i32; 3]> = e.meshed.iter().copied().filter(|o| {
                    let (ox, oz) = (o[0].div_euclid(16), o[2].div_euclid(16));
                    (ox - x).abs() + (oz - z).abs() == 1
                }).collect();
                for o in beside {
                    e.meshed.remove(&o);
                }
            }
            let made = t.elapsed().as_millis() as u32;
            let t = std::time::Instant::now();
            inter.restore_edits(&mut player.world, &mut scene.meshes, x, z);
            if let Some(a) = inter.ambient.as_mut() {
                a.chunk_loaded(&player.world, x, z);
            }
            // multiplayer: the server's mobs only
            if !networked {
                inter.with_mobs(player, |m, env| m.chunk_loaded(env, x, z));
            }
            out.done.push(((x, z), [made, 0, 0, 0, t.elapsed().as_millis() as u32, made]));
        } else {
            // a section to mesh: the nearest not meshed whose chunk has all
            // its neighbours made, by chunk then height
            let world = &player.world;
            let mut best: Option<([i32; 3], i32)> = None;
            for z in cz - r..=cz + r {
                for x in cx - r..=cx + r {
                    if !in_nether && !(-1..=1).all(|dz| (-1..=1).all(|dx| world.chunks.contains_key(&(x + dx, z + dz)))) {
                        continue;
                    }
                    let Some(c) = world.chunks.get(&(x, z)) else { continue };
                    let (lo, hi) = e.surface.get(&(x, z)).copied().unwrap_or((psy, psy));
                    let near_player = psy - ABOVE_BELOW..=psy + ABOVE_BELOW;
                    for sy in near_player.clone().chain(lo..=hi) {
                        if (lo..=hi).contains(&sy) && near_player.contains(&sy) && sy > psy + ABOVE_BELOW {
                            continue;
                        }
                        let o = [x * 16, sy * 16, z * 16];
                        let s = (sy * 16 - c.min_y()) >> 4;
                        if s < 0 || s as usize >= c.sections.len() || e.meshed.contains(&o) {
                            continue;
                        }
                        let d = ((x - cx).abs().max((z - cz).abs())) * 16 + (sy - psy).abs();
                        if best.is_none_or(|b| d < b.1) {
                            best = Some((o, d));
                        }
                    }
                }
            }
            let Some((o, d)) = best else { break };
            urgent = d <= 1;
            e.meshed.insert(o);
            let c = &player.world.chunks[&(o[0].div_euclid(16), o[2].div_euclid(16))];
            let s = ((o[1] - c.min_y()) >> 4) as usize;
            // an empty section has nothing to show
            if !c.sections[s].is_uniform(0) {
                inter.models.mesh_sections(&player.world, &mut scene.meshes, &[o]);
            }
            scene.occlusion.set(crate::scene::section_key(o), horizon_render_core::mesher::ALL_VISIBLE);
        }
        if !all && !urgent && frame.elapsed().as_millis() >= u128::from(inter.stream_budget_ms) {
            break;
        }
    }
    out.ms = frame.elapsed().as_millis() as u32;
    Ok(out)
}

/// A world of a fixed area: its chunks read from its stores (`Loading`).
fn stream_stored(scene: &mut crate::scene::Scene, player: &mut Player, inter: &mut Interact) -> Result<Streamed, Error> {
    let frame = std::time::Instant::now();
    let mut out = Streamed { done: Vec::new(), dropped: 0, ms: 0 };
    let p = player.motion.position;
    let (cx, cz) = ((p.x.floor() as i32).div_euclid(16), (p.z.floor() as i32).div_euclid(16));
    let r = crate::scene::WINDOW;
    let gone: Vec<(i32, i32)> = player.world.chunks.keys().copied().filter(|&(x, z)| (x - cx).abs() > r || (z - cz).abs() > r).collect();
    out.dropped = gone.len();
    for (x, z) in gone {
        player.world.chunks.remove(&(x, z));
        scene.occlusion.remove_column(x, z);
        scene.meshes.retain(|m| m.origin[0].div_euclid(16) != x || m.origin[2].div_euclid(16) != z);
        let outside = |p: horizon_core::geometry::Vec3| (p.x.floor() as i32).div_euclid(16) == x && (p.z.floor() as i32).div_euclid(16) == z;
        if let Some(d) = inter.drops.as_mut() {
            d.items.retain(|e| !outside(e.position));
        }
        inter.tnt.retain(|t| !outside(t.position));
        if let Some(a) = inter.ambient.as_mut() {
            a.chunk_unloaded(x, z);
        }
        inter.arrows.retain(|a| !outside(a.position));
    }
    // a chunk being read that the player has walked away from: dropped
    if scene.loading.as_ref().is_some_and(|l| (l.at.0 - cx).abs() > r || (l.at.1 - cz).abs() > r) {
        scene.loading = None;
    }
    let Some(stream) = scene.stream.as_ref() else { return Ok(out) };
    let area = stream.area;
    // how near the player is to a chunk (blocks, 0 inside it)
    let near = |x: i32, z: i32| {
        let gap = |p: f64, c: i32| (f64::from(c * 16) - p).max(p - f64::from(c * 16 + 16)).max(0.0);
        gap(p.x, x).max(gap(p.z, z))
    };
    loop {
        if scene.loading.is_none() {
            let next = (cz - r..=cz + r)
                .flat_map(|z| (cx - r..=cx + r).map(move |x| (x, z)))
                .filter(|&(x, z)| area.contains(x, z) && !player.world.loaded(x * 16, z * 16))
                .min_by_key(|&(x, z)| (x - cx).abs() + (z - cz).abs());
            let Some((x, z)) = next else { break };
            scene.loading = Some(scene.stream.as_ref().ok_or("no world store")?.begin(x, z)?);
        }
        let l = scene.loading.as_mut().unwrap();
        let (x, z) = l.at;
        let urgent = near(x, z) < URGENT_BLOCKS;
        if let Some((chunk, meshes, vis)) = l.step(scene.stream.as_ref().ok_or("no world store")?)? {
            let (ms, inflate, age) = (l.ms, l.inflate_ms(), l.age_ms());
            scene.loading = None;
            scene.sees_through(x, z, &vis);
            player.world.chunks.insert((x, z), std::sync::Arc::new(chunk));
            scene.meshes.extend(meshes);
            let t = std::time::Instant::now();
            inter.restore_edits(&mut player.world, &mut scene.meshes, x, z);
            if let Some(a) = inter.ambient.as_mut() {
                a.chunk_loaded(&player.world, x, z);
            }
            out.done.push(((x, z), [ms[0], ms[1], ms[2], inflate, t.elapsed().as_millis() as u32, age]));
        }
        if !urgent && frame.elapsed().as_millis() >= u128::from(inter.stream_budget_ms) {
            break;
        }
    }
    out.ms = frame.elapsed().as_millis() as u32;
    Ok(out)
}

/// `getPlayerPOVHitResult(SOURCE_ONLY)`'s fluid half: the first fluid source
/// along the look (water or lava at level 0, a waterlogged block, a bubble
/// column) whose shape (`FluidState.getShape`: 8/9 of the block, all of it
/// under the same fluid) the ray enters within `reach`; the block and the point.
fn pick_fluid(player: &Player, eye: [f64; 3], dir: [f64; 3], reach: f64) -> Option<([i32; 3], [f64; 3])> {
    let kind = |p: [i32; 3]| -> Option<&'static str> {
        let state = player.world.block(p[0], p[1], p[2]).0;
        let name = player.state_name(state);
        match name.as_str() {
            "minecraft:water" | "minecraft:lava" if player.state_prop(state, "level") == Some("0") => {
                Some(if name == "minecraft:lava" { "lava" } else { "water" })
            }
            "minecraft:bubble_column" => Some("water"),
            _ if player.state_prop(state, "waterlogged") == Some("true") => Some("water"),
            _ => None,
        }
    };
    // any fluid above, of the same kind, fills the block to the top
    let same_above = |p: [i32; 3], k: &str| {
        let state = player.world.block(p[0], p[1] + 1, p[2]).0;
        let name = player.state_name(state);
        (k == "water" && (name == "minecraft:water" || name == "minecraft:bubble_column" || player.state_prop(state, "waterlogged") == Some("true")))
            || (k == "lava" && name == "minecraft:lava")
    };
    let mut cell = eye.map(|v| v.floor() as i32);
    let step = dir.map(|d| if d > 0.0 { 1 } else { -1 });
    let delta = dir.map(|d| if d == 0.0 { f64::INFINITY } else { 1.0 / d.abs() });
    let mut next: [f64; 3] = [0, 1, 2].map(|a| {
        if dir[a] > 0.0 { (cell[a] as f64 + 1.0 - eye[a]) * delta[a] } else { (eye[a] - cell[a] as f64) * delta[a] }
    });
    loop {
        if let Some(k) = kind(cell) {
            let top = if same_above(cell, k) { 1.0 } else { 8.0 / 9.0 };
            let lo = [cell[0] as f64, cell[1] as f64, cell[2] as f64];
            let hi = [lo[0] + 1.0, lo[1] + top, lo[2] + 1.0];
            // the ray against the box (slabs)
            let (mut t0, mut t1) = (0.0f64, reach);
            let mut inside = true;
            for a in 0..3 {
                if dir[a] == 0.0 {
                    inside &= eye[a] >= lo[a] && eye[a] <= hi[a];
                } else {
                    let (u, v) = ((lo[a] - eye[a]) / dir[a], (hi[a] - eye[a]) / dir[a]);
                    t0 = t0.max(u.min(v));
                    t1 = t1.min(u.max(v));
                }
            }
            if inside && t0 <= t1 {
                return Some((cell, [0, 1, 2].map(|a| eye[a] + dir[a] * t0)));
            }
        }
        let a = (0..3).min_by(|&i, &j| next[i].total_cmp(&next[j])).unwrap();
        if next[a] > reach {
            return None;
        }
        cell[a] += step[a];
        next[a] += delta[a];
    }
}
