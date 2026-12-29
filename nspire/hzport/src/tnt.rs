//! Primed TNT and explosions, after Horizon's game (game/tnt.rs,
//! game/explosion.rs): `PrimedTnt` (80-tick fuse, gravity, drag, bounce;
//! `TntRenderer`'s swell and white flash) and `ServerExplosion` (the 16³
//! ray march against each block's blast resistance, the hit blocks shuffled
//! and broken, their loot thinned by the blast, TNT in it primed on a short
//! fuse, the player hurt and pushed by how much of them the blast sees).
//! Not here: a TNT drifting in water currents, fire.
use crate::player::Player;
use horizon_core::geometry::{Aabb, Vec3};
use horizon_core::random::RandomSource;

/// `PrimedTnt`'s width and height.
const SIZE: f64 = 0.98;
/// TNT's explosion power.
pub const POWER: f32 = 4.0;

#[derive(Clone, Debug)]
pub struct PrimedTnt {
    pub position: Vec3,
    pub previous: Vec3,
    velocity: Vec3,
    pub fuse: i32,
    on_ground: bool,
}

impl PrimedTnt {
    /// `new PrimedTnt(level, x + 0.5, y, z + 0.5)`, pushed along `rot`.
    pub fn new(pos: [i32; 3], rot: f64, fuse: i32) -> Self {
        let position = Vec3::new(f64::from(pos[0]) + 0.5, f64::from(pos[1]), f64::from(pos[2]) + 0.5);
        Self { position, previous: position, velocity: Vec3::new(-rot.sin() * 0.02, f64::from(0.2f32), -rot.cos() * 0.02), fuse, on_ground: false }
    }
    pub fn bounds(&self) -> Aabb {
        let h = SIZE / 2.0;
        Aabb::new(
            Vec3::new(self.position.x - h, self.position.y, self.position.z - h),
            Vec3::new(self.position.x + h, self.position.y + SIZE, self.position.z + h),
        )
    }
    /// `PrimedTnt.tick` (without fluid currents): true when the fuse ran out.
    pub fn tick(&mut self, player: &Player) -> bool {
        self.previous = self.position;
        self.velocity.y -= 0.04;
        let wanted = self.velocity;
        let moved = player.resolve(self.bounds(), wanted, self.on_ground);
        self.position = Vec3::new(self.position.x + moved.x, self.position.y + moved.y, self.position.z + moved.z);
        self.on_ground = wanted.y < 0.0 && moved.y != wanted.y;
        if moved.x != wanted.x {
            self.velocity.x = 0.0;
        }
        if moved.z != wanted.z {
            self.velocity.z = 0.0;
        }
        if moved.y != wanted.y {
            self.velocity.y = 0.0;
        }
        self.velocity = Vec3::new(self.velocity.x * 0.98, self.velocity.y * 0.98, self.velocity.z * 0.98);
        if self.on_ground {
            self.velocity = Vec3::new(self.velocity.x * 0.7, self.velocity.y * -0.5, self.velocity.z * 0.7);
        }
        self.fuse -= 1;
        self.fuse <= 0
    }
    /// The explosion's centre: `getY(0.0625)`.
    pub fn centre(&self) -> [f64; 3] {
        [self.position.x, self.position.y + SIZE * 0.0625, self.position.z]
    }
    /// `TntRenderer`: where it is drawn (its centre), how much it swells
    /// and whether it flashes white, `partial` into the tick.
    pub fn look(&self, partial: f64) -> ([f64; 3], f32, bool) {
        let fuse = self.fuse as f32 - partial as f32 + 1.0;
        let scale = if fuse < 10.0 {
            let g = (1.0 - fuse / 10.0).clamp(0.0, 1.0);
            1.0 + g * g * g * g * 0.3
        } else {
            1.0
        };
        let lit = fuse >= 0.0 && (fuse / 5.0) as i32 % 2 == 0;
        let l = |a: f64, b: f64| a + (b - a) * partial;
        ([l(self.previous.x, self.position.x), l(self.previous.y, self.position.y) + 0.5, l(self.previous.z, self.position.z)], scale, lit)
    }
}

/// `ServerExplosion.calculateExplodedPositions`: rays from the 16³ grid's
/// surface, each with `radius · (0.7..1.3)` power, losing `(resistance +
/// 0.3) · 0.3` in every non-air block (fluids resist 100) and 0.225 a step
/// of 0.3; the blocks where power was left, in the order vanilla's
/// `HashSet` gives them.
pub fn exploded_positions(player: &mut Player, centre: [f64; 3], radius: f32, resistance: &dyn Fn(u32) -> f32) -> Vec<[i32; 3]> {
    use horizon_world::java_hash_map::{JavaHashMap, JavaKey};
    #[derive(Clone, Copy, PartialEq, Eq)]
    struct Key([i32; 3]);
    impl JavaKey for Key {
        fn java_hash(&self) -> i32 {
            // BlockPos.hashCode: Vec3i's (y + z · 31) · 31 + x
            (self.0[1].wrapping_add(self.0[2].wrapping_mul(31))).wrapping_mul(31).wrapping_add(self.0[0])
        }
        // Vec3i.compareTo: y, then z, then x
        fn comparable_compare(&self, other: &Self) -> Option<std::cmp::Ordering> {
            let ([x, y, z], [ox, oy, oz]) = (self.0, other.0);
            Some(y.cmp(&oy).then(z.cmp(&oz)).then(x.cmp(&ox)))
        }
        fn tie_break(&self, _other: &Self) -> std::cmp::Ordering {
            std::cmp::Ordering::Less
        }
    }
    let mut set: JavaHashMap<Key, ()> = JavaHashMap::default();
    for xx in 0..16 {
        for yy in 0..16 {
            for zz in 0..16 {
                if !(xx == 0 || xx == 15 || yy == 0 || yy == 15 || zz == 0 || zz == 15) {
                    continue;
                }
                let mut xd = f64::from(xx as f32 / 15.0 * 2.0 - 1.0);
                let mut yd = f64::from(yy as f32 / 15.0 * 2.0 - 1.0);
                let mut zd = f64::from(zz as f32 / 15.0 * 2.0 - 1.0);
                let d = (xd * xd + yd * yd + zd * zd).sqrt();
                xd /= d;
                yd /= d;
                zd /= d;
                let mut power = radius * (0.7 + player.world.random.next_float() * 0.6);
                let (mut xp, mut yp, mut zp) = (centre[0], centre[1], centre[2]);
                while power > 0.0 {
                    let pos = [xp.floor() as i32, yp.floor() as i32, zp.floor() as i32];
                    if !(-64..320).contains(&pos[1]) || !player.world.loaded(pos[0], pos[2]) {
                        break;
                    }
                    let state = player.world.block(pos[0], pos[1], pos[2]).0;
                    if state != 0 {
                        power -= (resistance(state) + 0.3) * 0.3;
                    }
                    if power > 0.0 {
                        set.put(Key(pos), ());
                    }
                    xp += xd * f64::from(0.3f32);
                    yp += yd * f64::from(0.3f32);
                    zp += zd * f64::from(0.3f32);
                    power -= 0.225_000_01;
                }
            }
        }
    }
    set.entries().map(|(k, _)| k.0).collect()
}

/// `Explosion.getSeenPercent`: the share of points on a grid over `bounds`
/// whose line to `centre` meets no full block (`occludes`).
pub fn seen_percent(centre: [f64; 3], min: [f64; 3], max: [f64; 3], occludes: &dyn Fn([i32; 3]) -> bool) -> f32 {
    let step = |a: usize| 1.0 / ((max[a] - min[a]) * 2.0 + 1.0);
    let (sx, sy, sz) = (step(0), step(1), step(2));
    if sx < 0.0 || sy < 0.0 || sz < 0.0 {
        return 0.0;
    }
    let ox = (1.0 - (1.0 / sx).floor() * sx) / 2.0;
    let oz = (1.0 - (1.0 / sz).floor() * sz) / 2.0;
    let (mut hits, mut count) = (0u32, 0u32);
    let mut xx = 0.0;
    while xx <= 1.0 {
        let mut yy = 0.0;
        while yy <= 1.0 {
            let mut zz = 0.0;
            while zz <= 1.0 {
                let from = [min[0] + (max[0] - min[0]) * xx + ox, min[1] + (max[1] - min[1]) * yy, min[2] + (max[2] - min[2]) * zz + oz];
                if !blocked(from, centre, occludes) {
                    hits += 1;
                }
                count += 1;
                zz += sz;
            }
            yy += sy;
        }
        xx += sx;
    }
    if count == 0 { 0.0 } else { hits as f32 / count as f32 }
}

/// Whether a full block lies on the segment `a`..`b` (cells it passes, DDA).
fn blocked(a: [f64; 3], b: [f64; 3], occludes: &dyn Fn([i32; 3]) -> bool) -> bool {
    let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let mut cell = a.map(|v| v.floor() as i32);
    let end = b.map(|v| v.floor() as i32);
    let step = d.map(|v| if v > 0.0 { 1 } else { -1 });
    let delta = d.map(|v| if v == 0.0 { f64::INFINITY } else { 1.0 / v.abs() });
    let mut next: [f64; 3] = [0, 1, 2].map(|i| {
        if d[i] > 0.0 { (cell[i] as f64 + 1.0 - a[i]) * delta[i] } else { (a[i] - cell[i] as f64) * delta[i] }
    });
    for _ in 0..64 {
        if occludes(cell) {
            return true;
        }
        if cell == end {
            return false;
        }
        let i = (0..3).min_by(|&x, &y| next[x].total_cmp(&next[y])).unwrap();
        if next[i] > 1.0 {
            return false;
        }
        cell[i] += step[i];
        next[i] += delta[i];
    }
    false
}

/// `ServerExplosion.hurtEntities` for the player: the damage (scaled by how
/// near and how seen) and the push. Creative players aren't hurt and, when
/// flying, not pushed either.
pub fn hurt_player(player: &mut Player, centre: [f64; 3], radius: f32, creative: bool, seen: f32) {
    let diameter = f64::from(radius) * 2.0;
    let p = player.motion.position;
    let d = [p.x - centre[0], p.y - centre[1], p.z - centre[2]];
    let distance = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() / diameter;
    if distance > 1.0 {
        return;
    }
    let eye = player.eye();
    let dir = [p.x - centre[0], eye[1] - centre[1], p.z - centre[2]];
    let len = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
    if len == 0.0 {
        return;
    }
    let seen = f64::from(seen);
    let impact = (1.0 - distance) * seen;
    let damage = ((impact * impact + impact) / 2.0 * 7.0 * diameter + 1.0) as f32;
    if !creative {
        player.hurt("minecraft:explosion", damage);
    }
    if !(creative && player.motion.flying) {
        let k = impact / len;
        let v = &mut player.motion.velocity;
        *v = Vec3::new(v.x + dir[0] * k, v.y + dir[1] * k, v.z + dir[2] * k);
    }
}
