//! The ender dragon fight (Horizon's game/dragon.rs, `EnderDragonFight`,
//! `EnderDragon` and its phases): the dragon spawned over the island while
//! it has not been killed, its holding pattern over the 24 node graph,
//! strafing with fireballs, landing on the podium, the breath, the charge;
//! its eight part boxes (head and neck full damage, the rest a quarter plus
//! one), the crystals healing it and hurting it when destroyed, the wing
//! knockback and head bite, the blocks it flies through; dying: the rise,
//! the experience, then the exit portal, the egg and a gateway.
//!
//! The game keeps one `Fight` while the player is in the End. What it does
//! to the level and the player comes back as `Fx` for `interact.rs`.
//! Sounds are left out (the port has none).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use horizon_core::geometry::{Aabb, Vec3};
use horizon_core::random::{LegacyRandom, RandomSource};
use horizon_motion_core::blocks::{BlockFacts, Fluid};
use horizon_motion_core::mesher::Vertex;
use horizon_motion_core::mobs::{Part, anim::Poses, render};
use horizon_render_core::particles::ParticleType;
use horizon_render_core::world::World;
use horizon_world::worldgen::end_spike::EndSpike;

use crate::carts::Crystal;
use crate::mobs::MobTextures;
use crate::raster::{Camera, Raster};

/// The fight's save, in the End's folder.
pub const FILE: &str = "dragon.tns";
const MAX_HEALTH: f32 = 200.0;
/// The arrows' targets for the parts: `Who::Mob(PART_WHO + part)`.
pub const PART_WHO: u32 = 0xFFFF_FF00;

const PART_SIZES: [(f64, f64); 8] = [(1.0, 1.0), (3.0, 3.0), (5.0, 3.0), (2.0, 2.0), (2.0, 2.0), (2.0, 2.0), (4.0, 2.0), (4.0, 2.0)];
const ADJACENCY: [u32; 24] = [
    6146, 8197, 8202, 16404, 32808, 32848, 65696, 131392, 131712, 263424, 526848, 525313, 1581057, 3166214, 2138120, 6373424, 4358208, 12910976, 9044480,
    9706496, 15216640, 13688832, 11763712, 8257536,
];

/// The player as the fight sees them.
#[derive(Clone, Copy)]
pub struct PlayerView {
    pub position: Vec3,
    pub bounds: Aabb,
    pub alive: bool,
    pub creative: bool,
}
impl PlayerView {
    /// `Player.canBeSeenAsEnemy`
    fn enemy(&self) -> bool {
        self.alive && !self.creative
    }
}

/// What a fight tick reads of the game.
pub struct Ctx<'a> {
    pub world: &'a World,
    pub facts: &'a BlockFacts,
    pub tags: &'a HashMap<String, HashSet<String>>,
    pub crystals: &'a [Crystal],
    pub player: PlayerView,
    pub peaceful: bool,
    pub griefing: bool,
    pub drops: bool,
}
impl Ctx<'_> {
    fn solid(&self, x: i32, y: i32, z: i32) -> bool {
        let f = self.facts.get(self.world.block(x, y, z));
        f.full_collision || f.legacy_solid
    }
    fn name(&self, x: i32, y: i32, z: i32) -> &str {
        &self.facts.get(self.world.block(x, y, z)).name
    }
    /// The nearest enemy, `TargetingConditions.forCombat` (none on Peaceful):
    /// the one player, when `selector` passes and within `range` of `from`.
    fn enemy(&self, range: Option<(Vec3, f64)>, selector: impl Fn(&PlayerView) -> bool) -> Option<PlayerView> {
        let p = self.player;
        if self.peaceful || !p.enemy() || !selector(&p) {
            return None;
        }
        if let Some((from, r)) = range
            && dist2(p.position, from) > r * r
        {
            return None;
        }
        Some(p)
    }
}

/// What the fight asks of the level and the player.
pub enum Fx {
    /// the player hurt: damage type, amount, knocked back from here
    Hurt(&'static str, f32, Option<[f64; 3]>),
    /// `EnderDragon.knockBack`: pushed, and hurt 5 (mob attack) when true
    Push(Vec3, bool),
    /// a block set by name, with one property
    Set([i32; 3], &'static str, Option<(&'static str, &'static str)>),
    /// experience orbs worth this much
    Orbs([f64; 3], u32),
    Particle(ParticleType, [f64; 3], [f64; 3]),
    /// the spikes' crystals to put on their bedrock
    Crystals(Vec<[f64; 3]>),
    /// the player killed the dragon here (stats, advancements)
    Killed([f64; 3]),
}

#[derive(Clone, Debug, Default)]
struct Route {
    nodes: Vec<[i32; 3]>,
    next: usize,
}
impl Route {
    fn done(&self) -> bool {
        self.next >= self.nodes.len()
    }
    fn advance(&mut self) {
        self.next += 1;
    }
    fn next_pos(&self) -> [i32; 3] {
        self.nodes[self.next]
    }
}

/// `EnderDragonPhase`s.
#[derive(Clone, Debug)]
enum Phase {
    Holding { path: Option<Route>, target: Option<Vec3>, clockwise: bool },
    Strafe { charge: i32, path: Option<Route>, target: Option<Vec3>, clockwise: bool, player: bool },
    LandingApproach { path: Option<Route>, target: Option<Vec3> },
    Landing { target: Option<Vec3> },
    Takeoff { first: bool, path: Option<Route>, target: Option<Vec3> },
    Scanning { time: i32 },
    Attacking { ticks: i32 },
    Flaming { ticks: i32 },
    Charging { target: Option<Vec3>, since: i32 },
    Dying { target: Option<Vec3>, time: i32 },
    Hover { target: Option<Vec3> },
}
impl Phase {
    fn holding() -> Self {
        Self::Holding { path: None, target: None, clockwise: false }
    }
    fn takeoff() -> Self {
        Self::Takeoff { first: true, path: None, target: None }
    }
    fn id(&self) -> i32 {
        match self {
            Self::Holding { .. } => 0,
            Self::Strafe { .. } => 1,
            Self::LandingApproach { .. } => 2,
            Self::Landing { .. } => 3,
            Self::Takeoff { .. } => 4,
            Self::Flaming { .. } => 5,
            Self::Scanning { .. } => 6,
            Self::Attacking { .. } => 7,
            Self::Charging { .. } => 8,
            Self::Dying { .. } => 9,
            Self::Hover { .. } => 10,
        }
    }
    fn from_id(id: i32) -> Self {
        match id {
            1 => Self::Strafe { charge: 0, path: None, target: None, clockwise: false, player: false },
            2 => Self::LandingApproach { path: None, target: None },
            3 => Self::Landing { target: None },
            4 => Self::takeoff(),
            5 => Self::Flaming { ticks: 0 },
            6 => Self::Scanning { time: 0 },
            7 => Self::Attacking { ticks: 0 },
            8 => Self::Charging { target: None, since: 0 },
            9 => Self::Dying { target: None, time: 0 },
            10 => Self::Hover { target: None },
            _ => Self::holding(),
        }
    }
    fn sitting(&self) -> bool {
        matches!(self, Self::Scanning { .. } | Self::Attacking { .. } | Self::Flaming { .. } | Self::Hover { .. })
    }
    fn target(&self) -> Option<Vec3> {
        match self {
            Self::Holding { target, .. }
            | Self::Strafe { target, .. }
            | Self::LandingApproach { target, .. }
            | Self::Landing { target }
            | Self::Takeoff { target, .. }
            | Self::Charging { target, .. }
            | Self::Dying { target, .. }
            | Self::Hover { target } => *target,
            _ => None,
        }
    }
    fn fly_speed(&self) -> f32 {
        match self {
            Self::Landing { .. } => 1.5,
            Self::Charging { .. } | Self::Dying { .. } => 3.0,
            _ => 0.6,
        }
    }
}

/// What `EnderDragon.hurt` made of a hit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hurt {
    Landed,
    Refused,
    /// a perched dragon took a direct arrow's damage away
    Shrugged,
}

pub struct Dragon {
    pub position: Vec3,
    pub previous: Vec3,
    velocity: Vec3,
    pub yaw: f32,
    yaw_accel: f32,
    pub health: f32,
    pub hurt_time: i32,
    invulnerable: i32,
    last_hurt: f32,
    /// the dragon tick of the player's last hit (`lastHurtByPlayer`, 100 ticks)
    hurt_by_player: Option<i32>,
    /// the killing blow had the player behind it (`die(source)`: the kill
    /// credited when the death starts)
    killed_by_player: bool,
    pub death_time: i32,
    flap: f32,
    old_flap: f32,
    in_wall: bool,
    phase: Phase,
    flame_count: i32,
    sitting_damage: f32,
    growl: i32,
    ambient_time: i32,
    ticks: i32,
    /// DragonFlightHistory: (y, yRot), newest at `head`
    history: [(f64, f32); 64],
    head: usize,
    /// head, neck, body, tail 1-3, wings 1-2
    parts: [Vec3; 8],
    nodes: Option<[[i32; 3]; 24]>,
    /// where the crystal healing it stands
    nearest_crystal: Option<Vec3>,
    /// a crystal destroyed while it held its pattern: strafe the player
    strafe_request: bool,
    random: LegacyRandom,
}

impl Dragon {
    fn new(position: Vec3, yaw: f32, seed: i64) -> Self {
        Self {
            position,
            previous: position,
            velocity: Vec3::ZERO,
            yaw,
            yaw_accel: 0.0,
            health: MAX_HEALTH,
            hurt_time: 0,
            invulnerable: 0,
            last_hurt: 0.0,
            hurt_by_player: None,
            killed_by_player: false,
            death_time: 0,
            flap: 0.0,
            old_flap: 0.0,
            in_wall: false,
            phase: Phase::holding(),
            flame_count: 0,
            sitting_damage: 0.0,
            growl: 100,
            ambient_time: 0,
            ticks: 0,
            history: [(position.y, yaw); 64],
            head: 0,
            parts: [position; 8],
            nodes: None,
            nearest_crystal: None,
            strafe_request: false,
            random: LegacyRandom::new(seed),
        }
    }
    fn record(&mut self) {
        self.head = (self.head + 1) & 63;
        self.history[self.head] = (self.position.y, self.yaw);
    }
    fn sample(&self, delay: usize) -> (f64, f32) {
        self.history[(self.head + 64 - (delay & 63)) & 63]
    }
    fn sample_lerp(&self, delay: usize, partial: f32) -> (f64, f32) {
        let a = self.sample(delay);
        let b = self.sample(delay + 1);
        (b.0 + (a.0 - b.0) * f64::from(partial), b.1 + wrap(a.1 - b.1) * partial)
    }
    pub fn alive(&self) -> bool {
        self.health > 0.0
    }
    fn part_box(&self, i: usize) -> Aabb {
        let (w, h) = PART_SIZES[i];
        let p = self.parts[i];
        Aabb::new(Vec3::new(p.x - w / 2.0, p.y, p.z - w / 2.0), Vec3::new(p.x + w / 2.0, p.y + h, p.z + w / 2.0))
    }
    /// `EnderDragon.hurt(part, source, damage)`. `counts`: a player behind
    /// it or an explosion (`reallyHurt`); `arrow`: a direct arrow.
    fn hurt(&mut self, part: usize, damage: f32, counts: bool, arrow: bool, player: bool) -> Hurt {
        if matches!(self.phase, Phase::Dying { .. }) || !self.alive() {
            return Hurt::Refused;
        }
        if arrow && self.phase.sitting() {
            return Hurt::Shrugged;
        }
        let mut damage = damage;
        if part != 0 && part != 1 {
            damage = damage / 4.0 + damage.min(1.0);
        }
        if damage < 0.01 {
            return Hurt::Refused;
        }
        if !counts {
            return Hurt::Landed;
        }
        if player {
            self.hurt_by_player = Some(self.ticks);
        }
        let before = self.health;
        // LivingEntity.hurtServer: within the cooldown only what exceeds the last hit
        if self.invulnerable > 10 {
            if damage <= self.last_hurt {
                return Hurt::Landed;
            }
            self.health -= damage - self.last_hurt;
            self.last_hurt = damage;
        } else {
            self.last_hurt = damage;
            self.invulnerable = 20;
            self.health -= damage;
            self.hurt_time = 10;
        }
        if self.health <= 0.0 {
            // the killing blow: the player behind it or a hit within 100 ticks
            self.killed_by_player = player || self.hurt_by_player.is_some_and(|at| self.ticks - at <= 100);
            if self.phase.sitting() {
                self.health = 0.0;
            } else {
                // handleKillingBlow: the dying flight first
                self.health = 1.0;
                self.set_phase(Phase::Dying { target: None, time: 0 });
            }
        }
        if self.phase.sitting() {
            self.sitting_damage += before - self.health.max(0.0);
            if self.sitting_damage > 0.25 * MAX_HEALTH {
                self.sitting_damage = 0.0;
                self.set_phase(Phase::takeoff());
            }
        }
        Hurt::Landed
    }
    fn set_phase(&mut self, phase: Phase) {
        if self.phase.id() == phase.id() && phase.id() != 1 {
            return;
        }
        if let Phase::Flaming { .. } = phase {
            self.flame_count += 1;
        }
        self.phase = phase;
    }
    /// The part boxes (the arrows' targets).
    pub fn boxes(&self) -> [Aabb; 8] {
        std::array::from_fn(|i| self.part_box(i))
    }
}

/// `DragonFireball`.
struct Fireball {
    position: Vec3,
    previous: Vec3,
    velocity: Vec3,
    age: i32,
}

/// The breath's clouds (`AreaEffectCloud`, instant damage).
struct Breath {
    at: [f64; 3],
    radius: f32,
    age: i32,
    duration: i32,
    from_dragon: bool,
}

pub struct Fight {
    path: PathBuf,
    pub killed: bool,
    pub previously_killed: bool,
    needs_scan: bool,
    pub crystals_placed: bool,
    gateways: Vec<i32>,
    alive_crystals: i32,
    crystal_scan: i32,
    pub dragon: Option<Dragon>,
    fireballs: Vec<Fireball>,
    clouds: Vec<Breath>,
    /// the podium's portal level (`EndPodiumFeature` origin y)
    podium_y: i32,
    spikes: Vec<EndSpike>,
    /// the level's random (`level.random`)
    random: LegacyRandom,
    /// the crystals there were last tick
    known: Option<Vec<Vec3>>,
    /// the tick the dragon last hurt the player
    last_bite: i64,
    time: i64,
}

impl Fight {
    /// The End's fight, its save read (`EnderDragonFight` from the level data).
    pub fn open(dim: &Path, seed: i64, podium_y: i32, spikes: Vec<EndSpike>) -> Self {
        let mut f = Self {
            path: dim.join(FILE),
            killed: false,
            previously_killed: false,
            needs_scan: true,
            crystals_placed: false,
            gateways: Vec::new(),
            alive_crystals: 0,
            crystal_scan: 0,
            dragon: None,
            fireballs: Vec::new(),
            clouds: Vec::new(),
            podium_y,
            spikes,
            random: LegacyRandom::new(seed ^ 0x6472_6167),
            known: None,
            last_bite: -100,
            time: 0,
        };
        if let Ok(b) = std::fs::read(&f.path) {
            f.read(&b);
        }
        if f.gateways.is_empty() {
            // Util.shuffle(0..20, RandomSource.create(seed))
            let mut g: Vec<i32> = (0..20).collect();
            let mut r = LegacyRandom::new(seed);
            for i in (2..=g.len()).rev() {
                let j = r.next_int_bound(i as i32).unwrap_or(0) as usize;
                g.swap(i - 1, j);
            }
            f.gateways = g;
        }
        f
    }

    fn read(&mut self, b: &[u8]) -> Option<()> {
        let mut at = 0usize;
        let mut take = |n: usize| -> Option<&[u8]> {
            let s = b.get(at..at + n)?;
            at += n;
            Some(s)
        };
        if take(6)? != b"HZDRG1" {
            return None;
        }
        let flags = take(1)?[0];
        self.killed = flags & 1 != 0;
        self.previously_killed = flags & 2 != 0;
        self.needs_scan = flags & 4 != 0;
        self.crystals_placed = flags & 8 != 0;
        let n = take(1)?[0] as usize;
        self.gateways = take(n)?.iter().map(|&g| i32::from(g)).collect();
        if take(1)?[0] == 1 {
            let f = |s: &[u8]| f64::from_le_bytes(s.try_into().unwrap());
            let p = Vec3::new(f(take(8)?), f(take(8)?), f(take(8)?));
            let yaw = f32::from_le_bytes(take(4)?.try_into().ok()?);
            let health = f32::from_le_bytes(take(4)?.try_into().ok()?);
            let phase = i32::from_le_bytes(take(4)?.try_into().ok()?);
            let death = i32::from_le_bytes(take(4)?.try_into().ok()?);
            let seed = i64::from_le_bytes(take(8)?.try_into().ok()?);
            let mut d = Dragon::new(p, yaw, seed);
            d.health = health;
            d.death_time = death;
            d.phase = Phase::from_id(phase);
            self.dragon = Some(d);
        }
        Some(())
    }

    /// The fight into its save.
    pub fn save(&self) {
        let mut b = b"HZDRG1".to_vec();
        b.push(u8::from(self.killed) | u8::from(self.previously_killed) << 1 | u8::from(self.needs_scan) << 2 | u8::from(self.crystals_placed) << 3);
        b.push(self.gateways.len() as u8);
        b.extend(self.gateways.iter().map(|&g| g as u8));
        match &self.dragon {
            Some(d) => {
                b.push(1);
                for v in [d.position.x, d.position.y, d.position.z] {
                    b.extend(v.to_le_bytes());
                }
                b.extend(d.yaw.to_le_bytes());
                b.extend(d.health.to_le_bytes());
                b.extend(d.phase.id().to_le_bytes());
                b.extend(d.death_time.to_le_bytes());
                b.extend((d.ticks as i64 ^ 0x5DEE_CE66).to_le_bytes());
            }
            None => b.push(0),
        }
        let _ = std::fs::write(&self.path, b);
    }

    /// `getHeightmapPos(MOTION_BLOCKING_NO_LEAVES)`; where the column is not
    /// held, the spike standing there (the terrain is under the nodes' floor).
    fn height(&self, c: &Ctx, x: i32, z: i32) -> i32 {
        if !c.world.loaded(x, z) {
            return self
                .spikes
                .iter()
                .find(|s| (x - s.center_x).pow(2) + (z - s.center_z).pow(2) <= s.radius * s.radius + 1)
                .map_or(0, |s| s.height + 1);
        }
        (0..256)
            .rev()
            .find(|&y| {
                let f = c.facts.get(c.world.block(x, y, z));
                (f.full_collision || f.legacy_solid || f.fluid != Fluid::None) && !f.name.ends_with("_leaves")
            })
            .map_or(0, |y| y + 1)
    }
    fn podium_top(&self, c: &Ctx) -> Vec3 {
        let y = if c.world.loaded(0, 0) { self.height(c, 0, 0) } else { self.podium_y + 4 };
        Vec3::new(0.5, f64::from(y), 0.5)
    }

    /// One fight tick (`EnderDragonFight.tick`, then the dragon's, the
    /// fireballs' and the clouds').
    pub fn tick(&mut self, c: &Ctx) -> Vec<Fx> {
        let mut fx = Vec::new();
        self.time += 1;
        if !self.crystals_placed {
            // EndSpikeFeature's crystals (worldgen places no entities here)
            fx.push(Fx::Crystals(self.spikes.iter().map(|s| [f64::from(s.center_x) + 0.5, f64::from(s.height + 1), f64::from(s.center_z) + 0.5]).collect()));
            self.crystals_placed = true;
        }
        // the fight's players: alive within 192 of (0, 128, 0)
        let p = c.player.position;
        let players = c.player.alive && dist2(p, Vec3::new(0.0, 128.0, 0.0)) <= 192.0 * 192.0;
        if players {
            if self.needs_scan {
                // scanState: an active exit portal means the dragon was killed
                self.previously_killed = portal_active(c);
                if !self.previously_killed {
                    self.killed = false;
                }
                self.needs_scan = false;
            }
            if !self.killed {
                if self.dragon.is_none() {
                    // createNewDragon: over the podium, holding its pattern
                    let yaw = self.random.next_float() * 360.0;
                    let seed = self.random.next_int_bound(i32::MAX).unwrap_or(0).into();
                    self.dragon = Some(Dragon::new(Vec3::new(0.0, 128.0, 0.0), yaw, seed));
                }
                self.crystal_scan += 1;
                if self.crystal_scan >= 100 {
                    self.count_crystals(c);
                }
            }
        }
        self.crystals_gone(c);
        self.tick_dragon(c, &mut fx);
        self.tick_fireballs(c, &mut fx);
        self.tick_breath(c, &mut fx);
        fx
    }

    /// `updateCrystalCount`: the crystals on the spike tops.
    fn count_crystals(&mut self, c: &Ctx) {
        self.crystal_scan = 0;
        self.alive_crystals = c
            .crystals
            .iter()
            .filter(|cr| {
                self.spikes.iter().any(|s| {
                    (cr.position.x - f64::from(s.center_x) - 0.5).abs() <= f64::from(s.radius)
                        && (cr.position.z - f64::from(s.center_z) - 0.5).abs() <= f64::from(s.radius)
                        && cr.position.y >= f64::from(s.height)
                })
            })
            .count() as i32;
    }

    /// The crystals gone since the last tick (`EnderDragonFight.onCrystalDestroyed`):
    /// recounted; the one healing the dragon hurts it 10; while it holds its
    /// pattern it goes after the player.
    fn crystals_gone(&mut self, c: &Ctx) {
        let now: Vec<Vec3> = c.crystals.iter().map(|cr| cr.position).collect();
        let Some(before) = self.known.replace(now.clone()) else { return };
        let gone: Vec<Vec3> = before.into_iter().filter(|b| !now.iter().any(|n| dist2(*n, *b) < 0.01)).collect();
        for at in gone {
            self.count_crystals(c);
            let player = c.enemy(None, |_| true).is_some();
            let Some(d) = self.dragon.as_mut() else { continue };
            if d.nearest_crystal.is_some_and(|n| dist2(n, at) < 0.01) {
                d.nearest_crystal = None;
                // explosions always hurt dragons
                let _ = d.hurt(0, 10.0, true, false, player);
            }
            if player && matches!(d.phase, Phase::Holding { .. }) {
                d.strafe_request = true;
            }
        }
    }

    fn dragon_nodes(&mut self, c: &Ctx) -> [[i32; 3]; 24] {
        if let Some(n) = self.dragon.as_ref().and_then(|d| d.nodes) {
            return n;
        }
        let mut nodes = [[0; 3]; 24];
        let mut held = true;
        for (i, node) in nodes.iter_mut().enumerate() {
            let (r, step, base, add) = if i < 12 {
                (60.0f32, std::f32::consts::PI / 12.0, i, 5)
            } else if i < 20 {
                (40.0, std::f32::consts::PI / 8.0, i - 12, 15)
            } else {
                (20.0, std::f32::consts::PI / 4.0, i - 20, 5)
            };
            let a = 2.0 * (-std::f32::consts::PI + step * base as f32);
            let (x, z) = ((r * a.cos()).floor() as i32, (r * a.sin()).floor() as i32);
            held &= c.world.loaded(x, z);
            let y = (self.height(c, x, z) + add).max(73);
            *node = [x, y, z];
        }
        // kept once the arena's columns are all held
        if held && let Some(d) = self.dragon.as_mut() {
            d.nodes = Some(nodes);
        }
        nodes
    }
    fn closest_node(&mut self, c: &Ctx, x: f64, y: f64, z: f64) -> usize {
        let nodes = self.dragon_nodes(c);
        let start = if self.alive_crystals == 0 { 12 } else { 0 };
        let p = [x.floor() as i32, y.floor() as i32, z.floor() as i32];
        let mut best = (10_000.0f32, 0);
        for (i, n) in nodes.iter().enumerate().skip(start) {
            let d = ((n[0] - p[0]).pow(2) + (n[1] - p[1]).pow(2) + (n[2] - p[2]).pow(2)) as f32;
            if d < best.0 {
                best = (d, i);
            }
        }
        best.1
    }
    /// `findPath`: A* over the adjacency masks, optionally ending at `last`.
    fn dragon_path(&mut self, c: &Ctx, from: usize, to: usize, last: Option<[i32; 3]>) -> Option<Route> {
        let nodes = self.dragon_nodes(c);
        let dist = |a: [i32; 3], b: [i32; 3]| (((a[0] - b[0]).pow(2) + (a[1] - b[1]).pow(2) + (a[2] - b[2]).pow(2)) as f32).sqrt();
        let min = if self.alive_crystals == 0 { 12 } else { 0 };
        let mut g = [f32::MAX; 24];
        let mut came = [usize::MAX; 24];
        let mut closed = [false; 24];
        let mut open = vec![from];
        g[from] = 0.0;
        let mut closest = from;
        while !open.is_empty() {
            let (k, &cur) = open
                .iter()
                .enumerate()
                .min_by(|a, b| (g[*a.1] + dist(nodes[*a.1], nodes[to])).total_cmp(&(g[*b.1] + dist(nodes[*b.1], nodes[to]))))
                .expect("open set");
            open.swap_remove(k);
            if cur == to {
                closest = to;
                break;
            }
            if dist(nodes[cur], nodes[to]) < dist(nodes[closest], nodes[to]) {
                closest = cur;
            }
            closed[cur] = true;
            for i in min..24 {
                if ADJACENCY[cur] & (1 << i) != 0 && !closed[i] {
                    let tentative = g[cur] + dist(nodes[cur], nodes[i]);
                    if tentative < g[i] {
                        g[i] = tentative;
                        came[i] = cur;
                        if !open.contains(&i) {
                            open.push(i);
                        }
                    }
                }
            }
        }
        if closest == from && from != to {
            return None;
        }
        let mut list = vec![nodes[closest]];
        let mut n = closest;
        while came[n] != usize::MAX {
            n = came[n];
            list.insert(0, nodes[n]);
        }
        if let Some(l) = last {
            list.push(l);
        }
        Some(Route { nodes: list, next: 0 })
    }
    fn next_target(&mut self, path: &mut Option<Route>) -> Option<Vec3> {
        let p = path.as_mut()?;
        if p.done() {
            return None;
        }
        let n = p.next_pos();
        p.advance();
        let d = self.dragon.as_mut()?;
        let y = loop {
            let y = f64::from(n[1]) + f64::from(d.random.next_float() * 20.0);
            if y >= f64::from(n[1]) {
                break y;
            }
        };
        Some(Vec3::new(f64::from(n[0]), y, f64::from(n[2])))
    }
    /// The holding pattern's next leg: round the outer or inner ring.
    fn ring_path(&mut self, c: &Ctx, clockwise: &mut bool) -> Option<Route> {
        let d = self.dragon.as_mut()?;
        let flip = d.random.next_int_bound(8).unwrap_or(1) == 0;
        let p = d.position;
        let current = self.closest_node(c, p.x, p.y, p.z);
        let mut target = current as i32;
        if flip {
            *clockwise = !*clockwise;
            target += 6;
        }
        target += if *clockwise { 1 } else { -1 };
        target = if self.alive_crystals > 0 { target.rem_euclid(12) } else { ((target - 12) & 7) + 12 };
        let mut path = self.dragon_path(c, current, target as usize, None)?;
        path.advance();
        Some(path)
    }
    /// `DragonStrafePlayerPhase.setTarget`: a path to the player at `p`.
    fn strafe_begin(&mut self, c: &Ctx, p: Vec3) {
        let Some(d) = self.dragon.as_ref() else { return };
        let dp = d.position;
        let current = self.closest_node(c, dp.x, dp.y, dp.z);
        let target = self.closest_node(c, p.x, p.y, p.z);
        let (fx, fz) = (p.x.floor() as i32, p.z.floor() as i32);
        let sd = (f64::from(fx) - dp.x).hypot(f64::from(fz) - dp.z);
        let ho = (0.4 + sd / 80.0 - 1.0).min(10.0);
        let last = [fx, (p.y + ho).floor() as i32, fz];
        let mut path = self.dragon_path(c, current, target, Some(last));
        if let Some(path) = path.as_mut() {
            path.advance();
        }
        let t = self.next_target(&mut path);
        if let Some(Dragon { phase: Phase::Strafe { path: pp, target: tt, .. }, .. }) = self.dragon.as_mut() {
            *pp = path;
            *tt = t;
        }
    }

    /// One phase tick (`doServerTick`).
    fn tick_phase(&mut self, c: &Ctx, fx: &mut Vec<Fx>) {
        // a crystal destroyed since: strafe the player
        if let Some(d) = self.dragon.as_mut()
            && std::mem::take(&mut d.strafe_request)
            && matches!(d.phase, Phase::Holding { .. })
            && c.player.enemy()
        {
            d.set_phase(Phase::Strafe { charge: 0, path: None, target: None, clockwise: false, player: true });
            self.strafe_begin(c, c.player.position);
        }
        let Some(d) = self.dragon.as_ref() else { return };
        let pos = d.position;
        let mut phase = d.phase.clone();
        let far = |t: Option<Vec3>| t.map_or(0.0, |t| dist2(t, pos));
        let podium = self.podium_top(c);
        let egg = Vec3::new(0.0, podium.y, 0.0);
        let egg_centre = Vec3::new(0.5, podium.y + 0.5, 0.5);
        let mut next: Option<Phase> = None;
        let mut strafe_at: Option<Vec3> = None;
        match &mut phase {
            Phase::Holding { path, target, clockwise } => {
                let dt = far(*target);
                if !(100.0..=22500.0).contains(&dt) {
                    let done = path.as_ref().is_some_and(Route::done);
                    let mut chosen = false;
                    if done {
                        let crystals = self.alive_crystals;
                        let r = &mut self.dragon.as_mut().expect("dragon").random;
                        if r.next_int_bound(crystals + 3).unwrap_or(1) == 0 {
                            next = Some(Phase::LandingApproach { path: None, target: None });
                            chosen = true;
                        } else if let Some(nearest) = c.enemy(None, |_| true) {
                            let dist = dist2(nearest.position, egg_centre) / 512.0;
                            let r = &mut self.dragon.as_mut().expect("dragon").random;
                            if r.next_int_bound((dist + 2.0) as i32).unwrap_or(1) == 0 || r.next_int_bound(crystals + 2).unwrap_or(1) == 0 {
                                next = Some(Phase::Strafe { charge: 0, path: None, target: None, clockwise: false, player: true });
                                strafe_at = Some(nearest.position);
                                chosen = true;
                            }
                        }
                    }
                    if !chosen {
                        if path.as_ref().is_none_or(Route::done) {
                            *path = self.ring_path(c, clockwise);
                        }
                        if let Some(t) = self.next_target(path) {
                            *target = Some(t);
                        }
                    }
                }
            }
            Phase::Strafe { charge, path, target, clockwise, player } => {
                // the player gone: back to the holding pattern
                if !*player || !c.player.alive {
                    let d = self.dragon.as_mut().expect("dragon");
                    d.phase = phase;
                    d.set_phase(Phase::holding());
                    return;
                }
                let pp = c.player.position;
                if path.as_ref().is_some_and(Route::done) {
                    let dist = (pp.x - pos.x).hypot(pp.z - pos.z);
                    let ho = (0.4 + dist / 80.0 - 1.0).min(10.0);
                    *target = Some(Vec3::new(pp.x, pp.y + ho, pp.z));
                }
                let dt = far(*target);
                if !(100.0..=22500.0).contains(&dt) {
                    if path.as_ref().is_none_or(Route::done) {
                        *path = self.ring_path(c, clockwise);
                    }
                    if let Some(t) = self.next_target(path) {
                        *target = Some(t);
                    }
                }
                let d2 = dist2(pp, pos);
                // Entity.hasLineOfSight: eye (0.85 of its 8 blocks) to eye
                let sees = d2 < 4096.0 && clear_line(c, Vec3::new(pos.x, pos.y + 6.8, pos.z), Vec3::new(pp.x, c.player.bounds.max_position().y - 0.18, pp.z));
                if sees {
                    *charge += 1;
                    let d = self.dragon.as_ref().expect("dragon");
                    let r = d.yaw.to_radians();
                    let (dx, dz) = (f64::from(r.sin()), f64::from(-r.cos()));
                    let (ax, az) = (pp.x - pos.x, pp.z - pos.z);
                    let al = ax.hypot(az);
                    let dot = if al > 0.0 { (dx * ax + dz * az) / al / dx.hypot(dz).max(1e-9) } else { 0.0 };
                    let angle = dot.clamp(-1.0, 1.0).acos().to_degrees() + 0.5;
                    if *charge >= 5 && (0.0..10.0).contains(&angle) {
                        // from the head, one block back along the view vector
                        let head = d.parts[0];
                        let view = view_vector(d.yaw, 0.0);
                        let start = Vec3::new(head.x - view[0], head.y + 0.5 + 0.5, head.z - view[2]);
                        let to = Vec3::new(pp.x - start.x, pp.y + 0.9 - start.y, pp.z - start.z);
                        self.spawn_fireball(start, to);
                        *charge = 0;
                        next = Some(Phase::holding());
                    }
                } else if *charge > 0 {
                    *charge -= 1;
                }
            }
            Phase::LandingApproach { path, target } => {
                let dt = far(*target);
                if !(100.0..=22500.0).contains(&dt) {
                    if path.as_ref().is_none_or(Route::done) {
                        let current = self.closest_node(c, pos.x, pos.y, pos.z);
                        // NEAR_EGG_TARGETING: the enemy nearest the egg
                        let target_node = match c.enemy(None, |_| true).map(|p| p.position) {
                            Some(pp) => {
                                let l = pp.x.hypot(pp.z);
                                let (ax, az) = if l > 0.0 { (pp.x / l, pp.z / l) } else { (0.0, 0.0) };
                                self.closest_node(c, -ax * 40.0, 105.0, -az * 40.0)
                            }
                            None => self.closest_node(c, 40.0, podium.y, 0.0),
                        };
                        let last = [podium.x.floor() as i32, podium.y as i32, podium.z.floor() as i32];
                        let mut p = self.dragon_path(c, current, target_node, Some(last));
                        if let Some(p) = p.as_mut() {
                            p.advance();
                        }
                        *path = p;
                    }
                    if let Some(t) = self.next_target(path) {
                        *target = Some(t);
                    }
                    if path.as_ref().is_some_and(Route::done) {
                        next = Some(Phase::Landing { target: None });
                    }
                }
            }
            Phase::Landing { target } => {
                let t = *target.get_or_insert(podium);
                if dist2(t, pos) < 1.0 {
                    self.dragon.as_mut().expect("dragon").flame_count = 0;
                    next = Some(Phase::Scanning { time: 0 });
                }
            }
            Phase::Takeoff { first, path, target } => {
                if !*first && path.is_some() {
                    if dist2(podium, pos) >= 100.0 {
                        next = Some(Phase::holding());
                    }
                } else {
                    *first = false;
                    let current = self.closest_node(c, pos.x, pos.y, pos.z);
                    let look = self.dragon_look(c);
                    let mut t = self.closest_node(c, -look[0] * 40.0, 105.0, -look[2] * 40.0) as i32;
                    t = if self.alive_crystals > 0 { t.rem_euclid(12) } else { ((t - 12) & 7) + 12 };
                    let mut p = self.dragon_path(c, current, t as usize, None);
                    if let Some(pb) = p.as_mut() {
                        pb.advance();
                    }
                    if let Some(t) = self.next_target(&mut p) {
                        *target = Some(t);
                    }
                    *path = p.or(Some(Route::default()));
                }
            }
            Phase::Scanning { time } => {
                *time += 1;
                // within 20 blocks, at most 10 above or below
                let near = c.enemy(Some((pos, 20.0)), |p| (p.position.y - pos.y).abs() <= 10.0).map(|p| p.position);
                if let Some(pp) = near {
                    if *time > 25 {
                        next = Some(Phase::Attacking { ticks: 0 });
                    } else {
                        let d = self.dragon.as_mut().expect("dragon");
                        let head = d.parts[0];
                        let (xd, zd) = (pp.x - head.x, pp.z - head.z);
                        let delta = wrap64(180.0 - xd.atan2(zd).to_degrees() - f64::from(d.yaw)).clamp(-100.0, 100.0);
                        d.yaw_accel *= 0.8;
                        let dist = (xd.hypot(zd) as f32 + 1.0).min(40.0);
                        let rot = xd.hypot(zd) as f32 + 1.0;
                        d.yaw_accel += delta as f32 * (0.7 / dist / rot);
                        d.yaw += d.yaw_accel;
                    }
                } else if *time >= 100 {
                    // CHARGE_TARGETING: within 150 blocks
                    next = Some(match c.enemy(Some((pos, 150.0)), |_| true) {
                        Some(p) => Phase::Charging { target: Some(p.position), since: 0 },
                        None => Phase::takeoff(),
                    });
                }
            }
            Phase::Attacking { ticks } => {
                *ticks += 1;
                if *ticks > 40 {
                    next = Some(Phase::Flaming { ticks: 0 });
                }
            }
            Phase::Flaming { ticks } => {
                *ticks += 1;
                if *ticks >= 200 {
                    let count = self.dragon.as_ref().map_or(0, |d| d.flame_count);
                    next = Some(if count >= 4 { Phase::takeoff() } else { Phase::Scanning { time: 0 } });
                } else if *ticks == 10 {
                    let d = self.dragon.as_ref().expect("dragon");
                    let head = d.parts[0];
                    let (lx, lz) = (head.x - pos.x, head.z - pos.z);
                    let l = lx.hypot(lz);
                    let (lx, lz) = if l > 0.0 { (lx / l, lz / l) } else { (0.0, 0.0) };
                    let (x, z) = (head.x + lx * 2.5, head.z + lz * 2.5);
                    let mut y = head.y + 0.5;
                    while y > 0.0 && c.facts.is_air(c.world.block(x.floor() as i32, y.floor() as i32, z.floor() as i32)) {
                        y -= 1.0;
                    }
                    self.clouds.push(Breath { at: [x, y.floor() + 1.0, z], radius: 5.0, age: 0, duration: 200, from_dragon: true });
                }
            }
            Phase::Charging { target, since } => {
                if target.is_none() {
                    next = Some(Phase::holding());
                } else if *since > 0 {
                    *since += 1;
                    if *since >= 10 {
                        next = Some(Phase::holding());
                    }
                } else {
                    let dt = far(*target);
                    if !(100.0..=22500.0).contains(&dt) {
                        *since += 1;
                    }
                }
            }
            Phase::Dying { target, time } => {
                *time += 1;
                let t = *target.get_or_insert(Vec3::new(0.5, f64::from(self.height(c, 0, 0)), 0.5));
                let dt = dist2(t, pos);
                let d = self.dragon.as_mut().expect("dragon");
                d.health = if (100.0..=22500.0).contains(&dt) { 1.0 } else { 0.0 };
            }
            Phase::Hover { target } => {
                target.get_or_insert(pos);
            }
        }
        let _ = fx;
        let d = self.dragon.as_mut().expect("dragon");
        d.phase = phase;
        if let Some(n) = next {
            d.set_phase(n);
            if let Some(at) = strafe_at {
                self.strafe_begin(c, at);
            }
        }
    }

    /// `getHeadLookVector`
    fn dragon_look(&self, c: &Ctx) -> [f64; 3] {
        let Some(d) = self.dragon.as_ref() else { return [0.0; 3] };
        let pitch = match d.phase {
            Phase::Landing { .. } | Phase::Takeoff { .. } => {
                let dist = dist2(self.podium_top(c), d.position).sqrt() as f32 / 4.0;
                -6.0 / dist.max(1.0) * 1.5 * 5.0
            }
            _ if d.phase.sitting() => -45.0,
            _ => 0.0,
        };
        view_vector(d.yaw, pitch)
    }

    /// `EnderDragon.aiStep` (and `tickDeath`).
    fn tick_dragon(&mut self, c: &Ctx, fx: &mut Vec<Fx>) {
        let Some(d) = self.dragon.as_mut() else { return };
        d.previous = d.position;
        d.old_flap = d.flap;
        d.ticks += 1;
        d.hurt_time = (d.hurt_time - 1).max(0);
        d.invulnerable = (d.invulnerable - 1).max(0);
        if !d.alive() {
            self.tick_death(c, fx);
            return;
        }
        // Mob.baseTick: the ambient sound's roll (from its random)
        let roll = d.random.next_int_bound(1000).unwrap_or(999);
        let waited = d.ambient_time;
        d.ambient_time += 1;
        if roll < waited {
            d.ambient_time = -80;
            let _ = (d.random.next_float(), d.random.next_float());
        }
        // flapping
        let v = d.velocity;
        let mut flap_speed = 0.2 / ((v.x.hypot(v.z) as f32) * 10.0 + 1.0);
        flap_speed *= 2f32.powf(v.y as f32);
        d.flap += if d.phase.sitting() {
            0.1
        } else if d.in_wall {
            flap_speed * 0.5
        } else {
            flap_speed
        };
        if !d.phase.sitting() {
            d.growl -= 1;
            if d.growl < 0 {
                d.growl = 200 + d.random.next_int_bound(200).unwrap_or(0);
            }
        }
        // checkCrystals: 1 every 10 ticks from the crystal it reaches
        if d.nearest_crystal.is_some() && d.ticks % 10 == 0 && d.health < MAX_HEALTH {
            d.health = (d.health + 1.0).min(MAX_HEALTH);
        }
        if d.random.next_int_bound(10).unwrap_or(1) == 0 {
            d.nearest_crystal = nearest_crystal(c.crystals, d.position);
        }
        d.yaw = wrap(d.yaw);
        d.record();
        self.tick_phase(c, fx);
        // steering towards the phase's target
        let Some(d) = self.dragon.as_mut() else { return };
        if let Some(t) = d.phase.target() {
            let (xd, mut yd, zd) = (t.x - d.position.x, t.y - d.position.y, t.z - d.position.z);
            let dist2 = xd * xd + yd * yd + zd * zd;
            let max = f64::from(d.phase.fly_speed());
            let horizontal = xd.hypot(zd);
            if horizontal > 0.0 {
                yd = (yd / horizontal).clamp(-max, max);
            }
            d.velocity.y += yd * 0.01;
            d.yaw = wrap(d.yaw);
            let aim = normalize([xd, t.y - d.position.y, zd]);
            let r = d.yaw.to_radians();
            let dir = normalize([f64::from(r.sin()), d.velocity.y, f64::from(-r.cos())]);
            let dot = (((dir[0] * aim[0] + dir[1] * aim[1] + dir[2] * aim[2]) as f32 + 0.5) / 1.5).max(0.0);
            if xd.abs() > 1.0e-5 || zd.abs() > 1.0e-5 {
                let rot = d.velocity.x.hypot(d.velocity.z) as f32 + 1.0;
                let turn = match d.phase {
                    Phase::Landing { .. } => rot.min(40.0) / rot,
                    _ => 0.7 / rot.min(40.0) / rot,
                };
                let delta = wrap(180.0 - xd.atan2(zd).to_degrees() as f32 - d.yaw).clamp(-50.0, 50.0);
                d.yaw_accel *= 0.8;
                d.yaw_accel += delta * turn;
                d.yaw += d.yaw_accel * 0.1;
            }
            let span = (2.0 / (dist2 + 1.0)) as f32;
            let speed = 0.06 * (dot * span + (1.0 - span));
            // moveRelative(speed, (0, 0, -1))
            let r = d.yaw.to_radians();
            d.velocity.x += f64::from(speed * r.sin());
            d.velocity.z += f64::from(-speed * r.cos());
            let step = if d.in_wall { 0.8 } else { 1.0 };
            d.position = Vec3::new(d.position.x + d.velocity.x * step, d.position.y + d.velocity.y * step, d.position.z + d.velocity.z * step);
            let actual = normalize([d.velocity.x, d.velocity.y, d.velocity.z]);
            let slide = 0.8 + 0.15 * (actual[0] * dir[0] + actual[1] * dir[1] + actual[2] * dir[2] + 1.0) / 2.0;
            d.velocity = Vec3::new(d.velocity.x * slide, d.velocity.y * 0.91, d.velocity.z * slide);
        }
        self.place_parts();
        self.contacts(c, fx);
    }

    /// The part positions from the yaw and the flight history.
    fn place_parts(&mut self) {
        let Some(d) = self.dragon.as_mut() else { return };
        let tilt = ((d.sample(5).0 - d.sample(10).0) * 10.0) as f32 * (std::f32::consts::PI / 180.0);
        let (ct, st) = (tilt.cos(), tilt.sin());
        let r1 = d.yaw.to_radians();
        let (s1, c1) = (r1.sin(), r1.cos());
        let p = d.position;
        let at = |x: f32, y: f64, z: f32| Vec3::new(p.x + f64::from(x), p.y + y, p.z + f64::from(z));
        d.parts[2] = at(s1 * 0.5, 0.0, -c1 * 0.5);
        d.parts[6] = at(c1 * 4.5, 2.0, s1 * 4.5);
        d.parts[7] = at(c1 * -4.5, 2.0, s1 * -4.5);
        let r2 = d.yaw.to_radians() - d.yaw_accel * 0.01;
        let (s2, c2) = (r2.sin(), r2.cos());
        let y_off = if d.phase.sitting() { -1.0 } else { (d.sample(5).0 - d.sample(0).0) as f32 };
        d.parts[0] = at(s2 * 6.5 * ct, f64::from(y_off + st * 6.5), -c2 * 6.5 * ct);
        d.parts[1] = at(s2 * 5.5 * ct, f64::from(y_off + st * 5.5), -c2 * 5.5 * ct);
        let p1 = d.sample(5);
        for i in 0..3 {
            let p0 = d.sample(12 + i * 2);
            let rot = d.yaw.to_radians() + wrap(p0.1 - p1.1).to_radians();
            let (ss, cc) = (rot.sin(), rot.cos());
            let dd = (i as f32 + 1.0) * 2.0;
            let x = -(s1 * 1.5 + ss * dd) * ct;
            let y = p0.0 - p1.0 - f64::from((dd + 1.5) * st) + 1.5;
            let z = (c1 * 1.5 + cc * dd) * ct;
            d.parts[3 + i] = at(x, y, z);
        }
    }

    /// Wing knockback, the head's and neck's bite, and the blocks in the way.
    fn contacts(&mut self, c: &Ctx, fx: &mut Vec<Fx>) {
        let Some(d) = self.dragon.as_ref() else { return };
        let sitting = d.phase.sitting();
        let body = d.part_box(2);
        let (bx, bz) = ((body.min_position().x + body.max_position().x) / 2.0, (body.min_position().z + body.max_position().z) / 2.0);
        let p = c.player;
        if d.hurt_time == 0 && p.alive && !p.creative {
            for w in [d.part_box(6), d.part_box(7)] {
                let (lo, hi) = (w.min_position(), w.max_position());
                let zone = Aabb::new(Vec3::new(lo.x - 4.0, lo.y - 4.0, lo.z - 4.0), Vec3::new(hi.x + 4.0, hi.y, hi.z + 4.0));
                if zone.intersects(p.bounds) {
                    let (xd, zd) = (p.position.x - bx, p.position.z - bz);
                    let dd = (xd * xd + zd * zd).max(0.1);
                    // hurt 5 unless perched or bitten within 2 ticks
                    let hurts = !sitting && self.last_bite < self.time - 2;
                    if hurts {
                        self.last_bite = self.time;
                    }
                    fx.push(Fx::Push(Vec3::new(xd / dd * 4.0, f64::from(0.2_f32), zd / dd * 4.0), hurts));
                }
            }
            for h in [d.part_box(0), d.part_box(1)] {
                let (lo, hi) = (h.min_position(), h.max_position());
                let grown = Aabb::new(Vec3::new(lo.x - 1.0, lo.y - 1.0, lo.z - 1.0), Vec3::new(hi.x + 1.0, hi.y + 1.0, hi.z + 1.0));
                if grown.intersects(p.bounds) {
                    self.last_bite = self.time;
                    fx.push(Fx::Hurt("minecraft:mob_attack", 10.0, Some([d.position.x, d.position.y, d.position.z])));
                }
            }
        }
        // checkWalls over head, neck and body
        let empty = HashSet::new();
        let transparent = c.tags.get("minecraft:dragon_transparent").unwrap_or(&empty);
        let immune = c.tags.get("minecraft:dragon_immune").unwrap_or(&empty);
        let mut in_wall = false;
        let mut broke = false;
        for b in [d.part_box(0), d.part_box(1), d.part_box(2)] {
            let (lo, hi) = (b.min_position(), b.max_position());
            for x in lo.x.floor() as i32..=hi.x.floor() as i32 {
                for y in lo.y.floor() as i32..=hi.y.floor() as i32 {
                    for z in lo.z.floor() as i32..=hi.z.floor() as i32 {
                        let state = c.world.block(x, y, z);
                        if c.facts.is_air(state) {
                            continue;
                        }
                        let name = c.name(x, y, z);
                        if transparent.contains(name) {
                            continue;
                        }
                        if c.griefing && !immune.contains(name) {
                            fx.push(Fx::Set([x, y, z], "minecraft:air", None));
                            broke = true;
                        } else {
                            in_wall = true;
                        }
                    }
                }
            }
        }
        if broke {
            // level event 2008: a puff where the head broke through
            let h = d.parts[0];
            fx.push(Fx::Particle(ParticleType::Explosion, [h.x, h.y, h.z], [0.0; 3]));
        }
        if let Some(d) = self.dragon.as_mut() {
            d.in_wall = in_wall;
        }
    }

    /// `tickDeath`: rising for 200 ticks, the bursts, the experience, then the
    /// exit portal, the egg and a gateway.
    fn tick_death(&mut self, c: &Ctx, fx: &mut Vec<Fx>) {
        let Some(d) = self.dragon.as_mut() else { return };
        d.death_time += 1;
        let t = d.death_time;
        let p = d.position;
        if (180..=200).contains(&t) {
            let r = &mut d.random;
            let o = [f64::from((r.next_float() - 0.5) * 8.0), f64::from((r.next_float() - 0.5) * 4.0), f64::from((r.next_float() - 0.5) * 8.0)];
            fx.push(Fx::Particle(ParticleType::ExplosionEmitter, [p.x + o[0], p.y + 2.0 + o[1], p.z + o[2]], [0.0; 3]));
        }
        if t == 1 && d.killed_by_player {
            fx.push(Fx::Killed([p.x, p.y, p.z]));
        }
        let xp = if self.previously_killed { 500 } else { 12000 };
        if t > 150 && t % 5 == 0 && c.drops {
            fx.push(Fx::Orbs([p.x, p.y, p.z], (xp as f32 * 0.08) as u32));
        }
        d.position.y += 0.1;
        for part in &mut d.parts {
            part.y += 0.1;
        }
        if t >= 200 {
            if c.drops {
                fx.push(Fx::Orbs([p.x, p.y, p.z], (xp as f32 * 0.2) as u32));
            }
            self.dragon = None;
            self.killed_now(c, fx);
        }
    }

    /// `EnderDragonFight.setDragonKilled`: the exit portal opens, a gateway
    /// is made, the first time the egg on the podium.
    fn killed_now(&mut self, c: &Ctx, fx: &mut Vec<Fx>) {
        self.podium(true, fx);
        if let Some(g) = self.gateways.pop() {
            let a = 2.0 * (-std::f64::consts::PI + std::f64::consts::PI / 20.0 * f64::from(g));
            let o = [(96.0 * a.cos()).floor() as i32, 75, (96.0 * a.sin()).floor() as i32];
            gateway(o, fx);
        }
        if !self.previously_killed {
            // on top of the pillar (the podium is rewritten first)
            fx.push(Fx::Set([0, self.podium_y + 4, 0], "minecraft:dragon_egg", None));
        }
        let _ = c;
        self.previously_killed = true;
        self.killed = true;
        self.save();
    }

    /// EndPodiumFeature at the portal level, active or not.
    fn podium(&self, active: bool, fx: &mut Vec<Fx>) {
        let oy = self.podium_y;
        for y in oy - 1..=oy + 32 {
            for z in -4i32..=4 {
                for x in -4i32..=4 {
                    let d = f64::from(x * x + (y - oy) * (y - oy) + z * z);
                    let inside = d < 2.5 * 2.5;
                    if !(inside || d < 3.5 * 3.5) {
                        continue;
                    }
                    let name = if y < oy {
                        if inside { "minecraft:bedrock" } else { "minecraft:end_stone" }
                    } else if y > oy {
                        "minecraft:air"
                    } else if !inside {
                        "minecraft:bedrock"
                    } else if active {
                        "minecraft:end_portal"
                    } else {
                        "minecraft:air"
                    };
                    fx.push(Fx::Set([x, y, z], name, None));
                }
            }
        }
        for dy in 0..4 {
            fx.push(Fx::Set([0, oy + dy, 0], "minecraft:bedrock", None));
        }
        for (facing, d) in [("north", [0, -1]), ("south", [0, 1]), ("west", [-1, 0]), ("east", [1, 0])] {
            fx.push(Fx::Set([d[0], oy + 2, d[1]], "minecraft:wall_torch", Some(("facing", facing))));
        }
    }

    fn spawn_fireball(&mut self, at: Vec3, dir: Vec3) {
        let l = (dir.x * dir.x + dir.y * dir.y + dir.z * dir.z).sqrt().max(1.0e-6);
        // assignDirectionalMovement: the direction times the power 0.1
        let velocity = Vec3::new(dir.x / l * 0.1, dir.y / l * 0.1, dir.z / l * 0.1);
        self.fireballs.push(Fireball { position: at, previous: at, velocity, age: 0 });
    }

    /// `DragonFireball`: accelerating, bursting into a breath cloud on impact.
    fn tick_fireballs(&mut self, c: &Ctx, fx: &mut Vec<Fx>) {
        let mut balls = std::mem::take(&mut self.fireballs);
        balls.retain_mut(|b| {
            b.previous = b.position;
            b.age += 1;
            let v = b.velocity;
            let next = Vec3::new(b.position.x + v.x, b.position.y + v.y, b.position.z + v.z);
            let l = (v.x * v.x + v.y * v.y + v.z * v.z).sqrt().max(1.0e-9);
            b.velocity = Vec3::new((v.x + v.x / l * 0.1) * 0.95, (v.y + v.y / l * 0.1) * 0.95, (v.z + v.z / l * 0.1) * 0.95);
            let hit_block = c.solid(next.x.floor() as i32, next.y.floor() as i32, next.z.floor() as i32);
            let hit_player = c.player.alive && c.player.bounds.intersects(Aabb::new(Vec3::new(next.x - 0.5, next.y - 0.5, next.z - 0.5), Vec3::new(next.x + 0.5, next.y + 0.5, next.z + 0.5)));
            if hit_block || hit_player || b.age > 600 {
                self.clouds.push(Breath { at: [next.x, next.y, next.z], radius: 3.0, age: 0, duration: 600, from_dragon: false });
                fx.push(Fx::Particle(ParticleType::Explosion, [next.x, next.y, next.z], [0.0; 3]));
                return false;
            }
            b.position = next;
            fx.push(Fx::Particle(ParticleType::DragonBreath, [next.x, next.y + 0.5, next.z], [0.0; 3]));
            true
        });
        self.fireballs = balls;
    }

    /// The breath clouds: growing (a fireball's), puffing, harming the player
    /// every 20 ticks after their wait.
    fn tick_breath(&mut self, c: &Ctx, fx: &mut Vec<Fx>) {
        let flame_over = self.dragon.as_ref().is_none_or(|d| !matches!(d.phase, Phase::Flaming { .. }));
        let p = c.player;
        let mut clouds = std::mem::take(&mut self.clouds);
        clouds.retain_mut(|cl| {
            if cl.from_dragon && flame_over {
                return false;
            }
            cl.age += 1;
            if cl.age >= cl.duration {
                return false;
            }
            if !cl.from_dragon {
                cl.radius += (7.0 - 3.0) / cl.duration as f32;
            }
            let r = cl.radius;
            for _ in 0..((std::f32::consts::PI * r * r) as i32).min(40) {
                let a = self.random.next_float() * std::f32::consts::TAU;
                let d = self.random.next_float().sqrt() * r;
                fx.push(Fx::Particle(ParticleType::DragonBreath, [cl.at[0] + f64::from(a.cos() * d), cl.at[1], cl.at[2] + f64::from(a.sin() * d)], [0.0; 3]));
            }
            if cl.age >= 20 && cl.age % 20 == 0 && p.alive && !p.creative {
                let pp = p.position;
                if (pp.x - cl.at[0]).hypot(pp.z - cl.at[2]) <= f64::from(r) && (pp.y - cl.at[1]).abs() < 1.0 {
                    // instant damage: I (6) from the breath, II (12) from a fireball
                    fx.push(Fx::Hurt("minecraft:indirect_magic", if cl.from_dragon { 6.0 } else { 12.0 }, None));
                }
            }
            true
        });
        self.clouds = clouds;
    }

    // --- the player's hits ---------------------------------------------

    /// The part a ray from `eye` along `dir` meets first within `reach`.
    pub fn picked(&self, eye: [f64; 3], dir: [f64; 3], reach: f64) -> Option<(usize, f64)> {
        let d = self.dragon.as_ref().filter(|d| d.alive())?;
        (0..8).filter_map(|i| Some((i, ray_box(eye, dir, reach, d.part_box(i))?))).min_by(|a, b| a.1.total_cmp(&b.1))
    }
    /// The parts as arrow targets (`Who::Mob(PART_WHO + part)`).
    pub fn targets(&self) -> Vec<(u32, Aabb)> {
        match self.dragon.as_ref().filter(|d| d.alive()) {
            Some(d) => d.boxes().into_iter().enumerate().map(|(i, b)| (PART_WHO + i as u32, b)).collect(),
            None => Vec::new(),
        }
    }
    /// A part hit by the player: melee, or an arrow (`arrow`).
    pub fn hit(&mut self, part: usize, damage: f32, arrow: bool) -> Hurt {
        match self.dragon.as_mut() {
            Some(d) => d.hurt(part, damage, true, arrow, true),
            None => Hurt::Refused,
        }
    }
    /// `ServerExplosion.hurtEntities` on the dragon and its parts (the
    /// blast's exposure taken as whole).
    pub fn explosion(&mut self, centre: [f64; 3], radius: f32) {
        let Some(d) = self.dragon.as_mut() else { return };
        let diameter = f64::from(radius * 2.0);
        let dist = |p: Vec3| ((p.x - centre[0]).powi(2) + (p.y - centre[1]).powi(2) + (p.z - centre[2]).powi(2)).sqrt() / diameter;
        let hits: Vec<(usize, f32)> = std::iter::once((2, d.position))
            .chain((0..8).map(|i| (i, d.parts[i])))
            .filter_map(|(part, at)| {
                let dd = dist(at);
                (dd <= 1.0).then(|| {
                    let pow = 1.0 - dd;
                    (part, ((pow * pow + pow) / 2.0 * 7.0 * diameter + 1.0) as f32)
                })
            })
            .collect();
        for (part, dmg) in hits {
            let _ = d.hurt(part, dmg, true, false, false);
        }
    }

    /// The boss bar (`ServerBossEvent`, pink): the health fraction, shown to
    /// a player within 192 of (0, 128, 0).
    pub fn boss(&self, player: Vec3) -> Option<f32> {
        let d = self.dragon.as_ref()?;
        (dist2(player, Vec3::new(0.0, 128.0, 0.0)) <= 192.0 * 192.0).then_some((d.health / MAX_HEALTH).clamp(0.0, 1.0))
    }

    // --- drawing ------------------------------------------------------------

    /// `EnderDragonRenderer`: the model posed from the flight history, its
    /// eyes, the healing beam; the fireballs facing the camera.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&self, r: &mut Raster, cam: &Camera, textures: &mut MobTextures, quads: &mut Vec<Vertex>, model: &Part, crystals: &[Crystal], partial: f32) {
        let camera = glam::DVec3::new(f64::from(cam.x) / 256.0, f64::from(cam.y) / 256.0, f64::from(cam.z) / 256.0);
        let a = partial;
        let flush = |r: &mut Raster, textures: &mut MobTextures, quads: &mut Vec<Vertex>| {
            let mut ids = Vec::new();
            crate::mobs::texture_ids(quads, &mut ids);
            textures.load(&ids);
            r.mob_quads(cam, quads, textures, false);
            quads.clear();
        };
        quads.clear();
        if let (Some(d), Some(skin), Some(eyes)) = (self.dragon.as_ref(), textures.rect("entity/enderdragon/dragon"), textures.rect("entity/enderdragon/dragon_eyes")) {
            let pos = glam::DVec3::new(d.previous.x + (d.position.x - d.previous.x) * f64::from(a), d.previous.y + (d.position.y - d.previous.y) * f64::from(a), d.previous.z + (d.position.z - d.previous.z) * f64::from(a));
            let view = f64::from(r.view) + 16.0;
            if (pos - camera).length_squared() < view * view && r.sphere_in_view(cam, [pos.x, pos.y + 2.0, pos.z], 14.0) {
                self.pose(d, model, pos, camera, a, skin, eyes, quads);
                flush(r, textures, quads);
            }
            // the healing beam to its crystal
            if let (Some(c), Some(beam)) = (d.nearest_crystal.and_then(|n| crystals.iter().find(|c| dist2(c.position, n) < 0.01)), textures.rect("entity/end_crystal/end_crystal_beam")) {
                let age = c.time as f32 + a;
                let bob = f64::from(crystal_bob(age));
                let to = glam::DVec3::new(c.position.x, c.position.y + bob, c.position.z);
                beam_quads(pos, to - pos, d.ticks as f32 + a, camera, beam, quads);
                flush(r, textures, quads);
            }
        }
        // the fireballs (`DragonFireballRenderer`: scale 2, full bright)
        if !self.fireballs.is_empty()
            && let Some(s) = textures.rect("entity/enderdragon/dragon_fireball")
        {
            let t = std::f32::consts::TAU / 1024.0;
            let (sy, cy) = ((cam.yaw as f32 * t).sin(), (cam.yaw as f32 * t).cos());
            let (sp, cp) = ((cam.pitch as f32 * t).sin(), (cam.pitch as f32 * t).cos());
            let right = glam::Vec3::new(-cy, 0.0, sy);
            let up = glam::Vec3::new(-sy * sp, cp, -cy * sp);
            for b in &self.fireballs {
                let p = (glam::DVec3::new(b.previous.x, b.previous.y, b.previous.z).lerp(glam::DVec3::new(b.position.x, b.position.y, b.position.z), f64::from(a)) - camera).as_vec3();
                for (c, uv) in [(p - right - up, [s[0], s[3]]), (p + right - up, [s[2], s[3]]), (p + right + up, [s[2], s[1]]), (p - right + up, [s[0], s[1]])] {
                    quads.push(Vertex { normal: [0; 4], pos: c.to_array(), uv, layer: 0, color: 0xFFFF_FFFF, light: 240 | 240 << 8, glint_uv: [0.0, 0.0] });
                }
            }
            flush(r, textures, quads);
        }
    }

    /// The dragon's model and its eyes into `out` (game/dragon.rs `dragon_geometry`).
    #[allow(clippy::too_many_arguments)]
    fn pose(&self, d: &Dragon, model: &Part, pos: glam::DVec3, camera: glam::DVec3, a: f32, skin: [f32; 4], eyes: [f32; 4], out: &mut Vec<Vertex>) {
        let h = |delay: usize| d.sample_lerp(delay, a);
        let yr = h(7).1;
        let rot2 = (h(5).0 - h(10).0) as f32;
        let mut base = glam::Mat4::from_translation((pos - camera).as_vec3())
            * glam::Mat4::from_rotation_y((-yr).to_radians())
            * glam::Mat4::from_rotation_x((rot2 * 10.0).to_radians())
            * glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, 1.0))
            * glam::Mat4::from_scale(glam::Vec3::new(-1.0, -1.0, 1.0))
            * glam::Mat4::from_translation(glam::Vec3::new(0.0, -1.501, 0.0));
        let flap = (d.old_flap + (d.flap - d.old_flap) * a) * std::f32::consts::TAU;
        let mut bounce = (flap - 1.0).sin() + 1.0;
        bounce = (bounce * bounce + bounce * 2.0) * 0.05;
        base *= glam::Mat4::from_translation(glam::Vec3::new(0.0, (bounce - 2.0) * 16.0, -48.0) / 16.0) * glam::Mat4::from_rotation_x((bounce * 2.0).to_radians());
        let mut poses = Poses::new(model);
        poses.get("jaw")[3] = (flap.sin() + 1.0) * 0.2;
        let sitting = d.phase.sitting();
        let landing = matches!(d.phase, Phase::Landing { .. } | Phase::Takeoff { .. });
        let egg_dist = {
            let p = Vec3::new(0.5, f64::from(self.podium_y + 4), 0.5);
            dist2(p, d.position).sqrt()
        };
        let head_offset = |part: usize, start: (f64, f32), point: (f64, f32)| -> f32 {
            if landing {
                part as f32 / (egg_dist / 4.0).max(1.0) as f32
            } else if sitting {
                part as f32
            } else if part == 6 {
                0.0
            } else {
                (point.0 - start.0) as f32
            }
        };
        let start = h(6);
        let rot2y = wrap(h(5).1 - h(10).1);
        let rot = wrap(h(5).1 + rot2y / 2.0);
        let deg = std::f32::consts::PI / 180.0;
        let (mut xx, mut yy, mut zz) = (0.0f32, 20.0f32, -12.0f32);
        for i in 0..5 {
            let point = h(5 - i);
            let pose = poses.get(&format!("neck{i}"));
            let neck_x = (i as f32 * 0.45 + flap).cos() * 0.15;
            pose[4] = wrap(point.1 - start.1) * deg * 1.5;
            pose[3] = neck_x + head_offset(i, start, point) * deg * 1.5 * 5.0;
            pose[5] = -wrap(point.1 - rot) * deg * 1.5;
            pose[0] = xx;
            pose[1] = yy;
            pose[2] = zz;
            let (xr, yrr) = (pose[3], pose[4]);
            xx -= yrr.sin() * xr.cos() * 10.0;
            yy += xr.sin() * 10.0;
            zz -= yrr.cos() * xr.cos() * 10.0;
        }
        let current = h(0);
        let head = poses.get("head");
        head[0] = xx;
        head[1] = yy;
        head[2] = zz;
        head[4] = wrap(current.1 - start.1) * deg;
        head[3] = wrap(head_offset(6, start, current)) * deg * 1.5 * 5.0;
        head[5] = -wrap(current.1 - rot) * deg;
        poses.get("body")[5] = -rot2y * 1.5 * deg;
        let lw = [0.125 - flap.cos() * 0.2, -0.25, -(flap.sin() + 0.125) * 0.8];
        let lt = ((flap + 2.0).sin() + 0.5) * 0.75;
        {
            let p = poses.get("left_wing");
            (p[3], p[4], p[5]) = (lw[0], lw[1], lw[2]);
        }
        poses.get("left_wing_tip")[5] = lt;
        {
            let p = poses.get("right_wing");
            (p[3], p[4], p[5]) = (lw[0], -lw[1], -lw[2]);
        }
        poses.get("right_wing_tip")[5] = -lt;
        for side in ["left", "right"] {
            poses.get(&format!("{side}_hind_leg"))[3] = 1.0 + bounce * 0.1;
            poses.get(&format!("{side}_hind_leg_tip"))[3] = 0.5 + bounce * 0.1;
            poses.get(&format!("{side}_hind_foot"))[3] = 0.75 + bounce * 0.1;
            poses.get(&format!("{side}_front_leg"))[3] = 1.3 + bounce * 0.1;
            poses.get(&format!("{side}_front_leg_tip"))[3] = -0.5 - bounce * 0.1;
            poses.get(&format!("{side}_front_foot"))[3] = 0.75 + bounce * 0.1;
        }
        let mut tail_x = 0.0f32;
        let (mut xx, mut yy, mut zz) = (0.0f32, 10.0f32, 60.0f32);
        let start = h(11);
        for i in 0..12 {
            let point = h(12 + i);
            tail_x += (i as f32 * 0.45 + flap).sin() * 0.05;
            let p = poses.get(&format!("tail{i}"));
            p[4] = (wrap(point.1 - start.1) * 1.5 + 180.0) * deg;
            p[3] = tail_x + (point.0 - start.0) as f32 * deg * 1.5 * 5.0;
            p[5] = wrap(point.1 - rot) * deg * 1.5;
            p[0] = xx;
            p[1] = yy;
            p[2] = zz;
            let (xr, yrr) = (p[3], p[4]);
            yy += xr.sin() * 10.0;
            zz -= yrr.cos() * xr.cos() * 10.0;
            xx -= yrr.sin() * xr.cos() * 10.0;
        }
        // the End is lit full (its brightness table)
        let light = 240 | 240 << 8;
        let death = if d.death_time > 0 { d.death_time as f32 + a } else { 0.0 };
        // the dissolve approximated by fading out
        let color = if death > 0.0 { (((1.0 - death / 200.0) * 255.0).clamp(0.0, 255.0) as u32) << 24 | 0x00FF_FFFF } else { 0xFFFF_FFFF };
        let overlay = u32::from(d.hurt_time > 0);
        render::draw(model, base, &poses, skin, color, light, overlay, out);
        // `RenderTypes.eyes`: the glowing eyes on top (drawn a hair nearer,
        // as the depth test here is strict)
        let from = out.len();
        render::draw(model, base, &poses, eyes, 0xFFFF_FFFF, 240 | 240 << 8, 0, out);
        for v in &mut out[from..] {
            v.pos = v.pos.map(|c| c * 0.997);
        }
    }

    /// Whether the exit portal is open (the dragon was killed).
    pub fn portal_open(&self) -> bool {
        self.killed
    }
    /// The fight in a line (tests).
    pub fn status(&self) -> String {
        match &self.dragon {
            Some(d) => format!(
                "dragon at ({:.1} {:.1} {:.1}) phase {} health {:.1} death {} healing {} | crystals {} fireballs {} clouds {}",
                d.position.x, d.position.y, d.position.z, d.phase.id(), d.health, d.death_time, d.nearest_crystal.is_some(), self.alive_crystals, self.fireballs.len(), self.clouds.len()
            ),
            None => format!("no dragon; killed {} previously {} gateways left {}", self.killed, self.previously_killed, self.gateways.len()),
        }
    }
    /// The dragon put at `at` in a phase (tests).
    pub fn place(&mut self, at: [f64; 3], phase: i32) {
        if let Some(d) = self.dragon.as_mut() {
            d.position = Vec3::new(at[0], at[1], at[2]);
            d.previous = d.position;
            d.history = [(at[1], d.yaw); 64];
            d.phase = Phase::from_id(phase);
        }
    }
}

/// `EnderDragonRenderer.submitCrystalBeams`: an eight-sided tube from
/// `from` (+2 up) along `delta`, its texture scrolling; cut where the
/// texture repeats (the entity rasteriser takes one tile a quad), its
/// black to white fade taken per piece.
fn beam_quads(from: glam::DVec3, delta: glam::DVec3, time: f32, camera: glam::DVec3, s: [f32; 4], out: &mut Vec<Vertex>) {
    let (dx, dy, dz) = (delta.x as f32, delta.y as f32, delta.z as f32);
    let horizontal = (dx * dx + dz * dz).sqrt();
    let length = (dx * dx + dy * dy + dz * dz).sqrt();
    if length < 0.01 {
        return;
    }
    let m = glam::Mat4::from_translation((from - camera).as_vec3() + glam::Vec3::new(0.0, 2.0, 0.0))
        * glam::Mat4::from_rotation_y(-dz.atan2(dx) - std::f32::consts::FRAC_PI_2)
        * glam::Mat4::from_rotation_x(-horizontal.atan2(dy) - std::f32::consts::FRAC_PI_2);
    // v along the beam: -time/100 at the start, length/32 more at the end
    let v_at = |f: f32| -time * 0.01 + length / 32.0 * f;
    let mut cuts = vec![0.0f32];
    let (v0, v1) = (v_at(0.0), v_at(1.0));
    let mut k = v0.floor() + 1.0;
    while k < v1 {
        cuts.push((k - v0) / (v1 - v0));
        k += 1.0;
    }
    // at least four pieces for the fade
    for q in 1..4 {
        cuts.push(q as f32 / 4.0);
    }
    cuts.push(1.0);
    cuts.sort_by(f32::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
    let u = |x: f32| s[0] + (s[2] - s[0]) * x;
    for w in cuts.windows(2) {
        let (f0, f1) = (w[0], w[1]);
        let tile = v_at((f0 + f1) / 2.0).floor();
        let tv = |f: f32| s[1] + (v_at(f) - tile).clamp(0.0, 0.999);
        let rad = |f: f32| 0.75 * (0.2 + 0.8 * f);
        let grey = ((f0 + f1) / 2.0 * 255.0) as u32;
        let color = 0xFF00_0000 | grey << 16 | grey << 8 | grey;
        let (mut last_sin, mut last_cos, mut last_u) = (0.0f32, 1.0f32, 0.0f32);
        for i in 1..=8 {
            let ang = i as f32 * std::f32::consts::TAU / 8.0;
            let (sin, cos) = (ang.sin(), ang.cos());
            let uu = i as f32 / 8.0;
            for (p, uv) in [
                (glam::Vec3::new(last_sin * rad(f0), last_cos * rad(f0), length * f0), [u(last_u), tv(f0)]),
                (glam::Vec3::new(last_sin * rad(f1), last_cos * rad(f1), length * f1), [u(last_u), tv(f1)]),
                (glam::Vec3::new(sin * rad(f1), cos * rad(f1), length * f1), [u(uu), tv(f1)]),
                (glam::Vec3::new(sin * rad(f0), cos * rad(f0), length * f0), [u(uu), tv(f0)]),
            ] {
                out.push(Vertex { normal: [0; 4], pos: m.transform_point3(p).to_array(), uv, layer: 0, color, light: 240 | 240 << 8, glint_uv: [0.0, 0.0] });
            }
            (last_sin, last_cos, last_u) = (sin, cos, uu);
        }
    }
}

/// `EndCrystalRenderer.getY`: the crystal's bob.
fn crystal_bob(age: f32) -> f32 {
    let f = (age * 0.2).sin() / 2.0 + 0.5;
    (f * f + f) * 0.4 - 1.4
}

/// EndGatewayFeature: the gateway block in a bedrock cross.
fn gateway(o: [i32; 3], fx: &mut Vec<Fx>) {
    for y in -2i32..=2 {
        for z in -1i32..=1 {
            for x in -1i32..=1 {
                let (sx, sy, sz) = (x == 0, y == 0, z == 0);
                let end = y.abs() == 2;
                let name = if sx && sy && sz {
                    "minecraft:end_gateway"
                } else if sy {
                    "minecraft:air"
                } else if end && sx && sz || (sx || sz) && !end {
                    "minecraft:bedrock"
                } else {
                    "minecraft:air"
                };
                fx.push(Fx::Set([o[0] + x, o[1] + y, o[2] + z], name, None));
            }
        }
    }
}

/// An open exit portal: bedrock at 0 y 0 beside end portal blocks.
fn portal_active(c: &Ctx) -> bool {
    (0..256).any(|y| c.name(0, y, 0) == "minecraft:bedrock" && (-3..=3).any(|d| c.name(d, y, 0) == "minecraft:end_portal"))
}

/// The crystal nearest the dragon among those its box grown by 32 touches.
fn nearest_crystal(crystals: &[Crystal], p: Vec3) -> Option<Vec3> {
    let reach = Aabb::new(Vec3::new(p.x - 40.0, p.y - 32.0, p.z - 40.0), Vec3::new(p.x + 40.0, p.y + 40.0, p.z + 40.0));
    crystals
        .iter()
        .filter(|c| reach.intersects(Aabb::new(Vec3::new(c.position.x - 1.0, c.position.y, c.position.z - 1.0), Vec3::new(c.position.x + 1.0, c.position.y + 2.0, c.position.z + 1.0))))
        .min_by(|a, b| dist2(a.position, p).total_cmp(&dist2(b.position, p)))
        .map(|c| c.position)
}

/// Whether nothing solid lies between `a` and `b` (`ClipContext.Block.COLLIDER`).
fn clear_line(c: &Ctx, a: Vec3, b: Vec3) -> bool {
    let d = [b.x - a.x, b.y - a.y, b.z - a.z];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    if len < 1e-6 {
        return true;
    }
    let mut cell = [a.x.floor() as i32, a.y.floor() as i32, a.z.floor() as i32];
    let end = [b.x.floor() as i32, b.y.floor() as i32, b.z.floor() as i32];
    let p = [a.x, a.y, a.z];
    let step: [i32; 3] = std::array::from_fn(|i| if d[i] > 0.0 { 1 } else { -1 });
    let delta: [f64; 3] = std::array::from_fn(|i| if d[i] == 0.0 { f64::MAX } else { (len / d[i]).abs() });
    let mut t: [f64; 3] = std::array::from_fn(|i| {
        if d[i] == 0.0 {
            f64::MAX
        } else {
            let next = if d[i] > 0.0 { f64::from(cell[i] + 1) - p[i] } else { p[i] - f64::from(cell[i]) };
            next / d[i].abs() * len
        }
    });
    for _ in 0..200 {
        if cell != [a.x.floor() as i32, a.y.floor() as i32, a.z.floor() as i32] && c.solid(cell[0], cell[1], cell[2]) && cell != end {
            return false;
        }
        if cell == end {
            return true;
        }
        let i = if t[0] < t[1] && t[0] < t[2] { 0 } else if t[1] < t[2] { 1 } else { 2 };
        if t[i] > len {
            return true;
        }
        cell[i] += step[i];
        t[i] += delta[i];
    }
    true
}

/// Where a ray first enters `b`, within `reach`.
fn ray_box(eye: [f64; 3], dir: [f64; 3], reach: f64, b: Aabb) -> Option<f64> {
    let (lo, hi) = (b.min_position(), b.max_position());
    let (lo, hi) = ([lo.x, lo.y, lo.z], [hi.x, hi.y, hi.z]);
    let (mut t0, mut t1) = (0.0f64, reach);
    for a in 0..3 {
        if dir[a].abs() < 1e-12 {
            if eye[a] < lo[a] || eye[a] > hi[a] {
                return None;
            }
            continue;
        }
        let (mut n, mut f) = ((lo[a] - eye[a]) / dir[a], (hi[a] - eye[a]) / dir[a]);
        if n > f {
            std::mem::swap(&mut n, &mut f);
        }
        t0 = t0.max(n);
        t1 = t1.min(f);
        if t0 > t1 {
            return None;
        }
    }
    Some(t0)
}

fn dist2(a: Vec3, b: Vec3) -> f64 {
    (a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)
}
fn normalize(v: [f64; 3]) -> [f64; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l < 1e-12 { [0.0; 3] } else { v.map(|c| c / l) }
}
/// `Entity.calculateViewVector(pitch, yaw)`
fn view_vector(yaw: f32, pitch: f32) -> [f64; 3] {
    let (p, y) = (pitch.to_radians(), -yaw.to_radians());
    [f64::from(y.sin() * p.cos()), f64::from(-p.sin()), f64::from(y.cos() * p.cos())]
}
fn wrap(d: f32) -> f32 {
    let r = d.rem_euclid(360.0);
    if r >= 180.0 { r - 360.0 } else { r }
}
fn wrap64(d: f64) -> f64 {
    let r = d.rem_euclid(360.0);
    if r >= 180.0 { r - 360.0 } else { r }
}
