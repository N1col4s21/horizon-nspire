//! Cushions (horizon-client game/cushions.rs, cushion.rs): not blocks but
//! entities on a block's top face (`BlockAttachedEntity`). `CushionItem.useOn`
//! puts one at the click's height, `Cushion.interact` seats the player (sneak
//! gets up), a hit breaks it and drops its colour (but in creative), and
//! every 100 ticks one without support or in a solid block or fire breaks.
//! `CushionRenderer`: the `cushion` model, turned to the nearest direction,
//! its colour's texture. Saved with the dimension (`cushions.tns`).
//!
//! The placement checks are cushion.rs's on the port's block facts: support
//! = a block under the cushion's bottom (not air, not a fluid), no room =
//! the cell it lies in is a full solid block.
use crate::player::Player;
use horizon_core::geometry::Vec3;
use horizon_motion_core::entities::Cushion;
use horizon_motion_core::mesher::Vertex;
use std::path::Path;

pub const FILE: &str = "cushions.tns";

/// `DyeColor`'s names, by ordinal.
pub const DYES: [&str; 16] = ["white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "light_gray", "cyan", "purple", "blue", "brown", "green", "red", "black"];

/// `Cushion.snapYaw`: to the nearest of the four directions.
pub fn snap_yaw(yaw: f32) -> f32 {
    (yaw / 90.0).round() * 90.0
}

/// The colour of a cushion item (`minecraft:<colour>_cushion`).
pub fn colour_of(item: &str) -> Option<u8> {
    let c = item.strip_prefix("minecraft:")?.strip_suffix("_cushion")?;
    DYES.iter().position(|d| *d == c).map(|i| i as u8)
}

#[derive(Default)]
pub struct Cushions {
    pub list: Vec<Cushion>,
    next: u32,
    /// the cushion the player sits on (its id)
    pub seated: Option<u32>,
}

impl Cushions {
    /// `Cushion.wouldSurviveAt` (cushion.rs `survives`): support under the
    /// bottom, and not buried in full solid blocks. `solid`: a full solid
    /// block; `ground`: anything a cushion can rest on (not air or fluid).
    fn survives(position: Vec3, player: &Player, solid: &dyn Fn(u32) -> bool, ground: &dyn Fn(u32) -> bool) -> bool {
        let under = (position.y - 0.015625).floor() as i32;
        let (x0, x1) = ((position.x - 0.5 + 1e-7).floor() as i32, (position.x + 0.5 - 1e-7).floor() as i32);
        let (z0, z1) = ((position.z - 0.5 + 1e-7).floor() as i32, (position.z + 0.5 - 1e-7).floor() as i32);
        let supported = (x0..=x1).any(|x| (z0..=z1).any(|z| ground(player.world.block(x, under, z).0)));
        let y = position.y.floor() as i32;
        let buried = (x0..=x1).all(|x| (z0..=z1).all(|z| solid(player.world.block(x, y, z).0)));
        supported && !buried
    }

    /// `CushionItem.useOn` on the top of `block` at the click's height `y`
    /// (`replaceable`: the clicked block is replaced, a cushion goes in it).
    pub fn place(&mut self, block: [i32; 3], y: f64, replaceable: bool, yaw: f32, colour: u8, player: &Player, solid: &dyn Fn(u32) -> bool, ground: &dyn Fn(u32) -> bool) -> bool {
        let at = if replaceable { block } else { [block[0], block[1] + 1, block[2]] };
        let y = if replaceable { f64::from(block[1]) } else { y };
        let position = Vec3::new(f64::from(at[0]) + 0.5, y, f64::from(at[2]) + 0.5);
        if !Self::survives(position, player, solid, ground) {
            return false;
        }
        // `Cushion.canBePlacedAt`: the bottom slab not inside a solid block
        if solid(player.world.block(at[0], position.y.floor() as i32, at[2]).0) {
            return false;
        }
        // no other cushion there (`getEntitiesOfClass(Cushion.class, aabb)`)
        let over = |c: &Cushion| (c.position.x - position.x).abs() < 1.0 && (c.position.z - position.z).abs() < 1.0 && (c.position.y - position.y).abs() < 0.25;
        if self.list.iter().any(over) {
            return false;
        }
        self.next += 1;
        self.list.push(Cushion { id: self.next, position, pos: [position.x.floor() as i32, position.y.floor() as i32, position.z.floor() as i32], yaw: snap_yaw(yaw), color: colour, check_interval: 0 });
        true
    }

    /// The cushion under the crosshair within `reach`, and how far.
    pub fn picked(&self, eye: [f64; 3], dir: [f64; 3], reach: f64) -> Option<(usize, f64)> {
        let mut best: Option<(usize, f64)> = None;
        for (i, c) in self.list.iter().enumerate() {
            let (lo, hi) = c.bounds();
            let (mut t0, mut t1) = (0.0f64, reach);
            let mut hit = true;
            for a in 0..3 {
                if dir[a].abs() < 1e-9 {
                    hit &= eye[a] >= lo[a] && eye[a] <= hi[a];
                    continue;
                }
                let (mut ta, mut tb) = ((lo[a] - eye[a]) / dir[a], (hi[a] - eye[a]) / dir[a]);
                if ta > tb {
                    std::mem::swap(&mut ta, &mut tb);
                }
                t0 = t0.max(ta);
                t1 = t1.min(tb);
            }
            if hit && t0 <= t1 && best.is_none_or(|b| t0 < b.1) {
                best = Some((i, t0));
            }
        }
        best
    }

    /// A cushion gone (broken): its item and where it drops; the player
    /// sitting on it is put on top (`dismountVehicle`).
    pub fn remove(&mut self, i: usize, player: &mut Player) -> (String, [f64; 3]) {
        let c = self.list.remove(i);
        if self.seated == Some(c.id) {
            self.seated = None;
            let at = c.dismount();
            player.motion.position = at;
            player.motion.velocity = Vec3::ZERO;
        }
        (c.item(), [c.position.x, c.position.y, c.position.z])
    }

    /// `Cushion.interact`: sit down (an empty cushion).
    pub fn sit(&mut self, i: usize) -> bool {
        let id = self.list[i].id;
        if self.seated == Some(id) {
            return false;
        }
        self.seated = Some(id);
        true
    }

    /// `Player.rideTick` on a cushion: held on the seat; `sneak` gets up
    /// (on top of it). Whether the player is (still) seated.
    pub fn ride(&mut self, player: &mut Player, sneak: bool) -> bool {
        let Some(c) = self.seated.and_then(|id| self.list.iter().find(|c| c.id == id)) else {
            self.seated = None;
            return false;
        };
        let m = &mut player.motion;
        m.velocity = Vec3::ZERO;
        m.fall_distance = 0.0;
        if sneak {
            m.position = c.dismount();
            self.seated = None;
            return false;
        }
        m.position = c.seat();
        true
    }

    /// `BlockAttachedEntity.tick`: every 100 ticks a cushion that lost its
    /// support (or lies in fire or a solid block) breaks: what drops where.
    pub fn tick(&mut self, player: &mut Player, solid: &dyn Fn(u32) -> bool, ground: &dyn Fn(u32) -> bool, fire: &dyn Fn(u32) -> bool) -> Vec<(String, [f64; 3])> {
        let mut dropped = Vec::new();
        let mut i = 0;
        while i < self.list.len() {
            let c = &mut self.list[i];
            if !player.world.loaded(c.pos[0], c.pos[2]) {
                i += 1;
                continue;
            }
            let previous = c.check_interval;
            c.check_interval += 1;
            if previous < 100 {
                i += 1;
                continue;
            }
            c.check_interval = 0;
            let p = c.position;
            let burning = fire(player.world.block(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32).0);
            if burning || !Self::survives(p, player, solid, ground) {
                dropped.push(self.remove(i, player));
                continue;
            }
            i += 1;
        }
        dropped
    }

    /// `CushionRenderer`: each in view, its model in its colour.
    pub fn draw(&self, model: &horizon_motion_core::mobs::Part, r: &mut crate::raster::Raster, cam: &crate::raster::Camera, player: &Player, textures: &mut crate::mobs::MobTextures, out: &mut Vec<Vertex>) {
        use horizon_motion_core::mobs::{anim::Poses, render};
        let camera = glam::DVec3::new(f64::from(cam.x) / 256.0, f64::from(cam.y) / 256.0, f64::from(cam.z) / 256.0);
        let view = f64::from(r.view);
        for c in &self.list {
            let p = glam::DVec3::new(c.position.x, c.position.y, c.position.z);
            if p.distance_squared(camera) > view * view || !r.sphere_in_view(cam, [p.x, p.y + 0.125, p.z], 0.8) {
                continue;
            }
            let Some(uv) = textures.rect(&format!("entity/cushion/{}_cushion", DYES[usize::from(c.color.min(15))])) else { continue };
            let base = glam::Mat4::from_translation((p - camera).as_vec3())
                * glam::Mat4::from_rotation_y((180.0 - snap_yaw(c.yaw)).to_radians())
                * glam::Mat4::from_rotation_x(std::f32::consts::PI)
                * glam::Mat4::from_translation(glam::Vec3::new(0.0, -0.25, 0.0));
            let l = player.world.light(p.x.floor() as i32, (p.y + 0.2125).floor() as i32, p.z.floor() as i32);
            let packed = (u32::from(l >> 4) * 16) | ((u32::from(l & 15) * 16) << 8);
            out.clear();
            render::draw(model, base, &Poses::new(model), uv, 0xFFFF_FFFF, packed, 0, out);
            let mut ids = Vec::new();
            crate::mobs::texture_ids(out, &mut ids);
            textures.load(&ids);
            r.mob_quads(cam, out, textures, false);
        }
    }

    /// A line each: `x y z yaw colour`.
    pub fn save(&self, path: &Path) {
        let text: String = self.list.iter().map(|c| format!("{} {} {} {} {}\n", c.position.x, c.position.y, c.position.z, c.yaw, c.color)).collect();
        let _ = std::fs::write(path, text);
    }

    pub fn load(&mut self, path: &Path) {
        let Ok(text) = std::fs::read_to_string(path) else { return };
        for line in text.lines() {
            let f: Vec<f64> = line.split(' ').filter_map(|v| v.parse().ok()).collect();
            if f.len() < 5 {
                continue;
            }
            self.next += 1;
            let position = Vec3::new(f[0], f[1], f[2]);
            self.list.push(Cushion { id: self.next, position, pos: [f[0].floor() as i32, f[1].floor() as i32, f[2].floor() as i32], yaw: f[3] as f32, color: (f[4] as u8).min(15), check_interval: 0 });
        }
    }
}
