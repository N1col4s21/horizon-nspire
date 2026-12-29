//! Paintings (horizon-client game/paintings.rs): `HangingEntityItem.useOn`
//! with `Painting.create`'s choice (the largest placeable variants that fit,
//! one at random), `HangingEntity.survives` every 100 ticks, broken by a hit
//! (the item drops but in creative), saved with the dimension, drawn as
//! `PaintingRenderer` (the variant in front, the back texture behind and on
//! the edges) with the entity textures (`painting/<asset>`).
//!
//! The variants come from `nspire-paintings.json` (data.sh: id, asset,
//! width, height of `data/minecraft/painting_variant`, `#placeable` in order):
//! the calculator can't list a folder of `.tns` files.
use crate::player::Player;
use horizon_motion_core::entities::Painting;
use horizon_motion_core::mesher::Vertex;
use std::path::Path;
use std::sync::Arc;

pub const FILE: &str = "paintings.tns";
pub const VARIANTS: &str = "nspire-paintings.json";

#[derive(Clone)]
pub struct Variant {
    pub id: Arc<str>,
    pub asset: String,
    pub width: i32,
    pub height: i32,
}

#[derive(Default)]
pub struct Paintings {
    pub list: Vec<Painting>,
    variants: Vec<Variant>,
    placeable: Vec<Arc<str>>,
    next: u32,
}

fn overlaps(a: ([f64; 3], [f64; 3]), b: ([f64; 3], [f64; 3])) -> bool {
    (0..3).all(|i| a.0[i] < b.1[i] && b.0[i] < a.1[i])
}

impl Paintings {
    pub fn load(root: &Path) -> Self {
        let mut p = Self::default();
        let Ok(bytes) = horizon_core::nspire_fs::read(&root.join(VARIANTS)) else { return p };
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) else { return p };
        for e in v["variants"].as_array().into_iter().flatten() {
            p.variants.push(Variant {
                id: Arc::from(e["id"].as_str().unwrap_or("")),
                asset: e["asset"].as_str().unwrap_or("").to_string(),
                width: e["width"].as_i64().unwrap_or(1) as i32,
                height: e["height"].as_i64().unwrap_or(1) as i32,
            });
        }
        p.placeable = v["placeable"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(Arc::from)).collect();
        p
    }

    fn get(&self, id: &str) -> Option<&Variant> {
        self.variants.iter().find(|v| &*v.id == id)
    }

    /// `HangingEntity.survives`: nothing solid in its box, solid blocks
    /// behind all of it, no other painting overlapping it. `solid` says
    /// whether a block state is a full solid block (`legacy_solid`), `clear`
    /// whether a state lets the painting's box through.
    fn survives(&self, p: &Painting, player: &Player, solid: &dyn Fn(u32) -> bool, clear: &dyn Fn(u32) -> bool) -> bool {
        let (lo, hi) = p.bounds();
        let e = 1.0e-7;
        for x in (lo[0] + e).floor() as i32..=(hi[0] - e).floor() as i32 {
            for y in (lo[1] + e).floor() as i32..=(hi[1] - e).floor() as i32 {
                for z in (lo[2] + e).floor() as i32..=(hi[2] - e).floor() as i32 {
                    if !clear(player.world.block(x, y, z).0) {
                        return false;
                    }
                }
            }
        }
        // calculateSupportBox: half a block into the wall, deflated
        let s = p.step().map(f64::from);
        let (slo, shi): ([f64; 3], [f64; 3]) = (std::array::from_fn(|i| lo[i] - s[i] * 0.5 + e), std::array::from_fn(|i| hi[i] - s[i] * 0.5 - e));
        for x in slo[0].floor() as i32..=shi[0].floor() as i32 {
            for y in slo[1].floor() as i32..=shi[1].floor() as i32 {
                for z in slo[2].floor() as i32..=shi[2].floor() as i32 {
                    if !solid(player.world.block(x, y, z).0) {
                        return false;
                    }
                }
            }
        }
        !self.list.iter().any(|o| o.id != p.id && overlaps(o.bounds(), (lo, hi)))
    }

    /// `HangingEntityItem.useOn` on `block`'s `face` (horizontal only).
    pub fn place(&mut self, block: [i32; 3], face: [i32; 3], player: &mut Player, solid: &dyn Fn(u32) -> bool, clear: &dyn Fn(u32) -> bool) -> bool {
        if face[1] != 0 || self.variants.is_empty() {
            return false;
        }
        let facing = match face {
            [0, 0, 1] => 0,
            [-1, 0, 0] => 1,
            [0, 0, -1] => 2,
            _ => 3,
        };
        self.next += 1;
        let mut candidate = Painting { id: self.next, pos: [block[0] + face[0], block[1], block[2] + face[2]], facing, variant: Arc::from(""), width: 1, height: 1, check_interval: 0 };
        let mut fitting: Vec<Variant> = Vec::new();
        for id in &self.placeable {
            let Some(v) = self.get(id) else { continue };
            (candidate.width, candidate.height) = (v.width, v.height);
            if self.survives(&candidate, player, solid, clear) {
                fitting.push(v.clone());
            }
        }
        let Some(largest) = fitting.iter().map(|v| v.width * v.height).max() else { return false };
        fitting.retain(|v| v.width * v.height >= largest);
        use horizon_core::random::RandomSource;
        let pick = player.world.random.next_int_bound(fitting.len() as i32).unwrap_or(0) as usize;
        let v = &fitting[pick];
        (candidate.variant, candidate.width, candidate.height) = (v.id.clone(), v.width, v.height);
        self.list.push(candidate);
        true
    }

    /// The painting under the crosshair within `reach`, and how far.
    pub fn picked(&self, eye: [f64; 3], dir: [f64; 3], reach: f64) -> Option<(usize, f64)> {
        let mut best: Option<(usize, f64)> = None;
        for (i, p) in self.list.iter().enumerate() {
            let (lo, hi) = p.bounds();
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

    /// `Painting.dropItem`'s place: the middle, 0.15 out from the wall.
    pub fn remove(&mut self, i: usize) -> [f64; 3] {
        let p = self.list.remove(i);
        let (lo, hi) = p.bounds();
        let s = p.step().map(f64::from);
        [(lo[0] + hi[0]) / 2.0 + s[0] * 0.15, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0 + s[2] * 0.15]
    }

    /// `BlockAttachedEntity.tick`: every 100 ticks a painting whose wall went
    /// falls off; where they dropped.
    pub fn tick(&mut self, player: &Player, solid: &dyn Fn(u32) -> bool, clear: &dyn Fn(u32) -> bool) -> Vec<[f64; 3]> {
        let mut dropped = Vec::new();
        let mut i = 0;
        while i < self.list.len() {
            let p = &mut self.list[i];
            if !player.world.loaded(p.pos[0], p.pos[2]) {
                i += 1;
                continue;
            }
            p.check_interval += 1;
            if p.check_interval >= 100 {
                p.check_interval = 0;
                let p = p.clone();
                if !self.survives(&p, player, solid, clear) {
                    dropped.push(self.remove(i));
                    continue;
                }
            }
            i += 1;
        }
        dropped
    }

    /// `PaintingRenderer`'s quads, camera-relative, into `out` for each
    /// painting in view; `rect` the entity texture rectangles.
    pub fn draw(&self, r: &mut crate::raster::Raster, cam: &crate::raster::Camera, player: &Player, textures: &mut crate::mobs::MobTextures, out: &mut Vec<Vertex>) {
        let camera = glam::DVec3::new(f64::from(cam.x) / 256.0, f64::from(cam.y) / 256.0, f64::from(cam.z) / 256.0);
        let view = f64::from(r.view);
        let Some(back) = textures.rect("painting/back") else { return };
        for p in &self.list {
            let (lo, hi) = p.bounds();
            let centre = glam::DVec3::new((lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0);
            let radius = f64::from(p.width.max(p.height)) * 0.75;
            if centre.distance_squared(camera) > view * view || !r.sphere_in_view(cam, centre.to_array(), radius) {
                continue;
            }
            let Some(v) = self.get(&p.variant) else { continue };
            let Some(front) = textures.rect(&format!("painting/{}", v.asset)) else { continue };
            out.clear();
            let c = centre - camera;
            let s = p.step().map(f64::from);
            let l = p.left().map(f64::from);
            let out_dir = glam::DVec3::new(s[0], 0.0, s[2]);
            let right = glam::DVec3::new(l[0], 0.0, l[2]);
            let up = glam::DVec3::Y;
            let (hw, hh, d) = (f64::from(p.width) / 2.0, f64::from(p.height) / 2.0, 1.0 / 32.0);
            let light = player.world.light(p.pos[0], p.pos[1], p.pos[2]);
            let packed = (u32::from(light >> 4) * 16) | ((u32::from(light & 15) * 16) << 8);
            let mut quad = |corners: [glam::DVec3; 4], uv: [[f32; 2]; 4], shade: f32| {
                let k = (255.0 * shade) as u32;
                let color = 0xFF00_0000 | k << 16 | k << 8 | k;
                for (p, uv) in corners.iter().zip(uv) {
                    out.push(Vertex { normal: [0; 4], pos: p.as_vec3().to_array(), uv, layer: 0, color, light: packed, glint_uv: [0.0, 0.0] });
                }
            };
            let full = |r: [f32; 4]| [[r[0], r[3]], [r[2], r[3]], [r[2], r[1]], [r[0], r[1]]];
            let f = c + out_dir * d;
            quad([f - right * hw - up * hh, f + right * hw - up * hh, f + right * hw + up * hh, f - right * hw + up * hh], full(front), 1.0);
            let b = c - out_dir * d;
            quad([b + right * hw - up * hh, b - right * hw - up * hh, b - right * hw + up * hh, b + right * hw + up * hh], full(back), 0.8);
            let strip = [[back[0], back[1] + (back[3] - back[1]) / 16.0], [back[2], back[1] + (back[3] - back[1]) / 16.0], [back[2], back[1]], [back[0], back[1]]];
            let (t, bt) = (up * hh, -up * hh);
            quad([b + t + right * hw, b + t - right * hw, f + t - right * hw, f + t + right * hw], strip, 1.0);
            quad([f + bt + right * hw, f + bt - right * hw, b + bt - right * hw, b + bt + right * hw], strip, 0.5);
            quad([b - right * hw - up * hh, f - right * hw - up * hh, f - right * hw + up * hh, b - right * hw + up * hh], strip, 0.6);
            quad([f + right * hw - up * hh, b + right * hw - up * hh, b + right * hw + up * hh, f + right * hw + up * hh], strip, 0.6);
            let mut ids = Vec::new();
            crate::mobs::texture_ids(out, &mut ids);
            textures.load(&ids);
            r.mob_quads(cam, out, textures, false);
        }
    }

    /// The paintings of a dimension: a line each, `x y z facing variant`.
    pub fn save(&self, path: &Path) {
        let text: String = self.list.iter().map(|p| format!("{} {} {} {} {}\n", p.pos[0], p.pos[1], p.pos[2], p.facing, p.variant)).collect();
        let _ = std::fs::write(path, text);
    }

    pub fn load_saved(&mut self, path: &Path) {
        let Ok(text) = std::fs::read_to_string(path) else { return };
        for line in text.lines() {
            let f: Vec<&str> = line.split(' ').collect();
            if f.len() < 5 {
                continue;
            }
            let n = |i: usize| f[i].parse::<i32>().unwrap_or(0);
            let Some(v) = self.get(f[4]).cloned() else { continue };
            self.next += 1;
            self.list.push(Painting { id: self.next, pos: [n(0), n(1), n(2)], facing: n(3) as u8 & 3, variant: v.id, width: v.width, height: v.height, check_interval: 0 });
        }
    }
}
