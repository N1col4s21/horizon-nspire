//! Eyes of Ender (game/end.rs): thrown towards the nearest stronghold
//! (`EnderEyeItem.use`, `EyeOfEnder`), or put into an End portal frame
//! (`EnderEyeItem.useOn`), the twelfth lighting the portal.
//!
//! The strongholds: vanilla's concentric rings for the world's seed
//! (`ChunkGeneratorStructureState.generateRingPositions`, distance 32,
//! spread 3, 128 of them) without the biome search that moves each up to
//! 112 blocks, which needs vanilla's whole biome generator. The calculator's
//! own terrain has no strongholds in them: the eye shows the way vanilla's
//! world would have one.
use glam::DVec3;

pub struct EyeOfEnder {
    pub position: DVec3,
    pub previous: DVec3,
    velocity: DVec3,
    target: DVec3,
    life: u32,
    /// 4 in 5 drop as an item after flying, the rest shatter
    survive: bool,
}

/// What an eye did this tick.
pub enum EyeStep {
    Flying,
    Dropped([f64; 3]),
    Shattered([f64; 3]),
}

impl EyeOfEnder {
    /// `EyeOfEnder.signalTo`: from the player's middle towards `target`
    /// (the ring chunk's corner), at most 12 blocks along and 8 up.
    pub fn new(start: DVec3, target: DVec3, survive: bool) -> Self {
        let delta = target - start;
        let horizontal = delta.x.hypot(delta.z);
        let target = if horizontal > 12.0 { start + DVec3::new(delta.x / horizontal * 12.0, 8.0, delta.z / horizontal * 12.0) } else { target };
        Self { position: start, previous: start, velocity: DVec3::ZERO, target, life: 0, survive }
    }

    /// `EyeOfEnder.tick`: fly, then after 80 ticks drop or shatter.
    pub fn tick(&mut self) -> EyeStep {
        self.previous = self.position;
        let next = self.position + self.velocity;
        self.velocity = update_delta(self.velocity, next, self.target);
        self.position = next;
        self.life += 1;
        if self.life <= 80 {
            return EyeStep::Flying;
        }
        let at = self.position.to_array();
        if self.survive { EyeStep::Dropped(at) } else { EyeStep::Shattered(at) }
    }
}

/// `EyeOfEnder.updateDeltaMovement`.
fn update_delta(old: DVec3, position: DVec3, target: DVec3) -> DVec3 {
    let horizontal = DVec3::new(target.x - position.x, 0.0, target.z - position.z);
    let length = horizontal.length();
    let old_horizontal = old.x.hypot(old.z);
    let mut wanted_speed = old_horizontal + 0.0025 * (length - old_horizontal);
    let mut y = old.y;
    if length < 1.0 {
        wanted_speed *= 0.8;
        y *= 0.8;
    }
    let wanted_y = if position.y - old.y < target.y { 1.0 } else { -1.0 };
    horizontal * (wanted_speed / length.max(1.0e-9)) + DVec3::new(0.0, y + (wanted_y - y) * 0.015, 0.0)
}

/// The stronghold ring chunks for `seed` (no biome search, see above).
pub fn stronghold_chunks(seed: i64) -> Vec<[i32; 2]> {
    use horizon_world::worldgen::structure::stronghold::ring_searches;
    let none = std::collections::BTreeSet::new();
    ring_searches(seed, 32, 3, 128)
        .iter()
        .map(|s| {
            let c = s.find_fixed(&none, &mut |_| Vec::new());
            [c.x, c.z]
        })
        .collect()
}

/// `ChunkGenerator.getNearestGeneratedStructure`: the ring chunk closest to
/// the player (by its (8, 32, 8) block), as its corner block.
pub fn nearest(rings: &[[i32; 2]], at: [f64; 3]) -> Option<DVec3> {
    let block = at.map(f64::floor);
    rings
        .iter()
        .min_by(|a, b| {
            let d = |c: &[i32; 2]| (f64::from(c[0] * 16 + 8) - block[0]).powi(2) + (32.0 - block[1]).powi(2) + (f64::from(c[1] * 16 + 8) - block[2]).powi(2);
            d(a).total_cmp(&d(b))
        })
        .map(|c| DVec3::new(f64::from(c[0] * 16), 0.0, f64::from(c[1] * 16)))
}

/// `EndPortalFrameBlock.getOrCreatePortalShape` around `frame`: twelve
/// filled frames in a 5x5 ring (corners free), all facing in or all out.
/// The centre of the 3x3 opening.
pub fn portal_ring_center(frame: [i32; 3], state: &dyn Fn([i32; 3]) -> Option<(String, Option<String>, Option<String>)>) -> Option<[i32; 3]> {
    let mut ring = Vec::with_capacity(12);
    for i in -1..=1 {
        ring.push(([i, -2], "south"));
        ring.push(([i, 2], "north"));
        ring.push(([-2, i], "east"));
        ring.push(([2, i], "west"));
    }
    let opposite = |f: &str| match f {
        "south" => "north",
        "north" => "south",
        "east" => "west",
        _ => "east",
    };
    for &([ox, oz], _) in &ring {
        let c = [frame[0] - ox, frame[1], frame[2] - oz];
        for inward in [true, false] {
            let ok = ring.iter().all(|&([dx, dz], facing)| {
                let Some((name, eye, face)) = state([c[0] + dx, c[1], c[2] + dz]) else { return false };
                let want = if inward { facing } else { opposite(facing) };
                name == "minecraft:end_portal_frame" && eye.as_deref() == Some("true") && face.as_deref() == Some(want)
            });
            if ok {
                return Some(c);
            }
        }
    }
    None
}
