//! Fishing: horizon-client's game/fishing.rs — `FishingRodItem.use` (cast /
//! reel in), the `FishingHook` (flight, bobbing, the lure and bite timers,
//! open water, hooking a dropped item, the `gameplay/fishing` loot) and
//! `FishingHookRenderer` (the bobber and the line to the rod in the hand).
//!
//! Here there are no mobs or other players for the hook to catch, no sound,
//! no experience orbs and no statistics; the loot tables are the PC's subset
//! of Horizon's (`make`, `LootData::nspire_subset`).
use crate::drops::Drops;
use crate::particles::Particles;
use crate::player::Player;
use horizon_core::geometry::{Aabb, Vec3, traverse_blocks, trig};
use horizon_core::position::BlockPos;
use horizon_core::random::RandomSource;
use horizon_motion_core::blocks::{BlockFacts, Fluid};
use horizon_motion_core::items::ItemStack;
use horizon_render_core::collisions::SceneCollisions;
use horizon_render_core::particles::ParticleType;
use horizon_world::loot::LootData;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The fishing loot (`gameplay/fishing` and what it reads), JSON.
pub const FISHING_LOOT: &str = "nspire-fishing.json";
const TABLE: &str = "minecraft:gameplay/fishing";

/// PC side: Horizon's loot data cut to the fishing tables, into `out`.
pub fn make(root: &Path, out: &Path) -> Result<usize, crate::scene::Error> {
    let subset = LootData::nspire_subset(root, &[TABLE])?;
    let bytes = serde_json::to_vec(&subset)?;
    std::fs::write(out, &bytes)?;
    Ok(bytes.len())
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Flying,
    Bobbing,
    /// a dropped item's id
    Hooked(u32),
}
pub struct Hook {
    pub position: Vec3,
    pub previous: Vec3,
    velocity: Vec3,
    state: State,
    life: i32,
    on_ground: bool,
    nibble: i32,
    time_until_lured: i32,
    time_until_hooked: i32,
    fish_angle: f32,
    out_of_water: i32,
    open_water: bool,
    luck: i32,
    lure: i32,
}

const SIZE: f64 = 0.25;
fn bounds(p: Vec3) -> Aabb {
    let h = SIZE / 2.0;
    Aabb::new(Vec3::new(p.x - h, p.y, p.z - h), Vec3::new(p.x + h, p.y + SIZE, p.z + h))
}
/// RandomSource.triangle(mode, deviation).
fn triangle(r: &mut impl RandomSource, mode: f64, deviation: f64) -> f64 {
    mode + deviation * (f64::from(r.next_float()) - f64::from(r.next_float()))
}
/// `FishingHook.onHitBlock`: `getDeltaMovement().normalize().scale(hit.distanceTo(this))`,
/// where `HitResult.distanceTo` is the *squared* distance to the hook.
fn rebound(velocity: Vec3, hit: Vec3, at: Vec3) -> Vec3 {
    velocity.normalize().scale(hit.distance_squared(at))
}

#[derive(Default)]
pub struct Fishing {
    pub hook: Option<Hook>,
    /// the fishing loot, read on the first cast
    loot: Option<LootData>,
    root: PathBuf,
    /// the biome names by the render side's id (the loot's location checks)
    pub biome_names: HashMap<u16, String>,
}

impl Fishing {
    pub fn new(root: &Path) -> Self {
        Self { root: root.to_path_buf(), ..Default::default() }
    }

    /// `FishingRodItem.use` with `rod` in the hand: the hook out, or reeled in
    /// (`FishingHook.retrieve`), which costs the rod the damage returned.
    pub fn use_rod(&mut self, player: &mut Player, drops: Option<&mut Drops>, rod: &ItemStack) -> u32 {
        if self.hook.is_some() {
            return self.retrieve(player, drops, rod);
        }
        if self.loot.is_none() {
            self.loot = horizon_core::nspire_fs::read(&self.root.join(FISHING_LOOT))
                .ok()
                .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
                .map(LootData::nspire_from_subset);
        }
        let p = &player.motion;
        // FishingHook(player, level, luck, lureSpeed)
        let lure = rod.enchantment_level("minecraft:lure") as i32 * 5 * 20;
        let luck = rod.enchantment_level("minecraft:luck_of_the_sea") as i32;
        let (yaw, pitch) = (p.yaw, p.pitch);
        let y_cos = (-yaw.to_radians() - std::f32::consts::PI).cos();
        let y_sin = (-yaw.to_radians() - std::f32::consts::PI).sin();
        let x_cos = -(-pitch.to_radians()).cos();
        let x_sin = (-pitch.to_radians()).sin();
        let eye_y = player.eye()[1];
        let start = Vec3::new(p.position.x - f64::from(y_sin) * 0.3, eye_y, p.position.z - f64::from(y_cos) * 0.3);
        let mut v = Vec3::new(f64::from(-y_sin), f64::from((-(x_sin / x_cos)).clamp(-5.0, 5.0)), f64::from(-y_cos));
        let len = (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
        let r = &mut player.world.random;
        v = Vec3::new(
            v.x * (0.6 / len + triangle(r, 0.5, 0.0103365)),
            v.y * (0.6 / len + triangle(r, 0.5, 0.0103365)),
            v.z * (0.6 / len + triangle(r, 0.5, 0.0103365)),
        );
        // a spawned hook's start position is its feet: the box centred on the eye
        let start = Vec3::new(start.x, start.y - SIZE / 2.0, start.z);
        self.hook = Some(Hook {
            position: start,
            previous: start,
            velocity: v,
            state: State::Flying,
            life: 0,
            on_ground: false,
            nibble: 0,
            time_until_lured: 0,
            time_until_hooked: 0,
            fish_angle: 0.0,
            out_of_water: 0,
            open_water: true,
            luck,
            lure,
        });
        0
    }

    /// `FishingHook.retrieve`: the rod damage it costs.
    fn retrieve(&mut self, player: &mut Player, drops: Option<&mut Drops>, _rod: &ItemStack) -> u32 {
        let Some(hook) = self.hook.take() else { return 0 };
        let owner = player.motion.position;
        let mut damage = 0;
        if let State::Hooked(id) = hook.state {
            // pullEntity: 0.1 of the way to the owner
            let d = Vec3::new(owner.x - hook.position.x, owner.y - hook.position.y, owner.z - hook.position.z);
            if let Some(item) = drops.and_then(|d| d.items.iter_mut().find(|i| i.id == id)) {
                item.velocity = Vec3::new(item.velocity.x + d.x * 0.1, item.velocity.y + d.y * 0.1, item.velocity.z + d.z * 0.1);
            }
            // `hookedIn instanceof ItemEntity ? 3 : 5`
            damage = 3;
        } else if hook.nibble > 0 {
            let biome = {
                let (x, y, z) = (hook.position.x.floor() as i32, hook.position.y.floor() as i32, hook.position.z.floor() as i32);
                player.world.chunks.get(&(x >> 4, z >> 4)).and_then(|c| self.biome_names.get(&c.biome(x, y, z)).cloned())
            };
            let Some(loot) = self.loot.as_ref() else { return damage };
            // `withLuck(this.luck + owner.getLuck())`: no luck effects here
            let mut random = player.world.random.clone();
            let items = loot.roll(TABLE, &mut random, hook.luck as f32, biome.as_deref(), Some(hook.open_water));
            player.world.random = random;
            let mut drops = drops;
            for stack in items {
                let mut item = ItemStack { item: stack.item.as_str().into(), count: stack.count.max(1) as u32, damage: stack.damage.max(0) as u32, extra: None };
                for (id, level) in &stack.enchantments {
                    if &*item.item == "minecraft:enchanted_book" {
                        horizon_items::item_data::set_level(&mut item.data_mut().stored_enchantments, id, (*level).max(0) as u32);
                    } else {
                        item.enchant(id, (*level).max(0) as u32);
                    }
                }
                if let Some(potion) = &stack.potion {
                    item = item.with_potion(potion);
                }
                let (dx, dy, dz) = (owner.x - hook.position.x, owner.y - hook.position.y, owner.z - hook.position.z);
                let v = [dx * 0.1, dy * 0.1 + (dx * dx + dy * dy + dz * dz).sqrt().sqrt() * 0.08, dz * 0.1];
                if let Some(d) = drops.as_deref_mut() {
                    d.spawn(item, [hook.position.x, hook.position.y, hook.position.z], v);
                }
            }
            damage = 1;
        }
        if hook.on_ground {
            damage = 2;
        }
        damage
    }

    fn water_height(facts: &BlockFacts, player: &Player, x: i32, y: i32, z: i32) -> Option<(f32, bool)> {
        let f = facts.get(player.world.block(x, y, z));
        if f.fluid != Fluid::Water {
            return None;
        }
        let above = facts.get(player.world.block(x, y + 1, z));
        let h = if above.fluid == Fluid::Water { 1.0 } else { f32::from(f.fluid_level) / 9.0 };
        Some((h, f.fluid_level == 8 && !f.fluid_falling))
    }
    /// getOpenWaterTypeForBlock: 0 above water, 1 inside water, 2 invalid.
    fn open_water_type(facts: &BlockFacts, player: &Player, x: i32, y: i32, z: i32) -> u8 {
        let state = player.world.block(x, y, z);
        let f = facts.get(state);
        if player.world.is_air(state) || &*f.name == "minecraft:lily_pad" {
            return 0;
        }
        if f.fluid == Fluid::Water && f.fluid_level == 8 && !f.fluid_falling && !f.full_collision && !f.legacy_solid { 1 } else { 2 }
    }
    /// calculateOpenWater over the 5x4x5 area around the hook.
    fn calculate_open_water(facts: &BlockFacts, player: &Player, b: [i32; 3]) -> bool {
        let mut previous = 2u8;
        for dy in -1..=2 {
            let mut layer = None;
            for dx in -2..=2 {
                for dz in -2..=2 {
                    let t = Self::open_water_type(facts, player, b[0] + dx, b[1] + dy, b[2] + dz);
                    layer = Some(match layer {
                        None => t,
                        Some(l) if l == t => l,
                        Some(_) => 2,
                    });
                }
            }
            let layer = layer.unwrap_or(2);
            match layer {
                0 if previous == 2 => return false,
                1 if previous == 0 => return false,
                2 => return false,
                _ => {}
            }
            previous = layer;
        }
        true
    }
    /// `catchingFish`'s check below a fish: the block under it is water.
    fn water_block(facts: &BlockFacts, player: &Player, fish: [f64; 3]) -> bool {
        let state = player.world.block(fish[0].floor() as i32, (fish[1] - 1.0).floor() as i32, fish[2].floor() as i32);
        &*facts.get(state).name == "minecraft:water"
    }

    /// `FishingHook.catchingFish` (no rain here).
    fn catching_fish(h: &mut Hook, player: &mut Player, facts: &BlockFacts, particles: &mut Option<&mut Particles>, b: [i32; 3]) {
        let mut send = |kind: ParticleType, at: [f64; 3], spread: [f64; 3], speed: f64, count: u32| {
            if let Some(p) = particles.as_deref_mut() {
                p.send(kind, at, spread, speed, count);
            }
        };
        let mut speed = 1;
        let above = [b[0], b[1] + 1, b[2]];
        let sky = player.world.light(above[0], above[1], above[2]) >> 4 == 15;
        // `random.nextFloat() < 0.25 && isRainingAt(above)`: the draw, no rain
        let _ = player.world.random.next_float() < 0.25;
        let r = &mut player.world.random;
        if r.next_float() < 0.5 && !sky {
            speed -= 1;
        }
        if h.nibble > 0 {
            h.nibble -= 1;
            if h.nibble <= 0 {
                h.time_until_lured = 0;
                h.time_until_hooked = 0;
            }
        } else if h.time_until_hooked > 0 {
            h.time_until_hooked -= speed;
            if h.time_until_hooked > 0 {
                // the fish swimming up: a bubble now and then, a fishing particle to each side
                h.fish_angle += triangle(&mut player.world.random, 0.0, 9.188) as f32;
                let angle = h.fish_angle * (std::f64::consts::PI / 180.0) as f32;
                let (sin, cos) = (trig::sin(f64::from(angle)), trig::cos(f64::from(angle)));
                let distance = h.time_until_hooked as f32 * 0.1;
                let fish = [h.position.x + f64::from(sin * distance), f64::from(h.position.y.floor() as f32 + 1.0), h.position.z + f64::from(cos * distance)];
                if Self::water_block(facts, player, fish) {
                    if player.world.random.next_float() < 0.15 {
                        let spread = [f64::from(sin), 0.1, f64::from(cos)];
                        send(ParticleType::Bubble, [fish[0], fish[1] - f64::from(0.1f32), fish[2]], spread, 0.0, 1);
                    }
                    let (x, z) = (sin * 0.04, cos * 0.04);
                    for side in [1.0f32, -1.0] {
                        send(ParticleType::Fishing, fish, [f64::from(z * side), 0.01, f64::from(-x * side)], 1.0, 0);
                    }
                }
            } else {
                // the splash sound's pitch draws
                let _ = player.world.random.next_float() - player.world.random.next_float();
                // the bite: bubbles and fishing particles around the bobber
                let at = [h.position.x, h.position.y + 0.5, h.position.z];
                let count = (1.0 + SIZE as f32 * 20.0) as u32;
                for kind in [ParticleType::Bubble, ParticleType::Fishing] {
                    send(kind, at, [SIZE, 0.0, SIZE], f64::from(0.2f32), count);
                }
                h.nibble = 20 + player.world.random.next_int_bound(21).unwrap_or(0);
            }
        } else if h.time_until_lured > 0 {
            h.time_until_lured -= speed;
            let mut tease = 0.15f32;
            if h.time_until_lured < 20 {
                tease += (20 - h.time_until_lured) as f32 * 0.05;
            } else if h.time_until_lured < 40 {
                tease += (40 - h.time_until_lured) as f32 * 0.02;
            } else if h.time_until_lured < 60 {
                tease += (60 - h.time_until_lured) as f32 * 0.01;
            }
            let r = &mut player.world.random;
            if r.next_float() < tease {
                // a splash where a fish is teasing the bait
                let angle = (r.next_float() * 360.0) * (std::f64::consts::PI / 180.0) as f32;
                let distance = r.next_float() * 35.0 + 25.0;
                let fish = [
                    h.position.x + f64::from(trig::sin(f64::from(angle)) * distance) * 0.1,
                    f64::from(h.position.y.floor() as f32 + 1.0),
                    h.position.z + f64::from(trig::cos(f64::from(angle)) * distance) * 0.1,
                ];
                if Self::water_block(facts, player, fish) {
                    let count = 2 + player.world.random.next_int_bound(2).unwrap_or(0) as u32;
                    send(ParticleType::Splash, fish, [f64::from(0.1f32), 0.0, f64::from(0.1f32)], 0.0, count);
                }
            }
            if h.time_until_lured <= 0 {
                h.fish_angle = player.world.random.next_float() * 360.0;
                h.time_until_hooked = 20 + player.world.random.next_int_bound(61).unwrap_or(0);
            }
        } else {
            h.time_until_lured = 100 + player.world.random.next_int_bound(501).unwrap_or(0) - h.lure;
        }
    }

    /// `FishingHook.tick`; `holds_rod`: a rod in the hand (else it goes).
    pub fn tick(&mut self, player: &mut Player, drops: Option<&Drops>, mut particles: Option<&mut Particles>, holds_rod: bool) {
        let Some(mut h) = self.hook.take() else { return };
        let Some(d) = drops else { return };
        let facts = &d.facts;
        let owner = player.motion.position;
        // shouldStopFishing: a rod in the hand, within 32 blocks
        let d2 = (h.position.x - owner.x).powi(2) + (h.position.y - owner.y).powi(2) + (h.position.z - owner.z).powi(2);
        if !holds_rod || d2 > 1024.0 {
            return;
        }
        h.previous = h.position;
        if h.on_ground {
            h.life += 1;
            if h.life >= 1200 {
                return;
            }
        } else {
            h.life = 0;
        }
        let b = [h.position.x.floor() as i32, h.position.y.floor() as i32, h.position.z.floor() as i32];
        let liquid = Self::water_height(facts, player, b[0], b[1], b[2]).map_or(0.0, |w| w.0);
        let in_water = liquid > 0.0;
        match h.state {
            State::Flying => {
                if in_water {
                    h.velocity = Vec3::new(h.velocity.x * 0.3, h.velocity.y * 0.2, h.velocity.z * 0.3);
                    h.state = State::Bobbing;
                    self.hook = Some(h);
                    return;
                }
                // checkCollision: a dropped item it touches (`canHitEntity`)
                let bb = bounds(h.position);
                let (lo, hi) = (bb.min_position(), bb.max_position());
                let touches = |b: Aabb| {
                    let (a, z) = (b.min_position(), b.max_position());
                    a.x < hi.x && lo.x < z.x && a.y < hi.y && lo.y < z.y && a.z < hi.z && lo.z < z.z
                };
                if let Some(id) = d.items.iter().find(|i| touches(i.bounds())).map(|i| i.id) {
                    h.state = State::Hooked(id);
                    h.velocity = Vec3::ZERO;
                    self.hook = Some(h);
                    return;
                }
                // checkCollision: the block the path hits before the move, then `onHitBlock`'s rebound
                let to = h.position.add_vector(h.velocity);
                let world = &player.world;
                let binding = player.collisions();
                let mut scene = SceneCollisions { world, binding, subject: None };
                let hit = traverse_blocks(h.position, to, 1024, |p: BlockPos| {
                    let state = world.block(p.x, p.y, p.z);
                    if facts.is_air(state) {
                        return None;
                    }
                    let shape = binding.collision_shape(&mut scene, state, [p.x, p.y, p.z]).ok()?;
                    shape.clip(h.position, to, p)
                });
                if let Some(hit) = hit.ok().flatten() {
                    h.velocity = rebound(h.velocity, hit.location, h.position);
                }
            }
            State::Hooked(id) => {
                // updateHookedEntity: on the hooked item at 0.8 of its height
                let hooked = d.items.iter().find(|i| i.id == id).map(|i| i.position);
                match hooked {
                    Some(at) => {
                        let height = horizon_motion_core::entities::ItemEntity::WIDTH;
                        h.position = Vec3::new(at.x, at.y + height * 0.8, at.z);
                    }
                    None => h.state = State::Flying,
                }
                self.hook = Some(h);
                return;
            }
            State::Bobbing => {
                let v = h.velocity;
                let mut force = h.position.y + v.y - f64::from(b[1]) - f64::from(liquid);
                if force.abs() < 0.01 {
                    force += force.signum() * 0.1;
                }
                let r = f64::from(player.world.random.next_float());
                h.velocity = Vec3::new(v.x * 0.9, v.y - force * r * 0.2, v.z * 0.9);
                if h.nibble <= 0 && h.time_until_hooked <= 0 {
                    h.open_water = true;
                } else {
                    h.open_water = h.open_water && h.out_of_water < 10 && Self::calculate_open_water(facts, player, b);
                }
                if in_water {
                    h.out_of_water = (h.out_of_water - 1).max(0);
                    if h.nibble > 0 {
                        let r = &mut player.world.random;
                        let dip = -0.1 * f64::from(r.next_float()) * f64::from(r.next_float());
                        h.velocity.y += dip;
                    }
                    Self::catching_fish(&mut h, player, facts, &mut particles, b);
                } else {
                    h.out_of_water = (h.out_of_water + 1).min(10);
                }
            }
        }
        if !in_water && !h.on_ground {
            h.velocity.y -= 0.03;
        }
        let mut scene = SceneCollisions { world: &player.world, binding: player.collisions(), subject: None };
        if let Ok(moved) = scene.resolve(bounds(h.position), h.velocity, 0.0, h.on_ground) {
            let horizontal = (moved.x - h.velocity.x).abs() > 1.0e-7 || (moved.z - h.velocity.z).abs() > 1.0e-7;
            h.on_ground = h.velocity.y < 0.0 && moved.y > h.velocity.y;
            h.position = Vec3::new(h.position.x + moved.x, h.position.y + moved.y, h.position.z + moved.z);
            if h.state == State::Flying && (h.on_ground || horizontal) {
                h.velocity = Vec3::ZERO;
            }
        }
        h.velocity = Vec3::new(h.velocity.x * 0.92, h.velocity.y * 0.92, h.velocity.z * 0.92);
        self.hook = Some(h);
    }

    /// Whether a fish is on the hook now (`nibble`), and the hook's state, for tests.
    pub fn status(&self) -> Option<(bool, String)> {
        self.hook.as_ref().map(|h| (h.nibble > 0, format!("{:?} lured {} hooked {} open {}", h.state, h.time_until_lured, h.time_until_hooked, h.open_water)))
    }

    /// The hook's position this frame.
    fn hook_position(&self, alpha: f64) -> Option<[f64; 3]> {
        let h = self.hook.as_ref()?;
        let lerp = |a: f64, b: f64| a + (b - a) * alpha;
        Some([lerp(h.previous.x, h.position.x), lerp(h.previous.y, h.position.y), lerp(h.previous.z, h.position.z)])
    }

    /// `FishingHookRenderer.getPlayerHandPos` in first person: on the near
    /// plane (`Camera.getNearPlane(fov).getPointOnPlane(0.525, -0.1)`, right
    /// arm), turned with the swing. `fov` the vertical field of view in
    /// degrees, `aspect` width / height, `swing` the attack animation 0..1.
    pub fn rod_hand_position(eye: [f64; 3], yaw: f32, pitch: f32, fov: f32, aspect: f64, swing: f32) -> [f64; 3] {
        let swing = trig::sin(f64::from(swing.sqrt() * std::f32::consts::PI));
        let view = {
            let (y, p) = (yaw.to_radians(), pitch.to_radians());
            glam::DVec3::new(f64::from(-y.sin() * p.cos()), f64::from(-p.sin()), f64::from(y.cos() * p.cos()))
        };
        let height = (f64::from(fov * (std::f64::consts::PI / 180.0) as f32) / 2.0).tan() * 0.05;
        let left = -view.cross(glam::DVec3::Y).normalize_or_zero();
        let up = view.cross(left).normalize_or_zero();
        let point = view * 0.05 + up * (height * -0.1) - left * (height * aspect * 0.525);
        let point = point * (960.0 / f64::from(fov));
        // Vec3.yRot(swing * 0.5), then xRot(-swing * 0.7)
        let (s, c) = (f64::from(trig::sin(f64::from(swing * 0.5))), f64::from(trig::cos(f64::from(swing * 0.5))));
        let point = glam::DVec3::new(point.x * c + point.z * s, point.y, point.z * c - point.x * s);
        let (s, c) = (f64::from(trig::sin(f64::from(-swing * 0.7))), f64::from(trig::cos(f64::from(-swing * 0.7))));
        let point = glam::DVec3::new(point.x, point.y * c + point.z * s, point.z * c - point.y * s);
        [eye[0] + point.x, eye[1] + point.y, eye[2] + point.z]
    }

    /// `FishingHookRenderer`: the bobber (a camera-facing half-block quad of
    /// `entity/fishing/fishing_hook`), drawn into the world image.
    pub fn draw_bobber(&self, r: &mut crate::raster::Raster, cam: &crate::raster::Camera, gui: &mut crate::gui::Gui, partial: f32) {
        let Some(p) = self.hook_position(f64::from(partial)) else { return };
        if let Some((w, h, px)) = gui.sprite_pixels("entity/fishing/fishing_hook") {
            r.billboard(cam, p, 0.5, &px, w, h);
        }
    }
    /// `FishingHookRenderer`: the line, 16 black segments sagging from a
    /// quarter block above the hook to `hand`, onto the screen.
    pub fn line(&self, partial: f32, hand: [f64; 3]) -> Vec<[f64; 6]> {
        let Some(hook) = self.hook_position(f64::from(partial)) else { return Vec::new() };
        let offset = [hand[0] - hook[0], hand[1] - (hook[1] + 0.25), hand[2] - hook[2]].map(|v| v as f32);
        let point = |a: f32| {
            let y = offset[1] * (a * a + a) * 0.5 + 0.25;
            [hook[0] + f64::from(offset[0] * a), hook[1] + f64::from(y), hook[2] + f64::from(offset[2] * a)]
        };
        (0..16)
            .map(|i| {
                let (s, e) = (point(i as f32 / 16.0), point((i + 1) as f32 / 16.0));
                [s[0], s[1], s[2], e[0], e[1], e[2]]
            })
            .collect()
    }
}
