//! Minecarts and end crystals, the entities the items place.
//!
//! Minecarts are Horizon's game/minecarts.rs (`AbstractMinecart` with
//! `OldMinecartBehavior`): following rails and slopes, powered rails'
//! boost and halt, activator rails (ejecting the rider, priming TNT,
//! disabling a hopper cart), coming off the track, riding with the rider's
//! push, the player and other carts pushing, `MinecartItem` placement,
//! `VehicleEntity` hurting and breaking, the furnace cart's fuel and push,
//! the TNT cart's fuse, flash and blast, and `AbstractMinecartRenderer`'s
//! rail-following render with its display block.
//!
//! End crystals are game/dragon.rs's: `EndCrystalItem.useOn` (on obsidian
//! or bedrock with two free blocks above), `EndCrystal.hurtServer` (any hit
//! but an explosion's sets off a power 6 blast; a blast just removes it),
//! drawn as `EndCrystalRenderer` with `end_crystal::poses`.
use crate::mobs::MobTextures;
use crate::raster::{Camera, Raster};
use horizon_core::geometry::{Aabb, Vec3, trig};
use horizon_core::random::{LegacyRandom, RandomSource};
use horizon_motion_core::blocks::{BlockFacts, Fluid};
use horizon_motion_core::items::ItemStack;
use horizon_motion_core::mesher::Vertex;
use horizon_motion_core::mobs::{Part, anim::Poses, render};
use horizon_render_core::world::World;
use horizon_world::registry::{BlockRegistry, BlockStateId};

pub const FILE: &str = "carts.tns";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CartKind {
    Rideable,
    Chest,
    Hopper,
    Furnace,
    Tnt,
    CommandBlock,
}
impl CartKind {
    pub fn from_id(id: &str) -> Option<Self> {
        Some(match id.strip_prefix("minecraft:")? {
            "minecart" => Self::Rideable,
            "chest_minecart" => Self::Chest,
            "hopper_minecart" => Self::Hopper,
            "furnace_minecart" => Self::Furnace,
            "tnt_minecart" => Self::Tnt,
            "command_block_minecart" => Self::CommandBlock,
            _ => return None,
        })
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::Rideable => "minecraft:minecart",
            Self::Chest => "minecraft:chest_minecart",
            Self::Hopper => "minecraft:hopper_minecart",
            Self::Furnace => "minecraft:furnace_minecart",
            Self::Tnt => "minecraft:tnt_minecart",
            Self::CommandBlock => "minecraft:command_block_minecart",
        }
    }
    fn code(self) -> u8 {
        self as u8
    }
    fn from_code(c: u8) -> Option<Self> {
        [Self::Rideable, Self::Chest, Self::Hopper, Self::Furnace, Self::Tnt, Self::CommandBlock].get(usize::from(c)).copied()
    }
    fn slots(self) -> usize {
        match self {
            Self::Chest => 27,
            Self::Hopper => 5,
            _ => 0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Minecart {
    pub id: u32,
    pub kind: CartKind,
    pub position: Vec3,
    pub previous: Vec3,
    pub velocity: Vec3,
    pub yaw: f32,
    pub previous_yaw: f32,
    flipped: bool,
    on_ground: bool,
    horizontal_collision: bool,
    fall_distance: f64,
    pub hurt_time: i32,
    pub hurt_dir: i32,
    pub damage: f32,
    /// a chest or hopper cart's slots
    pub items: Vec<Option<ItemStack>>,
    /// furnace carts: fuel ticks and `MinecartFurnace.push`
    pub fuel: i32,
    pub push: Vec3,
    /// TNT carts: ticks to the blast, -1 when not primed
    pub fuse: i32,
    /// hopper carts: an unpowered activator rail enables them
    pub enabled: bool,
}
pub const WIDTH: f64 = 0.98;
pub const HEIGHT: f64 = 0.7;
/// `getDefaultDisplayOffset`, sixteenths of a block.
fn display_offset(kind: CartKind) -> f64 {
    if kind == CartKind::Hopper { 1.0 } else { 6.0 }
}
/// `MinecartFurnace.calculateNewPushAlong`.
fn push_along(push: Vec3, movement: Vec3) -> Vec3 {
    if push.horizontal_distance_squared() > 1.0e-4 && movement.horizontal_distance_squared() > 0.001 {
        push.projected_on(movement).normalize().scale(push.length())
    } else {
        push
    }
}
/// The cart's passenger attachment less the player's vehicle attachment.
pub const SEAT: f64 = 0.1875 - 0.6;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    NorthSouth,
    EastWest,
    AscendingEast,
    AscendingWest,
    AscendingNorth,
    AscendingSouth,
    SouthEast,
    SouthWest,
    NorthWest,
    NorthEast,
}
impl Shape {
    fn parse(s: &str) -> Self {
        match s {
            "east_west" => Self::EastWest,
            "ascending_east" => Self::AscendingEast,
            "ascending_west" => Self::AscendingWest,
            "ascending_north" => Self::AscendingNorth,
            "ascending_south" => Self::AscendingSouth,
            "south_east" => Self::SouthEast,
            "south_west" => Self::SouthWest,
            "north_west" => Self::NorthWest,
            "north_east" => Self::NorthEast,
            _ => Self::NorthSouth,
        }
    }
    fn is_slope(self) -> bool {
        matches!(self, Self::AscendingEast | Self::AscendingWest | Self::AscendingNorth | Self::AscendingSouth)
    }
    /// `AbstractMinecart.EXITS`.
    fn exits(self) -> ([i32; 3], [i32; 3]) {
        let (w, e, n, s) = ([-1, 0, 0], [1, 0, 0], [0, 0, -1], [0, 0, 1]);
        let below = |v: [i32; 3]| [v[0], -1, v[2]];
        match self {
            Self::NorthSouth => (n, s),
            Self::EastWest => (w, e),
            Self::AscendingEast => (below(w), e),
            Self::AscendingWest => (w, below(e)),
            Self::AscendingNorth => (n, below(s)),
            Self::AscendingSouth => (below(n), s),
            Self::SouthEast => (s, e),
            Self::SouthWest => (s, w),
            Self::NorthWest => (n, w),
            Self::NorthEast => (n, e),
        }
    }
}
pub struct Rail {
    name: &'static str,
    shape: Shape,
    powered: bool,
}

/// An end crystal (dragon.rs `Crystal`).
#[derive(Clone, Debug)]
pub struct Crystal {
    pub position: Vec3,
    pub show_bottom: bool,
    pub time: i32,
}

/// What the level must do for the carts and crystals.
pub enum Effect {
    /// a blast: where, its power
    Explode([f64; 3], f32),
    /// items dropped where the thing broke
    Drops(Vec<ItemStack>, [f64; 3]),
    /// the rider let off here (the activator rail, a broken cart)
    Dismount([f64; 3]),
}

/// What is under the crosshair.
#[derive(Clone, Copy, Debug)]
pub enum Picked {
    Cart(usize),
    Crystal(usize),
}

/// The world as a cart sees it.
pub struct CartWorld<'a> {
    pub world: &'a World,
    pub registry: &'a BlockRegistry,
    pub facts: &'a BlockFacts,
    pub collisions: &'a horizon_world::block_collision::BlockCollisionRegistry<'static>,
}
impl CartWorld<'_> {
    fn rail(&self, x: i32, y: i32, z: i32) -> Option<Rail> {
        let state = self.world.block(x, y, z);
        let s = self.registry.state(state)?;
        let name: &'static str = match &*s.name {
            "minecraft:rail" => "minecraft:rail",
            "minecraft:powered_rail" => "minecraft:powered_rail",
            "minecraft:detector_rail" => "minecraft:detector_rail",
            "minecraft:activator_rail" => "minecraft:activator_rail",
            _ => return None,
        };
        let shape = Shape::parse(s.properties.get("shape").map_or("", |v| v.as_str()));
        let powered = s.properties.get("powered").is_some_and(|v| v.as_str() == "true");
        Some(Rail { name, shape, powered })
    }
    /// `getCurrentBlockPosOrRailBelow`.
    fn rail_block(&self, p: Vec3) -> [i32; 3] {
        let (x, y, z) = (p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32);
        if self.rail(x, y - 1, z).is_some() { [x, y - 1, z] } else { [x, y, z] }
    }
    fn conductor(&self, x: i32, y: i32, z: i32) -> bool {
        self.facts.get(self.world.block(x, y, z)).full_collision
    }
    fn in_water(&self, c: &Minecart) -> bool {
        let p = c.position;
        self.facts.get(self.world.block(p.x.floor() as i32, (p.y + 0.1).floor() as i32, p.z.floor() as i32)).fluid == Fluid::Water
    }
    fn in_lava(&self, c: &Minecart) -> bool {
        let p = c.position;
        self.facts.get(self.world.block(p.x.floor() as i32, (p.y + 0.1).floor() as i32, p.z.floor() as i32)).fluid == Fluid::Lava
    }
    /// `OldMinecartBehavior.getPos`.
    fn rail_pos(&self, x: f64, y: f64, z: f64) -> Option<[f64; 3]> {
        let [xt, yt, zt] = self.rail_block(Vec3::new(x, y, z));
        let rail = self.rail(xt, yt, zt)?;
        let (e0, e1) = rail.shape.exits();
        let (fx, fy, fz) = (f64::from(xt), f64::from(yt), f64::from(zt));
        let x0 = fx + 0.5 + f64::from(e0[0]) * 0.5;
        let y0 = fy + 0.0625 + f64::from(e0[1]) * 0.5;
        let z0 = fz + 0.5 + f64::from(e0[2]) * 0.5;
        let x1 = fx + 0.5 + f64::from(e1[0]) * 0.5;
        let y1 = fy + 0.0625 + f64::from(e1[1]) * 0.5;
        let z1 = fz + 0.5 + f64::from(e1[2]) * 0.5;
        let (xd, yd, zd) = (x1 - x0, (y1 - y0) * 2.0, z1 - z0);
        let progress = if xd == 0.0 {
            z - fz
        } else if zd == 0.0 {
            x - fx
        } else {
            ((x - x0) * xd + (z - z0) * zd) * 2.0
        };
        let mut out = [x0 + xd * progress, y0 + yd * progress, z0 + zd * progress];
        if yd < 0.0 {
            out[1] += 1.0;
        } else if yd > 0.0 {
            out[1] += 0.5;
        }
        Some(out)
    }
    /// `OldMinecartBehavior.getPosOffs`.
    fn rail_pos_offs(&self, mut x: f64, y: f64, mut z: f64, offs: f64) -> Option<[f64; 3]> {
        let [xt, yt, zt] = self.rail_block(Vec3::new(x, y, z));
        let rail = self.rail(xt, yt, zt)?;
        let mut y = f64::from(yt) + if rail.shape.is_slope() { 1.0 } else { 0.0 };
        let (e0, e1) = rail.shape.exits();
        let (mut xd, mut zd) = (f64::from(e1[0] - e0[0]), f64::from(e1[2] - e0[2]));
        let dd = xd.hypot(zd);
        xd /= dd;
        zd /= dd;
        x += xd * offs;
        z += zd * offs;
        let at = |e: [i32; 3]| x.floor() as i32 - xt == e[0] && z.floor() as i32 - zt == e[2];
        if e0[1] != 0 && at(e0) {
            y += f64::from(e0[1]);
        } else if e1[1] != 0 && at(e1) {
            y += f64::from(e1[1]);
        }
        self.rail_pos(x, y, z)
    }
    /// Entity.move for a cart: collisions zero the blocked components.
    fn move_cart(&self, c: &mut Minecart, delta: Vec3) {
        let mut scene = horizon_render_core::collisions::SceneCollisions { world: self.world, binding: self.collisions, subject: None };
        if let Ok(moved) = scene.resolve(c.bounds(), delta, 0.0, c.on_ground) {
            c.position = Vec3::new(c.position.x + moved.x, c.position.y + moved.y, c.position.z + moved.z);
            c.on_ground = delta.y < 0.0 && moved.y > delta.y;
            c.horizontal_collision = (moved.x - delta.x).abs() > 1.0e-7 || (moved.z - delta.z).abs() > 1.0e-7;
            if (moved.x - delta.x).abs() > 1.0e-7 {
                c.velocity.x = 0.0;
            }
            if (moved.z - delta.z).abs() > 1.0e-7 {
                c.velocity.z = 0.0;
            }
            if (moved.y - delta.y).abs() > 1.0e-7 {
                c.velocity.y = 0.0;
            }
            if c.on_ground || moved.y >= 0.0 {
                c.fall_distance = 0.0;
            } else {
                c.fall_distance -= moved.y;
            }
        }
    }
    fn max_speed(&self, c: &Minecart) -> f64 {
        let water = self.in_water(c);
        let base = if water { 0.2 } else { 0.4 };
        if c.kind == CartKind::Furnace { base * if water { 0.75 } else { 0.5 } } else { base }
    }
    /// `applyNaturalSlowdown` (with `MinecartFurnace`'s push).
    fn natural_slowdown(&self, c: &mut Minecart, ridden: bool, factor: f64) -> Vec3 {
        let mut v = c.velocity;
        let water = self.in_water(c);
        if c.kind == CartKind::Furnace {
            if c.push.length_squared() > 1.0e-7 {
                c.push = push_along(c.push, v);
                v = Vec3::new(v.x * 0.8 + c.push.x, 0.0, v.z * 0.8 + c.push.z);
                if water {
                    v = Vec3::new(v.x * 0.1, 0.0, v.z * 0.1);
                }
            } else {
                v = Vec3::new(v.x * 0.98, 0.0, v.z * 0.98);
            }
        }
        let f = if ridden { 0.997 } else { factor };
        let mut out = Vec3::new(v.x * f, 0.0, v.z * f);
        if water {
            out = Vec3::new(out.x * 0.95, 0.0, out.z * 0.95);
        }
        out
    }
    /// `OldMinecartBehavior.moveAlongTrack`.
    fn move_along_track(&self, c: &mut Minecart, pos: [i32; 3], rail: &Rail, intent: [f64; 2], ridden: bool) {
        c.fall_distance = 0.0;
        let (x, z) = (c.position.x, c.position.z);
        let old = self.rail_pos(x, c.position.y, z);
        let mut y = f64::from(pos[1]);
        let (mut power, mut halt) = (false, false);
        if rail.name == "minecraft:powered_rail" {
            power = rail.powered;
            halt = !power;
        }
        let slide = if self.in_water(c) { 0.0078125 * 0.2 } else { 0.0078125 };
        match rail.shape {
            Shape::AscendingEast => c.velocity.x -= slide,
            Shape::AscendingWest => c.velocity.x += slide,
            Shape::AscendingNorth => c.velocity.z += slide,
            Shape::AscendingSouth => c.velocity.z -= slide,
            _ => {}
        }
        if rail.shape.is_slope() {
            y += 1.0;
        }
        let (e0, e1) = rail.shape.exits();
        let (mut xd, mut zd) = (f64::from(e1[0] - e0[0]), f64::from(e1[2] - e0[2]));
        let length = xd.hypot(zd);
        if c.velocity.x * xd + c.velocity.z * zd < 0.0 {
            xd = -xd;
            zd = -zd;
        }
        let pow = c.horizontal().min(2.0);
        c.velocity = Vec3::new(pow * xd / length, c.velocity.y, pow * zd / length);
        if ridden && (intent[0] != 0.0 || intent[1] != 0.0) && c.velocity.x.powi(2) + c.velocity.z.powi(2) < 0.01 {
            c.velocity.x += intent[0] * 0.001;
            c.velocity.z += intent[1] * 0.001;
            halt = false;
        }
        if halt {
            if c.horizontal() < 0.03 {
                c.velocity = Vec3::ZERO;
            } else {
                c.velocity = Vec3::new(c.velocity.x * 0.5, 0.0, c.velocity.z * 0.5);
            }
        }
        let (fx, fz) = (f64::from(pos[0]), f64::from(pos[2]));
        let x0 = fx + 0.5 + f64::from(e0[0]) * 0.5;
        let z0 = fz + 0.5 + f64::from(e0[2]) * 0.5;
        let x1 = fx + 0.5 + f64::from(e1[0]) * 0.5;
        let z1 = fz + 0.5 + f64::from(e1[2]) * 0.5;
        let (xd, zd) = (x1 - x0, z1 - z0);
        let progress = if xd == 0.0 {
            z - fz
        } else if zd == 0.0 {
            x - fx
        } else {
            ((x - x0) * xd + (z - z0) * zd) * 2.0
        };
        c.position = Vec3::new(x0 + xd * progress, y, z0 + zd * progress);
        let scale = if ridden { 0.75 } else { 1.0 };
        let max = self.max_speed(c);
        let delta = Vec3::new((scale * c.velocity.x).clamp(-max, max), 0.0, (scale * c.velocity.z).clamp(-max, max));
        self.move_cart(c, delta);
        let at = |e: [i32; 3], c: &Minecart| c.position.x.floor() as i32 - pos[0] == e[0] && c.position.z.floor() as i32 - pos[2] == e[2];
        if e0[1] != 0 && at(e0, c) {
            c.position.y += f64::from(e0[1]);
        } else if e1[1] != 0 && at(e1, c) {
            c.position.y += f64::from(e1[1]);
        }
        c.velocity = self.natural_slowdown(c, ridden, 0.96);
        if let (Some(new), Some(old)) = (self.rail_pos(c.position.x, c.position.y, c.position.z), old) {
            let speed = (old[1] - new[1]) * 0.05;
            let h = c.horizontal();
            if h > 0.0 {
                c.velocity.x *= (h + speed) / h;
                c.velocity.z *= (h + speed) / h;
            }
            c.position.y = new[1];
        }
        let (xn, zn) = (c.position.x.floor() as i32, c.position.z.floor() as i32);
        if xn != pos[0] || zn != pos[2] {
            let h = c.horizontal();
            c.velocity = Vec3::new(h * f64::from(xn - pos[0]), c.velocity.y, h * f64::from(zn - pos[2]));
        }
        if power {
            let h = c.horizontal();
            if h > 0.01 {
                c.velocity.x += c.velocity.x / h * 0.06;
                c.velocity.z += c.velocity.z / h * 0.06;
            } else if rail.shape == Shape::EastWest {
                if self.conductor(pos[0] - 1, pos[1], pos[2]) {
                    c.velocity.x = 0.02;
                } else if self.conductor(pos[0] + 1, pos[1], pos[2]) {
                    c.velocity.x = -0.02;
                }
            } else if rail.shape == Shape::NorthSouth {
                if self.conductor(pos[0], pos[1], pos[2] - 1) {
                    c.velocity.z = 0.02;
                } else if self.conductor(pos[0], pos[1], pos[2] + 1) {
                    c.velocity.z = -0.02;
                }
            }
        }
    }
    /// `comeOffTrack`.
    fn come_off_track(&self, c: &mut Minecart) {
        let max = self.max_speed(c);
        c.velocity.x = c.velocity.x.clamp(-max, max);
        c.velocity.z = c.velocity.z.clamp(-max, max);
        if c.on_ground {
            c.velocity = Vec3::new(c.velocity.x * 0.5, c.velocity.y * 0.5, c.velocity.z * 0.5);
        }
        let v = c.velocity;
        let fall = c.fall_distance;
        self.move_cart(c, v);
        if !c.on_ground {
            c.velocity = Vec3::new(c.velocity.x * 0.95, c.velocity.y * 0.95, c.velocity.z * 0.95);
        } else if c.kind == CartKind::Tnt && fall >= 3.0 {
            // MinecartTNT.causeFallDamage
            c.fuse = 0;
            c.velocity = Vec3::new(c.velocity.x, fall / 10.0, c.velocity.z);
        }
    }
}

impl Minecart {
    pub fn new(id: u32, kind: CartKind, position: Vec3) -> Self {
        Self {
            id,
            kind,
            position,
            previous: position,
            velocity: Vec3::ZERO,
            yaw: 0.0,
            previous_yaw: 0.0,
            flipped: false,
            on_ground: false,
            horizontal_collision: false,
            fall_distance: 0.0,
            hurt_time: 0,
            hurt_dir: 1,
            damage: 0.0,
            items: vec![None; kind.slots()],
            fuel: 0,
            push: Vec3::ZERO,
            fuse: -1,
            enabled: true,
        }
    }
    pub fn bounds(&self) -> Aabb {
        let (w, p) = (WIDTH / 2.0, self.position);
        Aabb::new(Vec3::new(p.x - w, p.y, p.z - w), Vec3::new(p.x + w, p.y + HEIGHT, p.z + w))
    }
    fn horizontal(&self) -> f64 {
        self.velocity.x.hypot(self.velocity.z)
    }
}

/// The slab along `dir` from `eye` through a box: the distance in, if hit.
fn ray_box(eye: [f64; 3], dir: [f64; 3], reach: f64, lo: [f64; 3], hi: [f64; 3]) -> Option<f64> {
    let (mut t0, mut t1) = (0.0f64, reach);
    for k in 0..3 {
        if dir[k].abs() < 1e-9 {
            if eye[k] < lo[k] || eye[k] > hi[k] {
                return None;
            }
            continue;
        }
        let (mut ta, mut tb) = ((lo[k] - eye[k]) / dir[k], (hi[k] - eye[k]) / dir[k]);
        if ta > tb {
            std::mem::swap(&mut ta, &mut tb);
        }
        t0 = t0.max(ta);
        t1 = t1.min(tb);
    }
    (t0 <= t1).then_some(t0)
}

#[derive(Default)]
pub struct Carts {
    pub list: Vec<Minecart>,
    pub crystals: Vec<Crystal>,
    next_id: u32,
    /// the cart the player rides
    pub riding: Option<u32>,
    /// the cart model, then the crystal's
    models: Vec<Part>,
    random: Option<LegacyRandom>,
}

impl Carts {
    pub fn new(models: Vec<Part>, seed: i64) -> Self {
        Self { models, random: Some(LegacyRandom::new(seed ^ 0x6361_7274)), ..Default::default() }
    }
    fn random(&mut self) -> &mut LegacyRandom {
        self.random.get_or_insert_with(|| LegacyRandom::new(0))
    }

    /// `MinecartItem.useOn`: a cart of the item's kind on the clicked rail.
    pub fn place_cart(&mut self, w: &CartWorld, block: [i32; 3], item: &str) -> bool {
        let Some(kind) = CartKind::from_id(item) else { return false };
        let Some(rail) = w.rail(block[0], block[1], block[2]) else { return false };
        let offset = if rail.shape.is_slope() { 0.5 } else { 0.0 };
        let at = Vec3::new(f64::from(block[0]) + 0.5, f64::from(block[1]) + 0.0625 + offset, f64::from(block[2]) + 0.5);
        self.next_id += 1;
        self.list.push(Minecart::new(self.next_id, kind, at));
        true
    }

    /// `EndCrystalItem.useOn`: on obsidian or bedrock, air above and no
    /// entity in the two blocks over it (`others`: boxes of the player and
    /// the mobs).
    pub fn place_crystal(&mut self, w: &CartWorld, block: [i32; 3], others: &[Aabb]) -> bool {
        let state = w.world.block(block[0], block[1], block[2]);
        let Some(s) = w.registry.state(state) else { return false };
        if !matches!(&*s.name, "minecraft:obsidian" | "minecraft:bedrock") {
            return false;
        }
        let above = [block[0], block[1] + 1, block[2]];
        if !w.facts.is_air(w.world.block(above[0], above[1], above[2])) {
            return false;
        }
        let (x, y, z) = (f64::from(above[0]), f64::from(above[1]), f64::from(above[2]));
        let room = Aabb::new(Vec3::new(x, y, z), Vec3::new(x + 1.0, y + 2.0, z + 1.0));
        if others.iter().any(|b| b.intersects(room)) || self.list.iter().any(|c| c.bounds().intersects(room)) || self.crystals.iter().any(|c| crystal_bounds(c).intersects(room)) {
            return false;
        }
        let time = self.random().next_int_bound(100_000).unwrap_or(0);
        self.crystals.push(Crystal { position: Vec3::new(x + 0.5, y, z + 0.5), show_bottom: false, time });
        true
    }

    /// The cart or crystal along the look within `reach`, and its distance.
    pub fn picked(&self, eye: [f64; 3], dir: [f64; 3], reach: f64) -> Option<(Picked, f64)> {
        let mut best: Option<(Picked, f64)> = None;
        let mut try_box = |p: Picked, b: Aabb| {
            let (lo, hi) = (b.min_position(), b.max_position());
            if let Some(t) = ray_box(eye, dir, reach, [lo.x, lo.y, lo.z], [hi.x, hi.y, hi.z])
                && best.is_none_or(|b| t < b.1)
            {
                best = Some((p, t));
            }
        };
        for (i, c) in self.list.iter().enumerate() {
            if Some(c.id) != self.riding {
                try_box(Picked::Cart(i), c.bounds());
            }
        }
        for (i, c) in self.crystals.iter().enumerate() {
            try_box(Picked::Crystal(i), crystal_bounds(c));
        }
        best
    }

    /// `interact_cart`: board a rideable cart, fuel a furnace cart with
    /// coal, light a TNT cart. True when it did something; `consume` set
    /// when the held item is used up by one.
    pub fn interact(&mut self, i: usize, held: Option<&str>, player_feet: Vec3, sneaking: bool) -> (bool, bool) {
        let c = &mut self.list[i];
        match c.kind {
            CartKind::Rideable => {
                if sneaking || self.riding.is_some() {
                    return (false, false);
                }
                self.riding = Some(c.id);
                (true, false)
            }
            CartKind::Furnace => {
                let fuel = held.is_some_and(|s| matches!(s, "minecraft:coal" | "minecraft:charcoal"));
                if fuel && c.fuel + 3600 <= 32000 {
                    c.fuel += 3600;
                    c.push = Vec3::new(c.position.x - player_feet.x, 0.0, c.position.z - player_feet.z);
                    return (true, true);
                }
                (false, false)
            }
            CartKind::Tnt => {
                let lighter = held.is_some_and(|s| matches!(s, "minecraft:flint_and_steel" | "minecraft:fire_charge"));
                if !lighter || c.fuse >= 0 {
                    return (false, false);
                }
                c.fuse = 80;
                (true, false)
            }
            // the chest and hopper carts' menus are not in the port; the
            // command block cart needs a game master
            _ => (false, false),
        }
    }

    /// `hurt_cart` (`VehicleEntity.hurtServer`): shaken, damage added, broken
    /// past 40 (at once in creative); a moving or fire-hurt TNT cart primes
    /// instead.
    pub fn hurt_cart(&mut self, i: usize, damage: f32, creative: bool, fire: bool) -> Vec<Effect> {
        let mut fx = Vec::new();
        let destroyed = {
            let c = &mut self.list[i];
            c.hurt_dir = -c.hurt_dir;
            c.hurt_time = 10;
            c.damage += damage * 10.0;
            creative || c.damage > 40.0
        };
        if !destroyed {
            return fx;
        }
        let c = &self.list[i];
        let speed = c.velocity.x * c.velocity.x + c.velocity.z * c.velocity.z;
        if c.kind == CartKind::Tnt && (fire || speed >= f64::from(0.01f32)) {
            // MinecartTNT.destroy: prime instead of breaking
            if self.list[i].fuse < 0 {
                let r = self.random();
                let fuse = r.next_int_bound(20).unwrap_or(0) + r.next_int_bound(20).unwrap_or(0);
                self.list[i].fuse = fuse;
            }
            return fx;
        }
        let c = self.list.remove(i);
        if self.riding == Some(c.id) {
            self.riding = None;
            fx.push(Effect::Dismount([c.position.x, c.position.y + HEIGHT, c.position.z]));
        }
        let mut drops: Vec<ItemStack> = c.items.into_iter().flatten().collect();
        if !creative {
            drops.push(ItemStack::new(c.kind.id(), 1));
        }
        fx.push(Effect::Drops(drops, [c.position.x, c.position.y, c.position.z]));
        fx
    }

    /// `EndCrystal.hurtServer` by a hit: it goes, with a power 6 blast.
    pub fn hit_crystal(&mut self, i: usize) -> Vec<Effect> {
        let c = self.crystals.remove(i);
        vec![Effect::Explode([c.position.x, c.position.y, c.position.z], 6.0)]
    }

    /// A blast at `centre` of `radius`: the crystals it reaches go (an
    /// explosion sets none off); TNT carts it reaches prime, other carts take
    /// its damage (`ServerExplosion.hurtEntities`' impact, unshielded).
    pub fn explosion(&mut self, centre: [f64; 3], radius: f32) -> Vec<Effect> {
        let reach = f64::from(radius) * 2.0;
        let dist = |p: Vec3| ((p.x - centre[0]).powi(2) + (p.y - centre[1]).powi(2) + (p.z - centre[2]).powi(2)).sqrt();
        self.crystals.retain(|c| dist(c.position) / reach > 1.0);
        let mut fx = Vec::new();
        let mut i = 0;
        while i < self.list.len() {
            let d = dist(self.list[i].position) / reach;
            if d > 1.0 {
                i += 1;
                continue;
            }
            let impact = 1.0 - d;
            let damage = ((impact * impact + impact) / 2.0 * 7.0 * reach + 1.0) as f32;
            let before = self.list.len();
            if self.list[i].kind == CartKind::Tnt {
                fx.extend(self.hurt_cart(i, damage, false, true));
            } else {
                fx.extend(self.hurt_cart(i, damage, false, false));
            }
            if self.list.len() == before {
                i += 1;
            }
        }
        fx
    }

    /// `tick_carts` and `tick_cart_riding`, then the crystals' time: the
    /// player (`feet`, `bounds`, not riding) pushes the carts it walks into;
    /// `intent` is the rider's push. The ridden cart's new seat is returned
    /// with the effects.
    pub fn tick(&mut self, w: &CartWorld, feet: Vec3, bounds: Aabb, intent: [f64; 2]) -> (Vec<Effect>, Option<Vec3>) {
        let mut fx = Vec::new();
        // push_carts: the player walking into a cart
        if self.riding.is_none() {
            for c in &mut self.list {
                if !bounds.intersects(c.bounds()) {
                    continue;
                }
                let (mut xa, mut za) = (feet.x - c.position.x, feet.z - c.position.z);
                let dd = xa * xa + za * za;
                if dd < f64::from(1.0e-4f32) {
                    continue;
                }
                let d = dd.sqrt();
                let pow = (1.0 / d).min(1.0);
                xa = xa / d * pow * f64::from(0.1f32) * 0.5;
                za = za / d * pow * f64::from(0.1f32) * 0.5;
                c.velocity.x -= xa;
                c.velocity.z -= za;
            }
        }
        let mut seat = None;
        let ids: Vec<u32> = self.list.iter().map(|c| c.id).collect();
        for id in ids {
            let Some(i) = self.list.iter().position(|c| c.id == id) else { continue };
            let p = self.list[i].position;
            if !w.world.loaded(p.x.floor() as i32, p.z.floor() as i32) {
                continue;
            }
            let ridden = self.riding == Some(id);
            let mut c = self.list[i].clone();
            let (alive, eject) = self.tick_cart(w, &mut c, if ridden { intent } else { [0.0; 2] }, ridden, &mut fx);
            let Some(i) = self.list.iter().position(|c| c.id == id) else { continue };
            if alive {
                self.list[i] = c;
                self.push_from_cart(i);
                if ridden {
                    let c = &self.list[i];
                    if eject {
                        self.riding = None;
                        fx.push(Effect::Dismount(self.dismount_spot(w, i)));
                    } else {
                        seat = Some(Vec3::new(c.position.x, c.position.y + SEAT, c.position.z));
                    }
                }
            } else {
                if ridden {
                    self.riding = None;
                    fx.push(Effect::Dismount([c.position.x, c.position.y + HEIGHT, c.position.z]));
                }
                self.list.remove(i);
            }
        }
        // lavaHurt: a cart in lava breaks (a TNT cart primes)
        let mut i = 0;
        while i < self.list.len() {
            let before = self.list.len();
            if w.in_lava(&self.list[i]) {
                fx.extend(self.hurt_cart(i, 4.0, false, true));
            }
            if self.list.len() == before {
                i += 1;
            }
        }
        for c in &mut self.crystals {
            c.time += 1;
        }
        (fx, seat)
    }

    /// `AbstractMinecart.tick` for one cart: (still there, eject the rider).
    fn tick_cart(&mut self, w: &CartWorld, c: &mut Minecart, intent: [f64; 2], ridden: bool, fx: &mut Vec<Effect>) -> (bool, bool) {
        c.previous = c.position;
        c.previous_yaw = c.yaw;
        c.hurt_time = (c.hurt_time - 1).max(0);
        c.damage = (c.damage - 1.0).max(0.0);
        // applyGravity
        c.velocity.y -= if w.in_water(c) { 0.005 } else { 0.04 };
        let pos = w.rail_block(c.position);
        let mut eject = false;
        if let Some(rail) = w.rail(pos[0], pos[1], pos[2]) {
            w.move_along_track(c, pos, &rail, intent, ridden);
            if rail.name == "minecraft:activator_rail" {
                // activateMinecart
                match c.kind {
                    CartKind::Rideable if rail.powered => {
                        eject = ridden;
                        if c.hurt_time == 0 {
                            c.hurt_dir = -c.hurt_dir;
                            c.hurt_time = 10;
                            c.damage = 50.0;
                        }
                    }
                    CartKind::Tnt if rail.powered && c.fuse < 0 => c.fuse = 80,
                    CartKind::Hopper => c.enabled = !rail.powered,
                    _ => {}
                }
            }
        } else {
            w.come_off_track(c);
        }
        // the yaw from the movement, flipped when it turns around
        let (xd, zd) = (c.previous.x - c.position.x, c.previous.z - c.position.z);
        if xd * xd + zd * zd > 0.001 {
            c.yaw = zd.atan2(xd).to_degrees() as f32;
            if c.flipped {
                c.yaw += 180.0;
            }
        }
        let diff = (c.yaw - c.previous_yaw + 180.0).rem_euclid(360.0) - 180.0;
        if !(-170.0..170.0).contains(&diff) {
            c.yaw += 180.0;
            c.flipped = !c.flipped;
        }
        c.yaw %= 360.0;
        match c.kind {
            CartKind::Furnace => {
                if c.fuel > 0 {
                    c.fuel -= 1;
                }
                if c.fuel <= 0 {
                    c.push = Vec3::ZERO;
                }
            }
            CartKind::Tnt => {
                if c.fuse > 0 {
                    c.fuse -= 1;
                } else if c.fuse == 0 {
                    let speed = c.velocity.x * c.velocity.x + c.velocity.z * c.velocity.z;
                    fx.push(self.blast(c, speed));
                    return (false, false);
                }
                if c.horizontal_collision {
                    let speed = c.velocity.x * c.velocity.x + c.velocity.z * c.velocity.z;
                    if speed >= f64::from(0.01_f32) {
                        fx.push(self.blast(c, speed));
                        return (false, false);
                    }
                }
            }
            _ => {}
        }
        (true, eject)
    }

    /// `explode_cart`: 4 + random x 1.5 x speed (at most 5).
    fn blast(&mut self, c: &Minecart, speed_sqr: f64) -> Effect {
        let speed = speed_sqr.sqrt().min(5.0);
        let r = self.random().next_double();
        Effect::Explode([c.position.x, c.position.y, c.position.z], (4.0 + r * 1.5 * speed) as f32)
    }

    /// `push_from_cart`: carts in cart `i`'s box pushed apart (old movement:
    /// only along the pushed cart's facing).
    fn push_from_cart(&mut self, i: usize) {
        let reach = f64::from(0.2f32);
        let hitbox = self.list[i].bounds().inflate(Vec3::new(reach, 0.0, reach));
        for j in 0..self.list.len() {
            if j == i || !hitbox.intersects(self.list[j].bounds()) {
                continue;
            }
            let (this, other) = (&self.list[j], &self.list[i]);
            let (mut xa, mut za) = (other.position.x - this.position.x, other.position.z - this.position.z);
            let dd = xa * xa + za * za;
            if dd < f64::from(1.0e-4f32) {
                continue;
            }
            let d = dd.sqrt();
            xa /= d;
            za /= d;
            let pow = (1.0 / d).min(1.0);
            xa = xa * pow * f64::from(0.1f32) * 0.5;
            za = za * pow * f64::from(0.1f32) * 0.5;
            let dir = glam::DVec2::new(other.position.x - this.position.x, other.position.z - this.position.z).normalize_or_zero();
            let r = f64::from(this.yaw * 0.017453292f32);
            let facing = glam::DVec2::new(f64::from(trig::cos(r)), f64::from(trig::sin(r))).normalize_or_zero();
            if dir.dot(facing).abs() < f64::from(0.8f32) {
                continue;
            }
            let (mt, mo) = (this.velocity, other.velocity);
            let (ft, fo) = (this.kind == CartKind::Furnace, other.kind == CartKind::Furnace);
            let (nt, no) = if fo && !ft {
                (Vec3::new(mt.x * 0.2 + (mo.x - xa), mt.y, mt.z * 0.2 + (mo.z - za)), Vec3::new(mo.x * 0.95, mo.y, mo.z * 0.95))
            } else if !fo && ft {
                (Vec3::new(mt.x * 0.95, mt.y, mt.z * 0.95), Vec3::new(mo.x * 0.2 + (mt.x + xa), mo.y, mo.z * 0.2 + (mt.z + za)))
            } else {
                let (xdd, zdd) = ((mo.x + mt.x) / 2.0, (mo.z + mt.z) / 2.0);
                (Vec3::new(mt.x * 0.2 + (xdd - xa), mt.y, mt.z * 0.2 + (zdd - za)), Vec3::new(mo.x * 0.2 + (xdd + xa), mo.y, mo.z * 0.2 + (zdd + za)))
            };
            self.list[j].velocity = nt;
            self.list[i].velocity = no;
        }
    }

    /// `getDismountLocationForPassenger`: beside the cart (across its
    /// facing), else on top.
    pub fn dismount_spot(&self, w: &CartWorld, i: usize) -> [f64; 3] {
        let c = &self.list[i];
        let (bx, by, bz) = (c.position.x.floor() as i32, c.position.y.floor() as i32, c.position.z.floor() as i32);
        let step = |q: i32| [(0, 1), (-1, 0), (0, -1), (1, 0)][(q & 3) as usize];
        let facing = (f64::from(c.yaw) / 90.0 + 0.5).floor() as i32;
        let (fx, fz) = step(facing);
        let (rx, rz) = (-fz, fx);
        let offsets = [(rx, rz), (-rx, -rz), (rx - fx, rz - fz), (-rx - fx, -rz - fz), (fx + rx, fz + rz), (fx - rx, fz - rz), (-fx, -fz), (fx, fz)];
        for dy in [0, 1, -1] {
            for (dx, dz) in offsets {
                let (x, y, z) = (bx + dx, by + dy, bz + dz);
                let below = w.facts.get(w.world.block(x, y - 1, z));
                let here = w.facts.get(w.world.block(x, y, z));
                let head = w.facts.get(w.world.block(x, y + 1, z));
                if (below.full_collision || below.legacy_solid) && !here.full_collision && !head.full_collision && here.fluid == Fluid::None {
                    return [f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5];
                }
            }
        }
        [c.position.x, c.bounds().max_position().y, c.position.z]
    }

    /// The ridden cart's dismount: the rider beside it.
    pub fn dismount(&mut self, w: &CartWorld) -> Option<[f64; 3]> {
        let id = self.riding.take()?;
        let i = self.list.iter().position(|c| c.id == id)?;
        Some(self.dismount_spot(w, i))
    }

    /// The display blocks (`display_state`) as camera-relative transforms:
    /// (block, its state's properties, transform, light, white flash).
    pub fn display_blocks(&self, w: &CartWorld, cam: &Camera, partial: f32, view: f64) -> Vec<(u32, glam::Mat4, u8, bool)> {
        let mut out = Vec::new();
        let camera = glam::DVec3::new(f64::from(cam.x) / 256.0, f64::from(cam.y) / 256.0, f64::from(cam.z) / 256.0);
        let with = |name: &str, props: &[(&str, &str)]| {
            let mut s = w.registry.state(w.registry.default_state(name)?)?.clone();
            for (k, v) in props {
                s.properties.insert((*k).into(), (*v).into());
            }
            w.registry.id(&s).map(|i| i.0)
        };
        for c in &self.list {
            let state = match c.kind {
                CartKind::Rideable => None,
                CartKind::Chest => with("minecraft:chest", &[("facing", "north")]),
                CartKind::Hopper => w.registry.default_state("minecraft:hopper").map(|s| s.0),
                CartKind::Furnace => with("minecraft:furnace", &[("facing", "north"), ("lit", if c.fuel > 0 { "true" } else { "false" })]),
                CartKind::Tnt => w.registry.default_state("minecraft:tnt").map(|s| s.0),
                CartKind::CommandBlock => w.registry.default_state("minecraft:command_block").map(|s| s.0),
            };
            let Some(state) = state else { continue };
            let Some((base, light)) = self.cart_base(w, c, camera, partial, view) else { continue };
            let display = base
                * glam::Mat4::from_scale(glam::Vec3::splat(0.75))
                * glam::Mat4::from_translation(glam::Vec3::new(-0.5, (display_offset(c.kind) as f32 - 8.0) / 16.0, 0.5))
                * glam::Mat4::from_rotation_y(90f32.to_radians());
            // TntMinecartRenderer: the swell and the white flash as the fuse runs out
            let (swell, flash) = if c.kind == CartKind::Tnt && c.fuse > -1 {
                let fuse = c.fuse as f32 - partial + 1.0;
                let swell = if fuse < 10.0 {
                    let g = (1.0 - fuse / 10.0).clamp(0.0, 1.0);
                    1.0 + g * g * g * g * 0.3
                } else {
                    1.0
                };
                (swell, (c.fuse / 5) % 2 == 0)
            } else {
                (1.0, false)
            };
            let m = display * glam::Mat4::from_translation(glam::Vec3::splat(0.5)) * glam::Mat4::from_scale(glam::Vec3::splat(swell)) * glam::Mat4::from_translation(glam::Vec3::splat(-0.5));
            out.push((state, m, light, flash));
        }
        out
    }

    /// `AbstractMinecartRenderer`'s pose: on the rail between its front and
    /// back points, pitched on slopes, the hurt wobble; with the light.
    fn cart_base(&self, w: &CartWorld, c: &Minecart, camera: glam::DVec3, partial: f32, view: f64) -> Option<(glam::Mat4, u8)> {
        let alpha = f64::from(partial);
        let (x, y, z) = (c.previous.x + (c.position.x - c.previous.x) * alpha, c.previous.y + (c.position.y - c.previous.y) * alpha, c.previous.z + (c.position.z - c.previous.z) * alpha);
        if self.riding != Some(c.id) && (glam::DVec3::new(x, y, z) - camera).length_squared() >= view * view {
            return None;
        }
        let mut yaw = c.previous_yaw + ((c.yaw - c.previous_yaw + 180.0).rem_euclid(360.0) - 180.0) * partial;
        let mut pitch = 0.0f32;
        let mut offset = glam::DVec3::ZERO;
        if let Some(on) = w.rail_pos(x, y, z) {
            let front = w.rail_pos_offs(x, y, z, 0.3).unwrap_or(on);
            let back = w.rail_pos_offs(x, y, z, -0.3).unwrap_or(on);
            offset = glam::DVec3::new(on[0] - x, (front[1] + back[1]) / 2.0 - y, on[2] - z);
            let d = glam::DVec3::new(back[0] - front[0], back[1] - front[1], back[2] - front[2]);
            if d.length() != 0.0 {
                let d = d.normalize();
                yaw = d.z.atan2(d.x).to_degrees() as f32;
                pitch = (d.y.atan() * 73.0) as f32;
            }
        }
        let seed = i64::from(c.id).wrapping_mul(493_286_711);
        let seed = seed.wrapping_mul(seed).wrapping_mul(4_392_167_121).wrapping_add(seed.wrapping_mul(98_761));
        let jitter = |shift: i64| (((seed >> shift & 7) as f32 + 0.5) / 8.0 - 0.5) * 0.004;
        let p = glam::DVec3::new(x, y, z) + offset - camera;
        let mut base = glam::Mat4::from_translation(p.as_vec3() + glam::Vec3::new(jitter(16), jitter(20) + 0.375, jitter(24)))
            * glam::Mat4::from_rotation_y((180.0 - yaw).to_radians())
            * glam::Mat4::from_rotation_z((-pitch).to_radians());
        let hurt = c.hurt_time as f32 - partial;
        if hurt > 0.0 {
            let damage = (c.damage - partial).max(0.0);
            base *= glam::Mat4::from_rotation_x((hurt.sin() * hurt * damage / 10.0 * c.hurt_dir as f32).to_radians());
        }
        let light = w.world.light(c.position.x.floor() as i32, (c.position.y + 0.35).floor() as i32, c.position.z.floor() as i32);
        Some((base, light))
    }

    /// The carts' bodies and the crystals, as mob quads.
    pub fn draw(&self, w: &CartWorld, r: &mut Raster, cam: &Camera, textures: &mut MobTextures, quads: &mut Vec<Vertex>, partial: f32) {
        let camera = glam::DVec3::new(f64::from(cam.x) / 256.0, f64::from(cam.y) / 256.0, f64::from(cam.z) / 256.0);
        let view = f64::from(r.view);
        if let (Some(model), Some(uv)) = (self.models.first(), textures.rect("entity/minecart/minecart").or_else(|| textures.rect("entity/minecart"))) {
            for c in &self.list {
                if !r.sphere_in_view(cam, [c.position.x, c.position.y + 0.35, c.position.z], 1.0) && self.riding != Some(c.id) {
                    continue;
                }
                let Some((base, light)) = self.cart_base(w, c, camera, partial, view) else { continue };
                let packed = (u32::from(light >> 4) * 16) | ((u32::from(light & 15) * 16) << 8);
                quads.clear();
                let m = base * glam::Mat4::from_scale(glam::Vec3::new(-1.0, -1.0, 1.0));
                render::draw(model, m, &Poses::new(model), uv, 0xFFFF_FFFF, packed, 0, quads);
                let mut ids = Vec::new();
                crate::mobs::texture_ids(quads, &mut ids);
                textures.load(&ids);
                r.mob_quads(cam, quads, textures, false);
            }
        }
        if let (Some(model), Some(uv)) = (self.models.get(1), textures.rect("entity/end_crystal/end_crystal")) {
            for crystal in &self.crystals {
                let feet = glam::DVec3::new(crystal.position.x, crystal.position.y, crystal.position.z);
                let rel = feet - camera;
                if rel.length_squared() > view * view || !r.sphere_in_view(cam, [feet.x, feet.y + 1.0, feet.z], 1.5) {
                    continue;
                }
                let age = crystal.time as f32 + partial;
                let light = w.world.light(feet.x.floor() as i32, feet.y.floor() as i32, feet.z.floor() as i32);
                let packed = (u32::from(light >> 4) * 16) | ((u32::from(light & 15) * 16) << 8);
                let poses = horizon_motion_core::end_crystal::poses(model, age, crystal.show_bottom);
                // poseStack.scale(2) then translate(0, -0.5, 0), not flipped
                let base = glam::Mat4::from_translation(rel.as_vec3()) * glam::Mat4::from_scale(glam::Vec3::splat(2.0)) * glam::Mat4::from_translation(glam::Vec3::new(0.0, -0.5, 0.0));
                quads.clear();
                render::draw(model, base, &poses, uv, 0xFFFF_FFFF, packed, 0, quads);
                let mut ids = Vec::new();
                crate::mobs::texture_ids(quads, &mut ids);
                textures.load(&ids);
                r.mob_quads(cam, quads, textures, false);
            }
        }
    }

    /// The carts and crystals for the save.
    pub fn save(&self, path: &std::path::Path, encode: &dyn Fn(&ItemStack) -> Option<horizon_world::nbt::Tag>) {
        let mut b = Vec::new();
        b.extend((self.list.len() as u32).to_le_bytes());
        for c in &self.list {
            b.push(c.kind.code());
            for v in [c.position.x, c.position.y, c.position.z, c.velocity.x, c.velocity.y, c.velocity.z, c.push.x, c.push.z] {
                b.extend(v.to_le_bytes());
            }
            b.extend(c.yaw.to_le_bytes());
            b.extend(c.fuel.to_le_bytes());
            b.extend(c.fuse.to_le_bytes());
            b.extend((c.items.len() as u16).to_le_bytes());
            for e in &c.items {
                match e {
                    None => b.push(0),
                    Some(s) => {
                        b.push(1);
                        b.extend((s.item.len() as u16).to_le_bytes());
                        b.extend(s.item.as_bytes());
                        b.extend(s.count.to_le_bytes());
                        let nbt = encode(s).and_then(|t| horizon_world::nbt::write_network(&t, horizon_world::nbt::Limits::default()).ok()).unwrap_or_default();
                        b.extend((nbt.len() as u32).to_le_bytes());
                        b.extend(nbt);
                    }
                }
            }
        }
        b.extend((self.crystals.len() as u32).to_le_bytes());
        for c in &self.crystals {
            for v in [c.position.x, c.position.y, c.position.z] {
                b.extend(v.to_le_bytes());
            }
            b.push(u8::from(c.show_bottom));
            b.extend(c.time.to_le_bytes());
        }
        if self.list.is_empty() && self.crystals.is_empty() {
            let _ = std::fs::remove_file(path);
            return;
        }
        let _ = std::fs::write(path, b);
    }
    pub fn load(&mut self, path: &std::path::Path, decode: &dyn Fn(&str, u32, Option<&horizon_world::nbt::Tag>) -> ItemStack) {
        let Ok(b) = std::fs::read(path) else { return };
        let mut at = 0usize;
        let mut take = |n: usize| -> Option<&[u8]> {
            let s = b.get(at..at + n)?;
            at += n;
            Some(s)
        };
        let f64_ = |s: &[u8]| f64::from_le_bytes(s.try_into().unwrap());
        let i32_ = |s: &[u8]| i32::from_le_bytes(s.try_into().unwrap());
        let Some(n) = take(4).map(|s| u32::from_le_bytes(s.try_into().unwrap())) else { return };
        for _ in 0..n {
            let Some(&[code]) = take(1) else { return };
            let Some(kind) = CartKind::from_code(code) else { return };
            let mut v = [0.0f64; 8];
            for x in &mut v {
                let Some(s) = take(8) else { return };
                *x = f64_(s);
            }
            let Some(yaw) = take(4).map(|s| f32::from_le_bytes(s.try_into().unwrap())) else { return };
            let Some(fuel) = take(4).map(i32_) else { return };
            let Some(fuse) = take(4).map(i32_) else { return };
            self.next_id += 1;
            let mut c = Minecart::new(self.next_id, kind, Vec3::new(v[0], v[1], v[2]));
            c.velocity = Vec3::new(v[3], v[4], v[5]);
            c.push = Vec3::new(v[6], 0.0, v[7]);
            c.yaw = yaw;
            c.previous_yaw = yaw;
            c.fuel = fuel;
            c.fuse = fuse;
            let Some(slots) = take(2).map(|s| u16::from_le_bytes(s.try_into().unwrap()) as usize) else { return };
            for slot in 0..slots {
                let Some(&[present]) = take(1) else { return };
                if present == 0 {
                    continue;
                }
                let Some(len) = take(2).map(|s| u16::from_le_bytes(s.try_into().unwrap()) as usize) else { return };
                let Some(id) = take(len).map(|s| String::from_utf8_lossy(s).into_owned()) else { return };
                let Some(count) = take(4).map(|s| u32::from_le_bytes(s.try_into().unwrap())) else { return };
                let Some(nlen) = take(4).map(|s| u32::from_le_bytes(s.try_into().unwrap()) as usize) else { return };
                let Some(nbt) = take(nlen) else { return };
                let tag = (!nbt.is_empty()).then(|| horizon_world::nbt::read_network(nbt, horizon_world::nbt::Limits::default()).ok().map(|t| t.0)).flatten();
                if let Some(s) = c.items.get_mut(slot) {
                    *s = Some(decode(&id, count, tag.as_ref()));
                }
            }
            self.list.push(c);
        }
        let Some(n) = take(4).map(|s| u32::from_le_bytes(s.try_into().unwrap())) else { return };
        for _ in 0..n {
            let mut v = [0.0f64; 3];
            for x in &mut v {
                let Some(s) = take(8) else { return };
                *x = f64_(s);
            }
            let Some(&[bottom]) = take(1) else { return };
            let Some(time) = take(4).map(i32_) else { return };
            self.crystals.push(Crystal { position: Vec3::new(v[0], v[1], v[2]), show_bottom: bottom != 0, time });
        }
    }
}

/// `EndCrystal`'s box: 2 x 2 x 2 from its feet.
fn crystal_bounds(c: &Crystal) -> Aabb {
    let p = c.position;
    Aabb::new(Vec3::new(p.x - 1.0, p.y, p.z - 1.0), Vec3::new(p.x + 1.0, p.y + 2.0, p.z + 1.0))
}
