//! Experience: the player's levels (`entities::Experience`: vanilla's
//! `Player.giveExperiencePoints`), and the orbs that carry it
//! (`entities::ExperienceOrb`), as Horizon's game.rs runs them: `add_orb`,
//! `award_orbs` (spill.rs), `tick_experience` (homing, merging, one taken
//! every two ticks) and `ExperienceOrbRenderer` (game.rs: pulsing billboards
//! from the 4x4 icon sheet). Orbs come from mobs killed by the player,
//! animals bred and ores mined.
use crate::player::Player;
use horizon_core::geometry::Vec3;
use horizon_core::random::{LegacyRandom, RandomSource};
use horizon_motion_core::entities::{Experience, ExperienceOrb};

pub struct Xp {
    pub experience: Experience,
    pub orbs: Vec<ExperienceOrb>,
    /// `Player.takeXpDelay`
    delay: u32,
    /// `Player.enchantmentSeed` (`XpSeed`)
    pub seed: i32,
    next_id: u32,
    random: LegacyRandom,
    /// the orb sheet's pixels (ARGB), once read from the GUI pack
    sheet: Option<(usize, usize, Vec<u32>)>,
}

impl Xp {
    pub fn new(seed: i64) -> Self {
        Self { experience: Experience::default(), orbs: Vec::new(), delay: 0, seed: 0, next_id: 0, random: LegacyRandom::new(seed ^ 0x0E4B_2A7F), sheet: None }
    }
    /// `open_station`: a player without a seed gets one.
    pub fn new_seed(&mut self) {
        self.seed = self.random.next_int();
    }

    /// `new ExperienceOrb(level, pos, Vec3.ZERO, value)`: motion from the orb's random.
    pub fn add_orb(&mut self, at: [f64; 3], value: u32) {
        let r = &mut self.random;
        let _yaw = r.next_float();
        let p = Vec3::new(at[0], at[1], at[2]);
        self.next_id += 1;
        let velocity = Vec3::new((r.next_double() * 0.2 - 0.1) * 2.0, r.next_double() * 0.2 * 2.0, (r.next_double() * 0.2 - 0.1) * 2.0);
        self.orbs.push(ExperienceOrb { id: self.next_id, position: p, previous: p, velocity, value, age: 0, on_ground: false, count: 1, ticks: 0, health: 5 });
    }

    /// `ExperienceOrb.award`: `amount` split into orbs of vanilla's sizes.
    pub fn award(&mut self, at: [f64; 3], mut amount: u32) {
        while amount > 0 {
            let v = ExperienceOrb::split(amount);
            amount -= v;
            self.add_orb(at, v);
        }
    }

    /// `tick_experience`: the orbs' tick (towards the player within 8
    /// blocks), merging, and one taken every 2 ticks by the player's box
    /// grown by (1, 0.5, 1).
    pub fn tick(&mut self, player: &Player, facts: &horizon_motion_core::blocks::BlockFacts) {
        if self.delay > 0 {
            self.delay -= 1;
        }
        let m = &player.motion;
        // a spectator draws no orbs (`ExperienceOrb.followingPlayer`'s isSpectator)
        let alive = !m.health.dead_or_dying() && !m.spectator;
        let feet = [m.position.x, m.position.y, m.position.z];
        let target = [feet[0], feet[1] + f64::from(m.dimensions.eye_height) / 2.0, feet[2]];
        let mut orbs = std::mem::take(&mut self.orbs);
        let random = &mut self.random;
        let mut next_float = || random.next_float();
        orbs.retain_mut(|o| {
            let d = (feet[0] - o.position.x).powi(2) + (feet[1] - o.position.y).powi(2) + (feet[2] - o.position.z).powi(2);
            let follow = (alive && d < 64.0).then_some(target);
            o.tick(&player.world, facts, player.collisions(), follow, true, &mut next_float)
        });
        horizon_motion_core::entities::merge_orbs(&mut orbs);
        let w = f64::from(m.dimensions.width) / 2.0;
        let (min, max) = ([feet[0] - w - 1.0, feet[1] - 0.5, feet[2] - w - 1.0], [feet[0] + w + 1.0, feet[1] + f64::from(m.dimensions.height) + 0.5, feet[2] + w + 1.0]);
        let mut gained = 0;
        if alive {
            let delay = &mut self.delay;
            orbs.retain_mut(|o| {
                let touching = o.position.x + 0.25 > min[0] && o.position.x - 0.25 < max[0] && o.position.y + 0.5 > min[1] && o.position.y < max[1] && o.position.z + 0.25 > min[2] && o.position.z - 0.25 < max[2];
                if touching && *delay == 0 {
                    *delay = 2;
                    gained += o.value;
                    o.count -= 1;
                    return o.count > 0;
                }
                true
            });
        }
        // the land let go takes its orbs with it
        orbs.retain(|o| player.world.loaded(o.position.x.floor() as i32, o.position.z.floor() as i32));
        self.orbs = orbs;
        if gained > 0 {
            self.experience.give(gained as i32);
        }
    }

    /// A draw of `nextInt(n)` (Unbreaking's).
    pub fn roll(&mut self, n: i32) -> i32 {
        self.random.next_int_bound(n).unwrap_or(0)
    }

    /// `Player.giveExperienceLevels(-n)` (the enchanting table, the anvil).
    pub fn take_levels(&mut self, n: i32) {
        let e = &mut self.experience;
        e.level = (e.level - n).max(0);
        if e.level == 0 {
            e.progress = 0.0;
            e.total = 0;
        }
    }

    /// `ExperienceOrbRenderer`: each orb's icon facing the camera, pulsing
    /// between green and yellow.
    pub fn draw(&mut self, r: &mut crate::raster::Raster, cam: &crate::raster::Camera, gui: &mut crate::gui::Gui, partial: f32) {
        if self.orbs.is_empty() {
            return;
        }
        if self.sheet.is_none() {
            self.sheet = gui.sprite_pixels("entity/experience/experience_orb");
        }
        let Some((sw, sh, px)) = self.sheet.as_ref() else { return };
        let (iw, ih) = (sw / 4, sh / 4);
        let mut icon = vec![0u32; iw * ih];
        for o in &self.orbs {
            let i = o.icon() as usize;
            let (ox, oy) = ((i % 4) * iw, (i / 4) * ih);
            let t = (o.age as f32 + partial) / 2.0;
            let red = ((t.sin() + 1.0) * 0.5 * 255.0) as u32;
            let blue = (((t + 4.188_79).sin() + 1.0) * 0.1 * 255.0) as u32;
            for y in 0..ih {
                for x in 0..iw {
                    let c = px[(oy + y) * sw + ox + x];
                    // the sheet's grey tinted (red, 255, blue)
                    let (cr, cg, cb) = (c >> 16 & 255, c >> 8 & 255, c & 255);
                    icon[y * iw + x] = (c & 0xFF00_0000) | (cr * red / 255) << 16 | (cg) << 8 | (cb * blue / 255);
                }
            }
            let p = o.previous.lerp(o.position, f64::from(partial));
            r.billboard(cam, [p.x, p.y + 0.1 + 0.15, p.z], 0.3, &icon, iw, ih);
        }
    }

    /// DropExperienceBlock / RedStoneOreBlock / SculkBlock: what breaking
    /// `name` drops (without Silk Touch).
    pub fn block_experience(&mut self, name: &str) -> u32 {
        let (min, max) = match name.trim_start_matches("minecraft:") {
            "coal_ore" | "deepslate_coal_ore" => (0, 2),
            "nether_gold_ore" => (0, 1),
            "lapis_ore" | "deepslate_lapis_ore" | "nether_quartz_ore" => (2, 5),
            "diamond_ore" | "deepslate_diamond_ore" | "emerald_ore" | "deepslate_emerald_ore" => (3, 7),
            "redstone_ore" | "deepslate_redstone_ore" => (1, 5),
            "sculk" => (1, 1),
            "sculk_catalyst" | "sculk_sensor" | "calibrated_sculk_sensor" | "sculk_shrieker" => (5, 5),
            "spawner" => {
                let r = &mut self.random;
                let a = r.next_int_bound(15).unwrap_or(0);
                return (15 + a + r.next_int_bound(15).unwrap_or(0)) as u32;
            }
            _ => (0, 0),
        };
        if max == 0 {
            return 0;
        }
        (min + self.random.next_int_bound(max - min + 1).unwrap_or(0)) as u32
    }
}
