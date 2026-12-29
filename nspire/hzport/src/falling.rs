//! Falling blocks (`FallingBlockEntity`): sand, gravel, concrete powder,
//! anvils, dripstone... Horizon's block simulation takes the block away and
//! reports `LevelEvent::FallingBlock`; this is the entity that then falls
//! (game.rs `tick_falling`/`fall_step`: 0.04 gravity, 0.98 drag, collisions)
//! and lands through `Behaviours::falling_block_landed`, or drops its item.
use crate::player::Player;
use horizon_core::geometry::Vec3;
use horizon_motion_core::falling_block::{self, Damage};

pub struct Falling {
    pub state: u32,
    pub position: Vec3,
    pub previous: Vec3,
    velocity: Vec3,
    /// `FallingBlockEntity.time`
    age: i32,
    pub fall_distance: f64,
    pub damage: Damage,
}

/// What a tick did to it.
pub enum Step {
    Falling,
    /// on the ground at this block: place it (or drop it)
    Landed([i32; 3]),
    /// fell too long: its item drops here
    Dropped(Vec3),
}

impl Falling {
    /// `FallingBlockEntity.fall`: at the block's centre, still.
    pub fn new(pos: [i32; 3], state: u32, name: &str, hurt_per_distance: Option<f32>) -> Self {
        let mut damage = Damage::falling(name);
        if let Some(per) = hurt_per_distance {
            damage.hurt_entities = true;
            damage.per_distance = per;
        }
        let p = Vec3::new(f64::from(pos[0]) + 0.5, f64::from(pos[1]), f64::from(pos[2]) + 0.5);
        Self { state, position: p, previous: p, velocity: Vec3::ZERO, age: 0, fall_distance: 0.0, damage }
    }

    /// `FallingBlockEntity.tick`'s move (game.rs `fall_step`, without the
    /// cobweb and bubble column effects).
    pub fn tick(&mut self, player: &Player, bottom: i32, top: i32) -> Step {
        self.previous = self.position;
        self.age = self.age.wrapping_add(1);
        self.velocity.y -= 0.04;
        let wanted = self.velocity;
        let movement = player.resolve(falling_block::bounds(self.position), wanted, false);
        let next = Vec3::new(self.position.x + movement.x, self.position.y + movement.y, self.position.z + movement.z);
        let on_ground = wanted.y < 0.0 && movement.y != wanted.y;
        // off the ground it gives up after 600 ticks (100 outside the world)
        let y = next.y.floor() as i32;
        let outside = y <= bottom || y >= top;
        if !on_ground && (self.age > 100 && outside || self.age > 600) {
            return Step::Dropped(next);
        }
        if next.y < self.position.y {
            self.fall_distance += self.position.y - next.y;
        }
        self.position = next;
        if on_ground {
            return Step::Landed([next.x.floor() as i32, next.y.floor() as i32, next.z.floor() as i32]);
        }
        if movement.x != wanted.x {
            self.velocity.x = 0.0;
        }
        if movement.y != wanted.y {
            self.velocity.y = 0.0;
        }
        if movement.z != wanted.z {
            self.velocity.z = 0.0;
        }
        self.velocity = Vec3::new(self.velocity.x * 0.98, self.velocity.y * 0.98, self.velocity.z * 0.98);
        Step::Falling
    }

    /// `FallingBlockRenderer`: the block's centre between the last two ticks.
    pub fn centre(&self, partial: f64) -> [f64; 3] {
        let l = |a: f64, b: f64| a + (b - a) * partial;
        [l(self.previous.x, self.position.x), l(self.previous.y, self.position.y) + 0.5, l(self.previous.z, self.position.z)]
    }

    /// The box it hurts on landing (`FallingBlockEntity.causeFallDamage`).
    pub fn hits(&self, lo: [f64; 3], hi: [f64; 3]) -> bool {
        let b = falling_block::bounds(self.position);
        let (min, max) = (b.min_position(), b.max_position());
        min.x < hi[0] && max.x > lo[0] && min.y < hi[1] && max.y > lo[1] && min.z < hi[2] && max.z > lo[2]
    }
}
