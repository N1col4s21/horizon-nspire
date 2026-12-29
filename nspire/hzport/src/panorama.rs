//! The title screen's panorama (horizon-client-render's gfx/panorama.rs,
//! vanilla's `CubeMap` + `PanoramaRenderer`) in software: the six
//! `title/background/panorama_N` images as a cube around the camera, 85°
//! vertical FOV, turning 2° a second, behind the menu's blur. The faces are
//! shrunk to 128x128 and blurred on the PC (`hzport-pc --panorama`), the
//! blur standing in for the GPU's menu blur pass.
use std::path::Path;

pub const PANORAMA_FILE: &str = "nspire-panorama.bin";
const SIZE: usize = 128;

pub struct Panorama {
    /// front, right, back, left, top, bottom (panorama_0..5), RGB565
    faces: Vec<u16>,
    /// `PanoramaRenderer`'s yaw, degrees
    pub yaw: f32,
}

impl Panorama {
    pub fn load(root: &Path) -> std::io::Result<Self> {
        let bytes = horizon_core::nspire_fs::read(&root.join(PANORAMA_FILE))?;
        if bytes.len() != 6 * SIZE * SIZE * 2 {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "panorama size"));
        }
        let faces = bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
        Ok(Self { faces, yaw: 0.0 })
    }

    /// `PanoramaRenderer.render`'s spin: 2 degrees a second.
    pub fn turn(&mut self, seconds: f32) {
        self.yaw = (self.yaw - seconds * 2.0) % 360.0;
    }

    /// Draws the cube onto the 320x240 screen (rendered at 160x120, doubled
    /// as the world is).
    pub fn draw(&self, screen: &mut [u16]) {
        let mut low = vec![0u16; 320 * 120];
        self.render(&mut low);
        for y in 0..240 {
            for x in 0..320 {
                screen[y * 320 + x] = low[(y / 2) * 320 + x / 2];
            }
        }
    }

    /// The cube at 160x120 into the left half of the rows of `out` (320 wide).
    fn render(&self, out: &mut [u16]) {
        const W: i32 = 160;
        const H: i32 = 120;
        // camera basis, 1.14 fixed point; pitch 10 degrees as vanilla's render call
        let (sy, cy) = self.yaw.to_radians().sin_cos();
        let (sp, cp) = 10f32.to_radians().sin_cos();
        let f = |v: f32| (v * 16384.0) as i32;
        // forward, right, up in cube space (x right, y up, z forward)
        let fwd = [f(sy * cp), f(-sp), f(cy * cp)];
        let right = [f(cy), 0, f(-sy)];
        let up = [f(sy * sp), f(cp), f(cy * sp)];
        // tan(42.5°) over half the height, per pixel, 1.16
        let k = (42.5f32.to_radians().tan() / (H / 2) as f32 * 65536.0) as i64;
        for py in 0..H {
            let vy = -((py * 2 + 1 - H) as i64 * k / 2); // 1.16
            let row = &mut out[py as usize * 320..py as usize * 320 + W as usize];
            for (px, o) in (0..W).zip(row.iter_mut()) {
                let vx = (px * 2 + 1 - W) as i64 * k / 2;
                let d = |i: usize| (fwd[i] as i64 * 65536 + right[i] as i64 * vx + up[i] as i64 * vy) >> 16;
                let (x, y, z) = (d(0), d(1), d(2));
                let (ax, ay, az) = (x.abs(), y.abs(), z.abs());
                // the face, and its (right, down) coordinates over the major axis
                let (face, a, b, m) = if az >= ax && az >= ay {
                    if z > 0 { (0, x, -y, az) } else { (2, -x, -y, az) }
                } else if ax >= ay {
                    if x > 0 { (1, -z, -y, ax) } else { (3, z, -y, ax) }
                } else if y > 0 {
                    (4, x, z, ay)
                } else {
                    (5, x, -z, ay)
                };
                let m = m.max(1);
                let u = ((a * SIZE as i64 / 2) / m + SIZE as i64 / 2).clamp(0, SIZE as i64 - 1) as usize;
                let v = ((b * SIZE as i64 / 2) / m + SIZE as i64 / 2).clamp(0, SIZE as i64 - 1) as usize;
                *o = self.faces[face * SIZE * SIZE + v * SIZE + u];
            }
        }
    }
}

/// PC side: the six faces from Horizon's resources, 128x128, box-blurred.
pub fn make(root: &Path, out: &Path) -> Result<(), crate::scene::Error> {
    let mut bytes = Vec::with_capacity(6 * SIZE * SIZE * 2);
    for i in 0..6 {
        let path = root.join(format!("assets/minecraft/textures/gui/title/background/panorama_{i}.png"));
        let (w, h, rgba) = horizon_render_core::hud::decode(&path)?;
        let mut face = vec![[0f32; 3]; SIZE * SIZE];
        for y in 0..SIZE {
            for x in 0..SIZE {
                // box filter down to 128
                let (x0, x1) = (x * w as usize / SIZE, ((x + 1) * w as usize / SIZE).max(x * w as usize / SIZE + 1));
                let (y0, y1) = (y * h as usize / SIZE, ((y + 1) * h as usize / SIZE).max(y * h as usize / SIZE + 1));
                let mut c = [0f32; 3];
                for sy in y0..y1 {
                    for sx in x0..x1 {
                        let p = &rgba[(sy * w as usize + sx) * 4..];
                        for k in 0..3 {
                            c[k] += p[k] as f32;
                        }
                    }
                }
                let n = ((x1 - x0) * (y1 - y0)) as f32;
                face[y * SIZE + x] = c.map(|v| v / n);
            }
        }
        // the menu's blur: three box passes of radius 1
        for _ in 0..3 {
            let src = face.clone();
            for y in 0..SIZE {
                for x in 0..SIZE {
                    let mut c = [0f32; 3];
                    let mut n = 0.0;
                    for dy in -1i32..=1 {
                        for dx in -1i32..=1 {
                            let (sx, sy) = (x as i32 + dx, y as i32 + dy);
                            if (0..SIZE as i32).contains(&sx) && (0..SIZE as i32).contains(&sy) {
                                let p = src[sy as usize * SIZE + sx as usize];
                                for k in 0..3 {
                                    c[k] += p[k];
                                }
                                n += 1.0;
                            }
                        }
                    }
                    face[y * SIZE + x] = c.map(|v| v / n);
                }
            }
        }
        for c in face {
            let (r, g, b) = (c[0] as u16, c[1] as u16, c[2] as u16);
            bytes.extend(((r >> 3) << 11 | (g >> 2) << 5 | b >> 3).to_le_bytes());
        }
    }
    std::fs::write(out, bytes)?;
    Ok(())
}
