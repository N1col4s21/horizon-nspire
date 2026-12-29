//! Horizon's player: horizon-client's PlayerMotion (through
//! horizon-motion-core) walking, jumping, sneaking and swimming in the
//! generated chunks, which live in Horizon's client World as on the PC. Each
//! call to `tick` is one 20 Hz game tick (`LocalPlayer.tick`'s movement).
use crate::raster::Camera;
use crate::scene::Error;
use horizon_core::geometry::Vec3;
use horizon_motion_core::{
    blocks::BlockFacts,
    motion::{MotionResources, MotionWorld, PlayerMotion},
    sprint::Keys,
    world::World,
};
use horizon_core::pack::{Reader, Writer};
use horizon_render_core::{assets::Assets, chunk::Chunk};
use horizon_world::{
    block_collision::BlockCollisionRegistry, collision::CachedCollisionRegistry,
    movement_properties::MovementProperties, registry::BlockTableFile,
};
use std::path::Path;
use std::sync::Arc;

/// The motion pack's file name in the data folder.
pub const MOTION_PACK: &str = "nspire-motion.pack";

/// Writes the motion pack from Horizon's prepared resources (PC side).
pub fn make_motion_pack(root: &Path, out: &Path) -> Result<usize, Error> {
    let assets = Assets::load(root)?;
    let mut w = Writer::new();
    let file = BlockTableFile::open(&root.join("cached-collision.nbt"), assets.registry)?;
    CachedCollisionRegistry::from_table(file.table("collision")?)?.nspire_pack(&mut w);
    let file = BlockTableFile::open(&root.join("movement-properties.nbt"), assets.registry)?;
    MovementProperties::from_table(file.table("movement")?)?.nspire_pack(&mut w);
    // the fluid tables (Horizon's FluidResources), made from the block facts
    // here so the calculator never loads those 3.7 MiB
    let facts = BlockFacts::load(root, assets.registry)?;
    horizon_motion_core::motion::FluidResources::new(&assets, &facts)?.nspire_pack(&mut w);
    std::fs::write(out, &w.bytes)?;
    Ok(w.bytes.len())
}

/// The player's tables the mobs move by (`MobWorld`'s world, registry,
/// fluids, movement properties and collision shapes).
pub struct MobTables<'a> {
    pub world: &'a World,
    pub registry: &'static horizon_world::registry::BlockRegistry,
    pub fluids: &'a horizon_motion_core::motion::FluidResources,
    pub movement: &'a horizon_world::movement_properties::BoundMovementProperties,
    pub collision: &'a BlockCollisionRegistry<'static>,
}

pub struct Player {
    pub world: World,
    pub motion: PlayerMotion,
    assets: Arc<Assets>,
    resources: MotionResources,
    collisions: BlockCollisionRegistry<'static>,
    /// `ClientAvatarState`: the walked distance and view bob
    pub avatar: horizon_motion_core::camera::AvatarBob,
    /// the hits the worn armour took since the game last looked (`ArmorHurt`:
    /// the damage, whether by fire)
    pub armor_hurt: Vec<(f32, bool)>,
    /// `CombatTracker`'s last entry, for the death message: the damage
    /// type's `message_id` and `death_message_type`, and the mob that dealt
    /// it (its entity type), with the tick it landed
    pub last_hit: Option<(String, String, Option<String>)>,
    /// the mob that hit the player last (`hurt_player`), taken by the next
    /// recorded damage
    pub attacker: Option<String>,
    /// damage recorded since the statistics last took it (`damage_taken`)
    pub damage_taken: f32,
    /// `LivingEntity.deathTime`: ticks since dying (None: alive)
    pub death_time: Option<u32>,
}

impl Player {
    /// The motion tables from `root` (attributes, movement properties, tags,
    /// collision shapes, landing and damage definitions), a World holding
    /// `chunks`, and the player standing at `spawn` (block coordinates).
    pub fn new(
        root: &Path,
        assets: Arc<Assets>,
        chunks: Vec<Chunk>,
        spawn: [i32; 3],
        log: &mut dyn FnMut(&str),
    ) -> Result<Self, Error> {
        // the collision cache, movement properties and block facts, decoded
        // on the PC (the NBT files don't parse in the calculator's memory)
        let mut pack = Reader::from_read(std::io::BufReader::new(horizon_core::nspire_fs::open(&root.join(MOTION_PACK))?));
        let cached = CachedCollisionRegistry::nspire_unpack(&mut pack, assets.registry)?;
        let properties = MovementProperties::nspire_unpack(&mut pack, assets.registry)?;
        let collisions = horizon_motion_core::collisions::from_cached(cached)?;
        log("collisions");
        let fluids = horizon_motion_core::motion::FluidResources::nspire_unpack(&assets, &mut pack)?;
        drop(pack);
        let resources = MotionResources::with_fluids(root, &assets, fluids, properties)?;
        log("motion");
        let air = assets
            .registry
            .default_state("minecraft:air")
            .ok_or("missing air state")?;
        let mut world = World::new(air, 0);
        for chunk in chunks {
            world.chunks.insert((chunk.x, chunk.z), Arc::new(chunk));
        }
        let at = Vec3::new(spawn[0] as f64 + 0.5, spawn[1] as f64, spawn[2] as f64 + 0.5);
        let motion = PlayerMotion::new(&resources, at)?;
        Ok(Self {
            world,
            motion,
            assets,
            resources,
            collisions,
            avatar: Default::default(),
            armor_hurt: Vec::new(), last_hit: None, attacker: None, damage_taken: 0.0, death_time: None,
        })
    }

    /// One game tick with the keys held.
    pub fn tick(&mut self, keys: Keys) -> Result<(), Error> {
        let m = &self.motion;
        let (ground, velocity, start) = (m.ground.on_ground, [m.velocity.x, m.velocity.y, m.velocity.z], [m.position.x, m.position.y, m.position.z]);
        MotionWorld {
            entities: &[],
            player: &mut self.motion,
            scene: &mut self.world,
            assets: &self.assets,
            collision_binding: &self.collisions,
            resources: &self.resources,
        }
        .controlled_simulation_tick(keys)?;
        // Game::tick_avatar: the walked distance and bob behind the view bobbing
        let m = &self.motion;
        let swimming = m.pose == horizon_motion_core::pose::Pose::Swimming;
        let alive = !m.health.dead_or_dying();
        let (dx, dz) = ((m.position.x - start[0]) as f32, (m.position.z - start[2]) as f32);
        self.avatar.tick(start);
        self.avatar.update_bob(ground && alive && !swimming, velocity);
        self.avatar.add_walked(dx, dz);
        // What the tick reports for the game to act on (sounds, statistics,
        // a movement record every tick), which Horizon's game takes each
        // tick (`std::mem::take(&mut player.events)`). There's no sound or
        // statistic here: dropped, or the list grew ~100 bytes a tick until
        // the calculator ran out of memory after a long game.
        // (the hits the worn armour takes are kept: `Player.hurtArmor`)
        self.read_events();
        // likewise the world's change logs, which feed Horizon's relighting,
        // remeshing and sculk (the port remeshes its own edits)
        let w = &mut self.world;
        w.light_edits.clear();
        w.dirty_sections.clear();
        w.dirty_light.clear();
        w.watched_writes.clear();
        Ok(())
    }

    /// A block state's name.
    pub fn state_name(&self, id: u32) -> String {
        self.assets.registry.state(horizon_world::registry::BlockStateId(id)).map_or(String::new(), |s| s.name.as_str().to_string())
    }
    /// Where an arrow flies (`AbstractArrow.tick`'s level): the blocks and
    /// their collision shapes, fluids, no rain; `facts` the dropped items'.
    pub fn arrow_scene<'a>(&'a self, facts: &'a horizon_motion_core::blocks::BlockFacts, raining: &'a dyn Fn(horizon_core::position::BlockPos) -> bool) -> horizon_motion_core::arrows::ArrowScene<'a, 'static> {
        horizon_motion_core::arrows::ArrowScene {
            world: &self.world,
            registry: self.assets.registry,
            facts,
            collision: &self.collisions,
            fluids: &self.resources.fluids,
            raining,
            mob_griefing: true,
            tnt_explodes: true,
        }
    }
    /// The block collision shapes (particles collide with them too).
    /// The fluids' tables (what an entity floats or sinks in).
    pub fn fluids(&self) -> &horizon_motion_core::motion::FluidResources {
        &self.resources.fluids
    }
    /// The block registry.
    pub fn registry(&self) -> &'static horizon_world::registry::BlockRegistry {
        self.assets.registry
    }
    pub fn collisions(&self) -> &horizon_world::block_collision::BlockCollisionRegistry<'static> {
        &self.collisions
    }
    /// `BlockState.setValue`: `id` with `key` at `value` (None if no such state).
    pub fn state_with(&self, id: u32, key: &str, value: &str) -> Option<u32> {
        let mut s = self.assets.registry.state(horizon_world::registry::BlockStateId(id))?.clone();
        s.properties.insert(key.into(), value.into());
        self.assets.registry.id(&s).map(|i| i.0)
    }
    /// A property of a block state (`level`, `waterlogged`, ...).
    pub fn state_prop(&self, id: u32, key: &str) -> Option<&'static str> {
        self.assets.registry.state(horizon_world::registry::BlockStateId(id))?.properties.get(key).map(|v| v.as_str())
    }
    /// A block's default state (`Block.defaultBlockState`).
    pub fn default_state(&self, name: &str) -> Option<u32> {
        self.assets.registry.default_state(name).map(|s| s.0)
    }
    /// The eyes, block coordinates.
    pub fn eye(&self) -> [f64; 3] {
        let m = &self.motion;
        [m.position.x, m.position.y + f64::from(m.dimensions.eye_height), m.position.z]
    }
    /// `Entity.calculateViewVector`.
    pub fn look(&self) -> [f64; 3] {
        let (yaw, pitch) = (f64::from(self.motion.yaw).to_radians(), f64::from(self.motion.pitch).to_radians());
        [-yaw.sin() * pitch.cos(), -pitch.sin(), yaw.cos() * pitch.cos()]
    }
    /// A dropped item's tick in this world (`ItemEntity.tick`); false when it goes.
    pub fn tick_item(&self, item: &mut horizon_motion_core::entities::ItemEntity, facts: &horizon_motion_core::blocks::BlockFacts) -> bool {
        item.tick(&self.world, self.assets.registry, facts, &self.collisions, false, &self.resources.fluids)
    }
    /// Where the player picks items up (`Player.aiStep`'s touch box: grown by
    /// 1 sideways and 0.5 up and down).
    pub fn pickup_box(&self) -> ([f64; 3], [f64; 3]) {
        let m = &self.motion;
        let (w, h) = (f64::from(m.dimensions.width) / 2.0, f64::from(m.dimensions.height));
        let p = m.position;
        ([p.x - w - 1.0, p.y - 0.5, p.z - w - 1.0], [p.x + w + 1.0, p.y + h + 0.5, p.z + w + 1.0])
    }
    /// The player's bounding box.
    pub fn bounds(&self) -> ([f64; 3], [f64; 3]) {
        let m = &self.motion;
        let (w, h) = (f64::from(m.dimensions.width) / 2.0, f64::from(m.dimensions.height));
        let p = m.position;
        ([p.x - w, p.y, p.z - w], [p.x + w, p.y + h, p.z + w])
    }
    /// `PlayerList.respawn`: a new player at `at` (block coordinates), the
    /// motion made again as a joining player's (full health and food, no
    /// fire, effects or attribute modifiers), facing as before.
    pub fn respawn(&mut self, at: [i32; 3]) -> Result<(), Error> {
        let (yaw, pitch) = (self.motion.yaw, self.motion.pitch);
        let p = Vec3::new(f64::from(at[0]) + 0.5, f64::from(at[1]), f64::from(at[2]) + 0.5);
        self.motion = PlayerMotion::new(&self.resources, p)?;
        self.motion.yaw = yaw;
        self.motion.head_yaw = yaw;
        self.motion.pitch = pitch;
        self.avatar = Default::default();
        self.armor_hurt.clear();
        self.last_hit = None;
        self.attacker = None;
        self.death_time = None;
        Ok(())
    }

    /// `GameType.SPECTATOR`'s abilities (`updatePlayerAbilities`): flying
    /// through blocks, never hurt.
    pub fn set_spectator(&mut self) {
        let m = &mut self.motion;
        m.spectator = true;
        m.may_fly = true;
        m.flying = true;
        m.invulnerable = true;
    }

    /// `CombatTracker.getDeathMessage` from the last hit: "death.attack.<id>"
    /// with the player (and the mob that dealt it, "<key>.player" style
    /// second argument), a fall's "death.fell.accident.generic", out of the
    /// world's "death.attack.outOfWorld".
    pub fn death_message(&self, bottom_y: i32) -> String {
        use horizon_render_core::lang::get_or;
        let me = "Player";
        let (key, killer) = match &self.last_hit {
            _ if self.motion.position.y < f64::from(bottom_y - 64) => ("death.attack.outOfWorld".to_string(), None),
            None => ("death.attack.generic".to_string(), None),
            Some((_, kind, None)) if kind == "fall_variants" => ("death.fell.accident.generic".to_string(), None),
            Some((id, kind, by)) if kind == "intentional_game_design" => (format!("death.attack.{id}.message"), by.clone()),
            Some((id, _, by)) => (format!("death.attack.{id}"), by.clone()),
        };
        let killer = killer.map(|k| {
            let short = k.trim_start_matches("minecraft:");
            get_or(&format!("entity.minecraft.{short}"), short)
        });
        // `DamageSource.getLocalizedDeathMessage`: with a killer the message
        // takes its name as the second argument
        let key = if killer.is_none() && key.ends_with(".player") { key.trim_end_matches(".player").to_string() } else { key };
        let fallback = match key.as_str() {
            "death.fell.accident.generic" => "%1$s fell from a high place",
            "death.attack.outOfWorld" => "%1$s fell out of the world",
            "death.attack.mob" => "%1$s was slain by %2$s",
            _ => "%1$s died",
        };
        let mut text = get_or(&key, fallback);
        if text == key {
            text = get_or("death.attack.generic", "%1$s died");
        }
        let killer = killer.unwrap_or_default();
        let mut out = text.replace("%1$s", me).replace("%2$s", &killer);
        // plain `%s`s, in order
        for arg in [me, killer.as_str()] {
            if let Some(i) = out.find("%s") {
                out.replace_range(i..i + 2, arg);
            }
        }
        out
    }

    /// The motion's events the port keeps (the armour's hits, the combat
    /// tracker's last entry); the rest dropped.
    pub fn read_events(&mut self) {
        for e in &self.motion.events {
            use horizon_motion_core::health::HealthEvent;
            match e {
                horizon_motion_core::motion::MotionEvent::Health(HealthEvent::ArmorHurt { source, amount }) => {
                    let fire = self.resources.health.damage.in_tag(*source, "minecraft:is_fire");
                    self.armor_hurt.push((*amount, fire));
                }
                // `CombatTracker.recordDamage`: what the death message names
                horizon_motion_core::motion::MotionEvent::Health(HealthEvent::RecordedDamage { source, amount }) => {
                    self.damage_taken += *amount;
                    if let Some(d) = self.resources.health.damage.definition(*source) {
                        self.last_hit = Some((d.message_id.clone(), d.death_message_type.clone(), self.attacker.take()));
                    }
                }
                _ => {}
            }
        }
        self.motion.events.clear();
    }
    /// `Entity.move`'s collisions for another entity's box: how far `movement`
    /// takes it (Horizon's `SceneCollisions`, no step up).
    pub fn resolve(&self, bounds: horizon_core::geometry::Aabb, movement: Vec3, on_ground: bool) -> Vec3 {
        let mut scene = horizon_render_core::collisions::SceneCollisions { world: &self.world, binding: &self.collisions, subject: None };
        scene.resolve(bounds, movement, 0.0, on_ground).unwrap_or(Vec3::ZERO)
    }
    /// What the mobs read of the player's world (`MobWorld`'s tables).
    pub fn mob_tables(&self) -> MobTables<'_> {
        MobTables {
            world: &self.world,
            registry: self.assets.registry,
            fluids: &self.resources.fluids,
            movement: &self.resources.blocks,
            collision: &self.collisions,
        }
    }
    /// `hurtServer` on the player by a cause (`living_cause`: a mob, whose
    /// entity id is `causing`): the outcome, None for an unknown damage type.
    pub fn hurt_caused_by(&mut self, damage_type: &str, amount: f32, living_cause: bool, causing: i32) -> Option<horizon_motion_core::health::BlockOutcome> {
        let id = self.resources.health.damage.id(damage_type)?;
        let rules = self.world.health_rules;
        self.motion.hurt_caused_by(&self.resources.health, rules, id, amount, None, living_cause, causing).ok()
    }
    pub fn set_sprinting(&mut self, sprinting: bool) -> bool {
        self.motion.set_sprinting(sprinting).is_ok()
    }
    /// `Player.hurt` with a damage type by name; whether it hurt.
    pub fn hurt(&mut self, damage_type: &str, amount: f32) -> bool {
        let Some(id) = self.resources.health.damage.id(damage_type) else { return false };
        let rules = self.world.health_rules;
        self.motion.hurt(&self.resources.health, rules, id, amount).unwrap_or(false)
    }
    /// The player as Horizon's block simulation sees them.
    pub fn who(&self, sneaking: bool, creative: bool) -> crate::level::Who {
        let m = &self.motion;
        let (w, h) = (f64::from(m.dimensions.width) / 2.0, f64::from(m.dimensions.height));
        let p = m.position;
        crate::level::Who {
            yaw: m.yaw,
            pitch: m.pitch,
            sneaking,
            creative,
            aabb: ([p.x - w, p.y, p.z - w], [p.x + w, p.y + h, p.z + w]),
        }
    }
    /// Whether block `b` would overlap the player's box (no placing into yourself).
    pub fn overlaps(&self, b: [i32; 3]) -> bool {
        let m = &self.motion;
        let (w, h) = (f64::from(m.dimensions.width) / 2.0, f64::from(m.dimensions.height));
        let p = m.position;
        let lo = [p.x - w, p.y, p.z - w];
        let hi = [p.x + w, p.y + h, p.z + w];
        (0..3).all(|a| (b[a] as f64) < hi[a] && (b[a] + 1) as f64 > lo[a])
    }

    /// Abilities by game mode (`GameType.updatePlayerAbilities`): creative may fly and can't be hurt.
    pub fn set_creative(&mut self, creative: bool) {
        let m = &mut self.motion;
        m.may_fly = creative;
        m.invulnerable = creative;
        if !creative {
            m.flying = false;
        }
    }

    /// The saved player (level.dat's Player), back in place.
    pub fn restore(&mut self, p: &crate::worlds::PlayerData) -> Result<(), Error> {
        let m = &mut self.motion;
        m.position = Vec3::new(p.pos[0], p.pos[1], p.pos[2]);
        m.yaw = p.yaw;
        m.head_yaw = p.yaw;
        m.pitch = p.pitch;
        m.flying = p.flying && m.may_fly;
        m.set_health(p.health, false)?;
        m.health.food.food = p.food;
        m.health.food.saturation = p.saturation;
        Ok(())
    }

    /// The player as level.dat keeps it.
    pub fn saved(&self, selected: i32) -> crate::worlds::PlayerData {
        let m = &self.motion;
        crate::worlds::PlayerData {
            pos: [m.position.x, m.position.y, m.position.z],
            yaw: m.yaw,
            pitch: m.pitch,
            health: m.health.health(),
            food: m.health.food.food,
            saturation: m.health.food.saturation,
            flying: m.flying,
            selected,
            inventory: Vec::new(),
            effects: Vec::new(),
            xp_level: 0,
            xp_progress: 0.0,
            xp_total: 0,
            xp_seed: 0,
            nether: false,
            portal_cooldown: 0,
            arriving: 0,
            end: false,
            seen_credits: false,
        }
    }

    /// Turn the head: `yaw`/`pitch` in degrees, Minecraft's (yaw 0 looks
    /// along +z, pitch positive looks down).
    pub fn turn(&mut self, yaw: f32, pitch: f32) {
        let m = &mut self.motion;
        m.yaw += yaw;
        m.head_yaw = m.yaw;
        m.pitch = (m.pitch + pitch).clamp(-90.0, 90.0);
    }

    /// The rasterizer's camera at the player's eyes.
    pub fn camera(&self) -> Camera {
        self.camera_at(self.motion.position)
    }

    /// `GameRenderer.bobHurt` and `bobView` (horizon's `bob_matrix`): the
    /// pose the walk bob and the hurt tilt put on the view and the hand.
    /// `bob` without the walk's bobbing (View Bobbing off): the hurt tilt.
    pub fn hurt_tilt(&self, partial: f32) -> glam::Mat4 {
        use horizon_motion_core::camera::{BobState, HurtBob, bob_matrix};
        let h = &self.motion.health;
        let state = BobState {
            living: Some(HurtBob {
                hurt_time: h.hurt_animation_time as f32 - partial,
                hurt_duration: h.hurt.hurt_duration,
                hurt_dir: h.hurt_dir,
                death_time: self.death_time.map(|t| t as f32 + partial),
            }),
            player: None,
        };
        glam::Mat4::from_cols_array(&bob_matrix(&state, 1.0, true).m)
    }

    pub fn bob(&self, partial: f32) -> glam::Mat4 {
        use horizon_motion_core::camera::{BobState, HurtBob, bob_matrix};
        let h = &self.motion.health;
        let state = BobState {
            living: Some(HurtBob {
                hurt_time: h.hurt_animation_time as f32 - partial,
                hurt_duration: h.hurt.hurt_duration,
                hurt_dir: h.hurt_dir,
                death_time: self.death_time.map(|t| t as f32 + partial),
            }),
            player: Some((self.avatar.backwards_interpolated_walk_distance(partial), self.avatar.interpolated_bob(partial))),
        };
        glam::Mat4::from_cols_array(&bob_matrix(&state, 1.0, true).m)
    }

    /// `camera_at` moved and turned by the `bob` pose: its view-space shift
    /// as a move of the eye, its X turn as pitch, its Z turn as roll.
    pub fn camera_bobbed(&self, position: Vec3, bob: glam::Mat4) -> Camera {
        let mut cam = self.camera_at(position);
        let m = &self.motion;
        let (yaw, pitch) = (f64::from(m.yaw).to_radians(), f64::from(m.pitch).to_radians());
        let right = [-yaw.cos(), 0.0, -yaw.sin()];
        let up = [-yaw.sin() * pitch.sin(), pitch.cos(), yaw.cos() * pitch.sin()];
        let (tx, ty) = (f64::from(bob.w_axis.x), f64::from(bob.w_axis.y));
        cam.x -= ((tx * right[0] + ty * up[0]) * 256.0) as i32;
        cam.y -= ((tx * right[1] + ty * up[1]) * 256.0) as i32;
        cam.z -= ((tx * right[2] + ty * up[2]) * 256.0) as i32;
        let turns = |s: f32| (f64::from(s.clamp(-1.0, 1.0)).asin() * 1024.0 / std::f64::consts::TAU).round() as i32;
        // X turned down by a: the eye looks down by a (raster pitch is up-positive)
        cam.pitch = (cam.pitch - turns(-bob.z_axis.y)).clamp(-250, 250);
        cam.roll = turns(bob.x_axis.y);
        cam
    }

    /// The camera with the body at `position` (between two ticks' positions,
    /// as the game renders at a partial tick).
    pub fn camera_at(&self, position: Vec3) -> Camera {
        let m = &self.motion;
        let eye = position.y + f64::from(m.dimensions.eye_height);
        // the rasterizer: 1024 per turn, forward = (sin, cos), pitch up positive
        let pitch = (-m.pitch * 1024.0 / 360.0) as i32;
        Camera {
            x: (position.x * 256.0) as i32,
            y: (eye * 256.0) as i32,
            z: (position.z * 256.0) as i32,
            yaw: (-m.yaw * 1024.0 / 360.0) as i32 & 1023,
            pitch: pitch.clamp(-250, 250),
            roll: 0,
        }
    }
}

/// The calculator's keys as Horizon's movement keys: arrows walk, + jumps
/// (and swims up), - sneaks.
pub fn keys_from(input: u32) -> Keys {
    use crate::keys::*;
    Keys {
        forward: input & FORWARD != 0,
        backward: input & BACK != 0,
        left: input & LEFT != 0,
        right: input & RIGHT != 0,
        jump: input & RISE != 0,
        shift: input & SINK != 0,
        sprint: input & SPRINT != 0,
        ..Keys::default()
    }
}

/// Head turn from the look keys over `seconds`, in degrees. Applied every
/// frame (the mouse turns the head between ticks too), not once per tick.
pub fn look_from(input: u32, seconds: f32) -> (f32, f32) {
    use crate::keys::*;
    const YAW: f32 = 150.0; // degrees per second
    const PITCH: f32 = 110.0;
    let mut yaw = 0.0;
    let mut pitch = 0.0;
    if input & TURN_LEFT != 0 {
        yaw -= YAW;
    }
    if input & TURN_RIGHT != 0 {
        yaw += YAW;
    }
    if input & LOOK_UP != 0 {
        pitch -= PITCH;
    }
    if input & LOOK_DOWN != 0 {
        pitch += PITCH;
    }
    (yaw * seconds, pitch * seconds)
}
