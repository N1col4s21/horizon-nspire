//! A voxel raycaster in 16.16 fixed point (the calculator has no FPU).
//!
//! Every pixel of a low-resolution image walks the block grid along its ray
//! (Amanatides & Woo) until it meets a drawn block, which is coloured with
//! the block's top or side colour, shaded by face and faded into the sky
//! with distance. The image is then scaled up to the 320×240 screen.
use crate::blockinfo::{BlockInfo, WATER};
// (INVISIBLE blocks are class 0: the ray passes them)
use crate::world::World;

pub const FIX: i32 = 1 << 16;
const ANGLES: usize = 1024;

pub struct Camera {
    /// position, 16.16 block coordinates
    pub x: i32,
    pub y: i32,
    pub z: i32,
    /// 0..1024 = full turn
    pub yaw: i32,
    /// -256..256 = straight down..straight up
    pub pitch: i32,
}

pub struct Renderer {
    pub w: usize,
    pub h: usize,
    pub view: i32,
    sin: Vec<i32>,
    pixels: Vec<u16>,
    sky: Vec<u16>,
    fog: Vec<u8>,
}

#[inline(always)]
fn shade(c: u16, k: u32) -> u16 {
    // k: 0..=256
    let r = ((c >> 11) as u32 * k) >> 8;
    let g = (((c >> 5) & 63) as u32 * k) >> 8;
    let b = ((c & 31) as u32 * k) >> 8;
    ((r << 11) | (g << 5) | b) as u16
}

#[inline(always)]
fn blend(a: u16, b: u16, t: u32) -> u16 {
    // t: 0..=256, 0 = a
    let u = 256 - t;
    let r = (((a >> 11) as u32 * u) + ((b >> 11) as u32 * t)) >> 8;
    let g = ((((a >> 5) & 63) as u32 * u) + (((b >> 5) & 63) as u32 * t)) >> 8;
    let bl = (((a & 31) as u32 * u) + ((b & 31) as u32 * t)) >> 8;
    ((r << 11) | (g << 5) | bl) as u16
}

const fn rgb(r: u32, g: u32, b: u32) -> u16 {
    (((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3)) as u16
}

const WATER_COLOR: u16 = rgb(0x2B, 0x51, 0x9E);

impl Renderer {
    pub fn new(w: usize, h: usize, view: i32) -> Renderer {
        // the table is built once; floating point only here
        let sin = (0..ANGLES)
            .map(|i| ((i as f64) * std::f64::consts::TAU / ANGLES as f64).sin() * FIX as f64)
            .map(|v| v as i32)
            .collect();
        let horizon = rgb(0xB8, 0xD4, 0xFF);
        let zenith = rgb(0x6A, 0x9C, 0xF4);
        let sky = (0..h).map(|y| blend(zenith, horizon, (y * 256 / h) as u32)).collect();
        let fog = (0..=view as usize * 4)
            .map(|q| {
                let t = q as i32 * FIX / 4 / view.max(1); // 0..1 as 16.16
                let start = FIX * 6 / 10;
                if t <= start { 0 } else { (((t - start) as i64 * 256) / (FIX - start) as i64).min(256) as u8 }
            })
            .collect();
        Renderer { w, h, view, sin, pixels: vec![0; w * h], sky, fog }
    }
    /// sin of an angle in 1024ths of a turn, 16.16
    #[inline(always)]
    pub fn sin(&self, a: i32) -> i32 {
        self.sin[(a as usize) & (ANGLES - 1)]
    }
    #[inline(always)]
    pub fn cos(&self, a: i32) -> i32 {
        self.sin(a + ANGLES as i32 / 4)
    }

    pub fn render(&mut self, world: &World, info: &BlockInfo, cam: &Camera) {
        let (w, h) = (self.w as i32, self.h as i32);
        let (sy, cy) = (self.sin(cam.yaw), self.cos(cam.yaw));
        let (sp, cp) = (self.sin(cam.pitch), self.cos(cam.pitch));
        let mul = |a: i32, b: i32| ((a as i64 * b as i64) >> 16) as i32;
        // camera basis
        let fwd = [mul(sy, cp), sp, mul(cy, cp)];
        let right = [cy, 0, -sy];
        let up = [-mul(sy, sp), cp, -mul(cy, sp)];
        // ~70° horizontal field of view: tan(35°) ≈ 0.70
        let half_w = FIX * 70 / 100;
        let half_h = half_w * h / w;
        let max_t = self.view * FIX;
        for py in 0..h {
            let v = half_h - (2 * half_h as i64 * py as i64 / h as i64) as i32;
            let row = py as usize * self.w;
            let sky = self.sky[py as usize];
            for px in 0..w {
                let u = (2 * half_w as i64 * px as i64 / w as i64) as i32 - half_w;
                let d = [
                    fwd[0] + mul(right[0], u) + mul(up[0], v),
                    fwd[1] + mul(right[1], u) + mul(up[1], v),
                    fwd[2] + mul(right[2], u) + mul(up[2], v),
                ];
                self.pixels[row + px as usize] =
                    self.cast(world, info, cam, d, max_t).map_or(sky, |(c, t, under_water)| {
                        let q = ((t >> 14).max(0) as usize).min(self.fog.len() - 1);
                        let c = blend(c, sky, self.fog[q] as u32);
                        if under_water { blend(c, WATER_COLOR, 150) } else { c }
                    });
            }
        }
    }

    /// Colour, distance (16.16) and whether the ray crossed water.
    #[inline(always)]
    fn cast(&self, world: &World, info: &BlockInfo, cam: &Camera, d: [i32; 3], max_t: i32) -> Option<(u16, i32, bool)> {
        let pos = [cam.x, cam.y, cam.z];
        let mut cell = [pos[0] >> 16, pos[1] >> 16, pos[2] >> 16];
        let mut step = [0i32; 3];
        let mut t_max = [i32::MAX; 3];
        let mut t_delta = [i32::MAX; 3];
        for a in 0..3 {
            if d[a] > 0 {
                step[a] = 1;
                t_delta[a] = ((1i64 << 32) / d[a] as i64).min(i32::MAX as i64) as i32;
                let frac = FIX - (pos[a] & (FIX - 1));
                t_max[a] = ((frac as i64 * t_delta[a] as i64) >> 16).min(i32::MAX as i64) as i32;
            } else if d[a] < 0 {
                step[a] = -1;
                t_delta[a] = ((1i64 << 32) / -(d[a] as i64)).min(i32::MAX as i64) as i32;
                let frac = pos[a] & (FIX - 1);
                t_max[a] = ((frac as i64 * t_delta[a] as i64) >> 16).min(i32::MAX as i64) as i32;
            }
        }
        // Water is see-through: the ray goes on, and what it meets is tinted.
        let mut water_t = if world.class_at(cell[0], cell[1], cell[2]) == WATER { 0 } else { -1 };
        loop {
            // advance along the axis whose boundary is nearest
            let a = if t_max[0] < t_max[1] {
                if t_max[0] < t_max[2] { 0 } else { 2 }
            } else if t_max[1] < t_max[2] { 1 } else { 2 };
            let t = t_max[a];
            if t > max_t {
                return (water_t >= 0).then(|| (WATER_COLOR, water_t, false));
            }
            cell[a] += step[a];
            t_max[a] = t_max[a].saturating_add(t_delta[a]);
            let class = world.class_at(cell[0], cell[1], cell[2]);
            if class == 0 {
                continue;
            }
            if class == WATER {
                if water_t < 0 {
                    water_t = t;
                }
                continue;
            }
            let crossed_water = water_t >= 0;
            let bi = info.get(world.state_at(cell[0], cell[1], cell[2]));
            let c = match (a, step[1]) {
                (1, s) if s < 0 => shade(bi.top, 256),   // looking down onto a top face
                (1, _) => shade(bi.top, 128),            // a bottom face
                (0, _) => shade(bi.side, 210),
                _ => shade(bi.side, 170),
            };
            return Some((c, t, crossed_water));
        }
    }

    /// The image scaled to fill a `sw`×`sh` RGB565 screen.
    pub fn present(&self, screen: &mut [u16], sw: usize, sh: usize) {
        for y in 0..sh {
            let src = &self.pixels[(y * self.h / sh) * self.w..][..self.w];
            let dst = &mut screen[y * sw..][..sw];
            for (x, p) in dst.iter_mut().enumerate() {
                *p = src[x * self.w / sw];
            }
        }
    }
}

/// Fill `screen` with a progress bar (no font needed).
pub fn progress_screen(screen: &mut [u16], sw: usize, sh: usize, done: usize, total: usize) {
    let bg = rgb(0x20, 0x24, 0x30);
    screen.fill(bg);
    let (x0, x1, y0, y1) = (40, sw - 40, sh / 2 - 8, sh / 2 + 8);
    let fill = x0 + (x1 - x0) * done / total.max(1);
    for y in y0..y1 {
        for x in x0..x1 {
            screen[y * sw + x] = if x < fill { rgb(0x6C, 0xC0, 0x4A) } else { rgb(0x50, 0x55, 0x60) };
        }
    }
}
