//! Firework rockets (game/fireworks.rs): `FireworkRocketItem.use` while
//! gliding boosts the player (a rocket attached to them), on a block it
//! launches one that speeds up and rises (1.15x sideways, +0.04 up a tick)
//! until its lifetime, `10 * (1 + flight) + rand(6) + rand(7)` ticks. Stars
//! burst without particles here; one boosting the player hurts it as vanilla
//! (5 + 2 a star).
use horizon_core::geometry::Vec3;

pub struct Rocket {
    pub position: Vec3,
    pub previous: Vec3,
    velocity: Vec3,
    life: i32,
    lifetime: i32,
    /// the explosions (stars) it carries
    pub stars: usize,
    /// boosting the player (`attachedToEntity`)
    pub attached: bool,
}

/// What a tick did.
pub enum RocketStep {
    Flying,
    /// its lifetime ended: it bursts here
    Burst { at: Vec3, attached: bool, stars: usize },
}

impl Rocket {
    /// `new FireworkRocketEntity`: (tri, 0.05, tri) and the flight's lifetime
    /// from the rocket's own random (`random` gives `nextInt(n)`, `tri` the
    /// triangle spread).
    pub fn new(at: Vec3, flight: u8, stars: usize, attached: bool, random: &mut dyn FnMut(i32) -> i32, tri: &mut dyn FnMut() -> f64) -> Self {
        let velocity = Vec3::new(tri(), 0.05, tri());
        let lifetime = 10 * (1 + i32::from(flight)) + random(6) + random(7);
        Self { position: at, previous: at, velocity, life: 0, lifetime, stars, attached }
    }

    /// `FireworkRocketEntity.tick`: attached, it pushes the gliding player
    /// along their look (`velocity + look * 0.1 + (look * 1.5 - velocity) * 0.5`)
    /// and rides with them; free, it speeds up and rises.
    pub fn tick(&mut self, player: &mut crate::player::Player) -> RocketStep {
        self.previous = self.position;
        if self.attached {
            let m = &mut player.motion;
            if m.fall_flying {
                let look = player_look(m.yaw, m.pitch);
                let v = m.velocity;
                m.velocity = Vec3::new(
                    v.x + look[0] * 0.1 + (look[0] * 1.5 - v.x) * 0.5,
                    v.y + look[1] * 0.1 + (look[1] * 1.5 - v.y) * 0.5,
                    v.z + look[2] * 0.1 + (look[2] * 1.5 - v.z) * 0.5,
                );
            }
            self.position = m.position;
            self.velocity = m.velocity;
        } else {
            self.velocity = Vec3::new(self.velocity.x * 1.15, self.velocity.y + 0.04, self.velocity.z * 1.15);
            let bounds = horizon_core::geometry::Aabb::new(
                Vec3::new(self.position.x - 0.125, self.position.y, self.position.z - 0.125),
                Vec3::new(self.position.x + 0.125, self.position.y + 0.25, self.position.z + 0.125),
            );
            let moved = player.resolve(bounds, self.velocity, false);
            // a plain rocket flies on along a wall; one with stars bursts on a block
            let blocked = moved.x != self.velocity.x || moved.y != self.velocity.y || moved.z != self.velocity.z;
            self.position = Vec3::new(self.position.x + moved.x, self.position.y + moved.y, self.position.z + moved.z);
            if blocked && self.stars > 0 {
                self.life = self.lifetime;
            }
        }
        self.life += 1;
        if self.life > self.lifetime {
            return RocketStep::Burst { at: self.position, attached: self.attached, stars: self.stars };
        }
        RocketStep::Flying
    }
}

/// `Entity.calculateViewVector`.
fn player_look(yaw: f32, pitch: f32) -> [f64; 3] {
    let (p, y) = (f64::from(pitch).to_radians(), f64::from(-yaw).to_radians());
    let (sy, cy, sp, cp) = (y.sin(), y.cos(), p.sin(), p.cos());
    [sy * cp, -sp, cy * cp]
}
