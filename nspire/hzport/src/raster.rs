//! A software rasterizer for Horizon's terrain meshes, in place of the GPU
//! (the calculator has neither a GPU nor an FPU): integer camera transform,
//! near-plane clipping, back-face culling, half-space triangles with a
//! 16-bit depth buffer, affine texturing from Horizon's sprite layers with
//! the alpha test (cutout leaves, plants) and blended translucency (water),
//! Horizon's per-vertex colour and light, and distance fog.
use crate::atlas::Atlas;
use crate::scene::{OPAQUE, Scene, SectionMesh, V, layer_of};

pub const FIX: i32 = 1 << 16;
const ANGLES: usize = 1024;
/// Near plane, 1/256 block.
const NEAR: i32 = 40;
/// how a triangle meets the image: opaque or cut out, translucent, the crack overlay
const TRANSLUCENT: u8 = 1;
const CRUMBLING: u8 = 2;
/// Projected vertices beyond this many pixels off-centre are not drawn
/// (keeps the 28.4 edge products inside i32).
const GUARD: i32 = 1500 * 16;

/// floor(2^48 / n) for n below `RECIPROCALS` (0 for 0): the divisions the
/// rasterizer does most (a vertex's perspective, a triangle's area) become
/// a multiplication and a check or two, with the very same results (the
/// ARM9 has no divide instruction: a 64-bit division is hundreds of cycles
/// in software). Made once at start (`init`), 64 KB.
const RECIPROCALS: usize = 8192;
static RECIP: std::sync::OnceLock<Box<[u64]>> = std::sync::OnceLock::new();
/// The table, made now (call at program start, while the heap is in one piece).
pub fn init() {
    recip();
}
fn recip() -> &'static [u64] {
    RECIP.get_or_init(|| (0..RECIPROCALS as u64).map(|n| if n == 0 { 0 } else { (1u64 << 48) / n }).collect())
}
/// floor(`focal` * 2^32 / z) for z > 0, exactly as the division gives it.
#[inline(always)]
fn perspective(focal: i64, z: i32) -> i64 {
    let t = recip();
    if z > 0 && (z as usize) < t.len() && focal >= 0 && focal < 1 << 16 {
        let (n, zu) = ((focal as u64) << 32, z as u64);
        // from below by less than 2: floor(2^48/z) undershoots by under 1,
        // times focal / 2^16 (< 1), plus the floor
        let mut q = (focal as u64 * t[z as usize]) >> 16;
        while (q + 1) * zu <= n {
            q += 1;
        }
        q as i64
    } else {
        (focal << 32) / i64::from(z)
    }
}
/// floor(2^52 / area) for area > 0, exactly as the division gives it.
#[inline(always)]
fn area_reciprocal(area: i64) -> i64 {
    let t = recip();
    if area > 0 && (area as usize) < t.len() {
        let a = area as u64;
        let r = t[a as usize];
        // 2^52/a = 16 (r + rem/a): its floor 16 r + floor(16 rem / a) (rem < a: in 32 bits)
        let rem = ((1u64 << 48) - r * a) as u32;
        ((r << 4) + u64::from((rem << 4) / a as u32)) as i64
    } else {
        (1i64 << 52) / area
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Camera {
    /// position, 1/256 block
    pub x: i32,
    pub y: i32,
    pub z: i32,
    /// 1024 per turn
    pub yaw: i32,
    /// -250..=250
    pub pitch: i32,
    /// about the view direction, 1024 per turn
    pub roll: i32,
}

#[derive(Clone, Copy, Default)]
struct P {
    /// screen, 28.4
    x: i32,
    y: i32,
    /// camera depth, 1/256 block
    z: i32,
    /// attributes interpolated across the triangle
    u: i32,
    v: i32,
    r: i32,
    g: i32,
    b: i32,
}

pub struct Raster {
    pub w: usize,
    pub h: usize,
    /// view distance, blocks
    pub view: i32,
    pub color: Vec<u16>,
    depth: Vec<u16>,
    /// Smooth Lighting (off: each quad in one colour)
    pub smooth: bool,
    sin: Vec<i32>,
    sky: Vec<u16>,
    /// fog amount by distance in blocks, 0..=256
    fog: Vec<u16>,
    focal: i64,
    pub drawn_triangles: usize,
    /// sections in view the last frame, and how many of them cave culling left out
    pub sections: (usize, usize),
    /// pixels of the first-person hand drawn, since made (for checking)
    pub hand_pixels: usize,
    /// the atlas layers drawn since this was last cleared, a bit a layer
    /// (the animated ones among them get their frames: `atlas::Animations`)
    pub layers_drawn: Vec<u8>,
}

const fn rgb(r: u32, g: u32, b: u32) -> u16 {
    (((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3)) as u16
}

#[inline(always)]
fn blend(a: u16, b: u16, t: u32) -> u16 {
    let u = 256 - t;
    let r = (((a >> 11) as u32 * u) + ((b >> 11) as u32 * t)) >> 8;
    let g = ((((a >> 5) & 63) as u32 * u) + (((b >> 5) & 63) as u32 * t)) >> 8;
    let bl = (((a & 31) as u32 * u) + ((b & 31) as u32 * t)) >> 8;
    ((r << 11) | (g << 5) | bl) as u16
}

impl Raster {
    pub fn new(w: usize, h: usize, view: i32) -> Raster {
        let sin = (0..ANGLES)
            .map(|i| ((i as f64) * std::f64::consts::TAU / ANGLES as f64).sin() * FIX as f64)
            .map(|v| v as i32)
            .collect();
        // vanilla's clear sky at noon, towards the horizon
        let (top, horizon) = (rgb(0x78, 0xA7, 0xFF), rgb(0xC0, 0xD8, 0xFF));
        let sky = (0..h).map(|y| blend(top, horizon, (y * 256 / h) as u32)).collect();
        let fog = (0..=255)
            .map(|d: i32| {
                let start = view * 3 / 4;
                if d <= start { 0 } else { (((d - start) * 256) / (view - start).max(1)).min(256) as u16 }
            })
            .collect();
        // ~70 degrees across: tan(35) ~ 0.70
        let focal = (w as i64 * 16 * 100 / 2) / 70;
        Raster {
            w,
            h,
            view,
            color: vec![0; w * h],
            depth: vec![0; w * h],
            sin,
            sky,
            fog,
            focal,
            drawn_triangles: 0,
            smooth: true,
            sections: (0, 0),
            hand_pixels: 0,
            layers_drawn: vec![0; 512],
        }
    }
    pub fn sin(&self, a: i32) -> i32 {
        self.sin[(a as usize) & (ANGLES - 1)]
    }
    pub fn cos(&self, a: i32) -> i32 {
        self.sin(a + ANGLES as i32 / 4)
    }

    /// The camera's right, up and forward (16.16), turned by its roll about
    /// forward (the view bobbing's and the hurt tilt's `rotationZ`).
    fn basis(&self, cam: &Camera) -> [[i32; 3]; 3] {
        let (sy, cy) = (self.sin(cam.yaw), self.cos(cam.yaw));
        let (sp, cp) = (self.sin(cam.pitch), self.cos(cam.pitch));
        let mul = |a: i32, b: i32| ((a as i64 * b as i64) >> 16) as i32;
        let right = [-cy, 0, sy]; // (Minecraft is right-handed)
        let up = [-mul(sy, sp), cp, -mul(cy, sp)];
        let forward = [mul(sy, cp), sp, mul(cy, cp)];
        if cam.roll == 0 {
            return [right, up, forward];
        }
        let (sr, cr) = (self.sin(cam.roll), self.cos(cam.roll));
        let mix = |a: [i32; 3], ka: i32, b: [i32; 3], kb: i32| [0, 1, 2].map(|i| mul(a[i], ka) + mul(b[i], kb));
        [mix(right, cr, up, -sr), mix(right, sr, up, cr), forward]
    }

    /// The selected block's outline (`LevelRenderer.renderHitOutline`): the
    /// edges of its shape (`edges`, block space, from `block`) as dark lines
    /// over the presented 320x240 `screen`, behind the world where the world
    /// is nearer (vanilla's lines are depth-tested).
    pub fn outline(&self, cam: &Camera, block: [i32; 3], edges: &[[f64; 6]], screen: &mut [u16]) {
        self.segments(cam, block.map(f64::from), edges, screen, None);
    }
    /// Lines in the world in one RGB565 colour (the chunk borders).
    pub fn lines_coloured(&self, cam: &Camera, lines: &[[f64; 6]], screen: &mut [u16], colour: u16) {
        self.segments(cam, [0.0; 3], lines, screen, Some(colour));
    }
    /// No fog (Video Settings' Fog off): the world drawn to its end unfaded.
    pub fn clear_fog(&mut self) {
        self.fog.fill(0);
    }
    /// Lines in the world (`[x0, y0, z0, x1, y1, z1]`, world space), opaque
    /// black, depth tested: the fishing line.
    pub fn lines(&self, cam: &Camera, lines: &[[f64; 6]], screen: &mut [u16]) {
        self.segments(cam, [0.0; 3], lines, screen, Some(0));
    }
    /// `paint`: the lines' colour, or None for the outline's 40% black over the world.
    fn segments(&self, cam: &Camera, origin: [f64; 3], edges: &[[f64; 6]], screen: &mut [u16], paint: Option<u16>) {
        let basis = self.basis(cam);
        let point = |e: &[f64; 6], k: usize| {
            let d = [0, 1, 2].map(|i| ((origin[i] + e[k + i]) * 256.0) as i32 - [cam.x, cam.y, cam.z][i]);
            [dot(&basis[0], &d), dot(&basis[1], &d), dot(&basis[2], &d)]
        };
        let (cx, cyy) = (self.w as i64 * 8, self.h as i64 * 8);
        let project = |p: [i32; 3]| -> (i32, i32) {
            // 28.4 at the rasterizer's size, then scaled to the 320x240
            // screen, whole pixels (doubled at 160x120: x 2 / 16)
            let sx = cx + p[0] as i64 * self.focal / p[2] as i64;
            let sy = cyy - p[1] as i64 * self.focal / p[2] as i64;
            ((sx * 320 / (16 * self.w as i64)) as i32, (sy * 240 / (16 * self.h as i64)) as i32)
        };
        for e in edges {
            let (mut p, mut q) = (point(e, 0), point(e, 3));
            if p[2] < NEAR && q[2] < NEAR {
                continue;
            }
            // clip the edge to the near plane
            if p[2] < NEAR || q[2] < NEAR {
                if p[2] < NEAR {
                    std::mem::swap(&mut p, &mut q);
                }
                let t = (NEAR - p[2]) as i64 * 65536 / (q[2] - p[2]) as i64;
                q = [0, 1, 2].map(|k| p[k] + ((q[k] - p[k]) as i64 * t >> 16) as i32);
                q[2] = NEAR;
            }            let ((x0, y0), (x1, y1)) = (project(p), project(q));
            // Bresenham, bounded; the depth along it as 1/z, linear on screen
            let (dx, dy) = ((x1 - x0).abs(), -(y1 - y0).abs());
            let (sx, sy) = (if x0 < x1 { 1 } else { -1 }, if y0 < y1 { 1 } else { -1 });
            let (mut x, mut y, mut err) = (x0, y0, dx + dy);
            let steps = dx.max(-dy).max(1) as i64;
            let (iz0, iz1) = ((1i64 << 30) / i64::from(p[2]), (1i64 << 30) / i64::from(q[2]));
            for _ in 0..2000 {
                // how far along (by the longer axis), and the world's depth there
                let k = i64::from((x - x0).abs().max((y - y0).abs()));
                let z = (1i64 << 30) / (iz0 + (iz1 - iz0) * k / steps).max(1);
                let (wx, wy) = (x * self.w as i32 / 320, y * self.h as i32 / 240);
                let hidden = wx >= 0
                    && wy >= 0
                    && (wx as usize) < self.w
                    && (wy as usize) < self.h
                    && i64::from(self.depth[wy as usize * self.w + wx as usize]) + 4 + z / 64 < z;
                if !hidden && (0..320).contains(&x) && (0..240).contains(&y) {
                    let px = &mut screen[y as usize * 320 + x as usize];
                    if let Some(c) = paint {
                        *px = c;
                    } else {
                    // 40% black over the world, as vanilla's outline
                    let c = *px as u32;
                    let dim = |v: u32, bits: u32| (v * 6 / 10) & ((1 << bits) - 1);
                    *px = ((dim(c >> 11, 5) << 11) | (dim(c >> 5 & 63, 6) << 5) | dim(c & 31, 5)) as u16;
                    }
                }
                if x == x1 && y == y1 {
                    break;
                }
                let e2 = 2 * err;
                if e2 >= dy {
                    err += dy;
                    x += sx;
                }
                if e2 <= dx {
                    err += dx;
                    y += sy;
                }
            }
        }
    }

    #[optimize(speed)]
    /// Whether a sphere (centre and radius in blocks) can be in view: in front
    /// of the near plane and inside the frustum's sides (the section test's
    /// 0.7 of the depth wide and 0.525 high).
    pub fn sphere_in_view(&self, cam: &Camera, centre: [f64; 3], radius: f64) -> bool {
        let basis = self.basis(cam);
        let c = [(centre[0] * 256.0) as i32 - cam.x, (centre[1] * 256.0) as i32 - cam.y, (centre[2] * 256.0) as i32 - cam.z];
        let (x, y, z) = (dot(&basis[0], &c) as i64, dot(&basis[1], &c) as i64, dot(&basis[2], &c) as i64);
        let r = (radius * 256.0) as i64;
        z > -r && 10 * x.abs() <= 7 * z + 13 * r && 40 * y.abs() <= 21 * z + 46 * r
    }

    /// A foggy dimension's look (the Nether): the whole sky its fog colour
    /// (0xRRGGBB), and `FogRenderer`'s thick fog for a foggy place, from
    /// 5% of the view distance on.
    pub fn set_foggy(&mut self, colour: u32) {
        let c = rgb(colour >> 16 & 255, colour >> 8 & 255, colour & 255);
        self.sky.iter_mut().for_each(|s| *s = c);
        let view = self.view;
        // (vanilla's half of the render distance: the port's is a few
        // dozen blocks, so the fog ends at the view's edge instead)
        let (start, end) = (view * 5 / 100, view.max(view * 5 / 100 + 1));
        self.fog = (0..=255).map(|d: i32| if d <= start { 0 } else { (((d - start) * 256) / (end - start).max(1)).min(256) as u16 }).collect();
    }

    /// The sky and an empty depth buffer (tests drawing without a world).
    pub fn clear(&mut self) {
        for y in 0..self.h {
            let s = self.sky[y];
            self.color[y * self.w..(y + 1) * self.w].fill(s);
        }
        self.depth.fill(u16::MAX);
        self.drawn_triangles = 0;
    }

    pub fn render(&mut self, scene: &Scene, cam: &Camera) {
        let mut job = self.begin(scene, cam);
        self.step(scene, &mut job, &mut || true);
    }

    /// A frame begun (frame generation draws it over several shown frames):
    /// the sky and an empty depth buffer, the sections in view in order.
    pub fn begin(&mut self, scene: &Scene, cam: &Camera) -> RenderJob {
        for y in 0..self.h {
            let s = self.sky[y];
            self.color[y * self.w..(y + 1) * self.w].fill(s);
        }
        self.depth.fill(u16::MAX);
        self.drawn_triangles = 0;
        self.sections = (0, 0);
        let basis = self.basis(cam);
        let reach = (self.view + 16) * 256;
        // the sections in view, and how far
        let mut shown: Vec<(i32, usize)> = Vec::with_capacity(scene.meshes.len());
        {
            for (k, mesh) in scene.meshes.iter().enumerate() {
                // skip sections behind the camera or past the view distance
                let c = [
                    mesh.origin[0] * 256 + 8 * 256 - cam.x,
                    mesh.origin[1] * 256 + 8 * 256 - cam.y,
                    mesh.origin[2] * 256 + 8 * 256 - cam.z,
                ];
                let depth = dot(&basis[2], &c);
                if depth < -14 * 256 || c.iter().any(|v| v.abs() > reach) {
                    continue;
                }
                // outside the view: the section's bounding sphere (radius
                // 8·√3 blocks) against the frustum's sides; half the view is
                // 0.7 of the depth wide (`focal`) and 0.525 high
                const R: i64 = 3548;
                let (x, y, z) = (dot(&basis[0], &c) as i64, dot(&basis[1], &c) as i64, depth as i64);
                if 10 * x.abs() > 7 * z + 13 * R || 40 * y.abs() > 21 * z + 46 * R {
                    continue;
                }
                // cave culling: a section the camera can't see into
                self.sections.0 += 1;
                if !scene.occlusion.contains(crate::scene::section_key(mesh.origin)) {
                    self.sections.1 += 1;
                    continue;
                }
                shown.push((depth, k));
            }
        }
        // solid nearest first: what lies behind fails the depth test before
        // any texel is read; the translucent pass keeps the meshes' order
        let mut near = shown.clone();
        near.sort_by_key(|&(d, _)| d);
        RenderJob { cam: *cam, basis, shown, near, solid: 0, translucent: 0, meshes: scene.meshes.len() }
    }

    /// More of a begun frame, a section at a time while `more()` says so;
    /// whether the frame is done. The same pixels as `render`.
    pub fn step(&mut self, scene: &Scene, job: &mut RenderJob, more: &mut dyn FnMut() -> bool) -> bool {
        let (cam, basis) = (job.cam, job.basis);
        while job.solid < job.near.len() {
            let k = job.near[job.solid].1;
            job.solid += 1;
            if let Some(mesh) = scene.meshes.get(k) {
                self.solid(&scene.atlas, mesh, &cam, &basis);
            }
            if !more() {
                return job.solid >= job.near.len() && job.shown.is_empty();
            }
        }
        while job.translucent < job.shown.len() {
            let k = job.shown[job.translucent].1;
            job.translucent += 1;
            if let Some(mesh) = scene.meshes.get(k) {
                self.quads(&scene.atlas, mesh, &mesh.translucent, &cam, &basis, TRANSLUCENT);
            }
            if job.translucent < job.shown.len() && !more() {
                return false;
            }
        }
        true
    }

    /// A section's solid quads, the groups facing away from the camera left
    /// out (`SectionMesh::groups`: their faces would all be back faces).
    #[optimize(speed)]
    fn solid(&mut self, atlas: &Atlas, mesh: &SectionMesh, cam: &Camera, basis: &[[i32; 3]; 3]) {
        let quads = mesh.solid.len() / 4;
        let at = [cam.x, cam.y, cam.z];
        let mut start = 0;
        for (k, &end) in mesh.groups.iter().enumerate() {
            let end = (end as usize).clamp(start, quads);
            let shows = k == 0 || {
                let a = (k - 1) / 2;
                let (lo, hi) = (mesh.origin[a] * 256, (mesh.origin[a] + 16) * 256);
                // facing +a: seen only from above its plane (>= lo); -a: from below (<= hi)
                if (k - 1) % 2 == 1 { at[a] > lo } else { at[a] < hi }
            };
            if end > start && shows {
                self.quads(atlas, mesh, &mesh.solid[start * 4..end * 4], cam, basis, 0);
            }
            start = end;
        }
        if start < quads {
            self.quads(atlas, mesh, &mesh.solid[start * 4..], cam, basis, 0);
        }
    }

    #[optimize(speed)]
    fn quads(&mut self, atlas: &Atlas, mesh: &SectionMesh, quads: &[V], cam: &Camera, basis: &[[i32; 3]; 3], mode: u8) {
        let o = [mesh.origin[0] * 256 - cam.x, mesh.origin[1] * 256 - cam.y, mesh.origin[2] * 256 - cam.z];
        let far = self.view * 256;
        for quad in quads.chunks_exact(4) {
            let mut cs = [P::default(); 4];
            for (c, v) in cs.iter_mut().zip(quad) {
                let d = [o[0] + (v.p[0] as i32 >> 2), o[1] + (v.p[1] as i32 >> 2), o[2] + (v.p[2] as i32 >> 2)];
                *c = P {
                    x: dot(&basis[0], &d),
                    y: dot(&basis[1], &d),
                    z: dot(&basis[2], &d),
                    u: v.u as i32,
                    v: v.v as i32,
                    r: v.rgb[0] as i32,
                    g: v.rgb[1] as i32,
                    b: v.rgb[2] as i32,
                };
            }
            if cs.iter().all(|c| c.z < NEAR) || cs.iter().all(|c| c.z > far) {
                continue;
            }
            // clip against the near plane (camera space), then project
            let mut poly = [P::default(); 8];
            let mut n = 0;
            for i in 0..4 {
                let (a, b) = (cs[i], cs[(i + 1) % 4]);
                if a.z >= NEAR {
                    poly[n] = a;
                    n += 1;
                }
                if (a.z >= NEAR) != (b.z >= NEAR) {
                    let t = ((NEAR - a.z) as i64 * FIX as i64 / (b.z - a.z) as i64) as i32;
                    let lerp = |p: i32, q: i32| p + ((q - p) as i64 * t as i64 >> 16) as i32;
                    poly[n] = P {
                        x: lerp(a.x, b.x),
                        y: lerp(a.y, b.y),
                        z: NEAR,
                        u: lerp(a.u, b.u),
                        v: lerp(a.v, b.v),
                        r: lerp(a.r, b.r),
                        g: lerp(a.g, b.g),
                        b: lerp(a.b, b.b),
                    };
                    n += 1;
                }
            }
            let (cx, cy) = (self.w as i64 * 8, self.h as i64 * 8);
            let mut off = false;
            for p in &mut poly[..n] {
                // one division a vertex (the ARM9 has no divide instruction):
                // through the reciprocal table
                let k = perspective(self.focal, p.z);
                let sx = cx + ((p.x as i64 * k) >> 32);
                let sy = cy - ((p.y as i64 * k) >> 32);
                off |= (sx - cx).abs() > GUARD as i64 || (sy - cy).abs() > GUARD as i64;
                p.x = sx as i32;
                p.y = sy as i32;
            }
            if off {
                continue;
            }
            let layer = layer_of(quad);
            // one colour over the whole quad (a face lit evenly): the loop
            // without the colour's per-pixel steps (the same pixels)
            // Smooth Lighting off: the quad in its corners' average colour
            if !self.smooth {
                let avg = |f: fn(&P) -> i32| (cs.iter().map(f).sum::<i32>() + 2) / 4;
                let (ar, ag, ab) = (avg(|p| p.r), avg(|p| p.g), avg(|p| p.b));
                for p in &mut poly[..n] {
                    (p.r, p.g, p.b) = (ar, ag, ab);
                }
            }
            let flat = poly[1..n].iter().all(|p| p.r == poly[0].r && p.g == poly[0].g && p.b == poly[0].b);
            for i in 1..n - 1 {
                match (mode, flat) {
                    (0, true) => self.triangle::<0, true>(atlas, poly[0], poly[i], poly[i + 1], layer),
                    (0, false) => self.triangle::<0, false>(atlas, poly[0], poly[i], poly[i + 1], layer),
                    (TRANSLUCENT, true) => self.triangle::<TRANSLUCENT, true>(atlas, poly[0], poly[i], poly[i + 1], layer),
                    (TRANSLUCENT, false) => self.triangle::<TRANSLUCENT, false>(atlas, poly[0], poly[i], poly[i + 1], layer),
                    _ => self.triangle::<CRUMBLING, false>(atlas, poly[0], poly[i], poly[i + 1], layer),
                }
            }
        }
    }

    #[optimize(speed)]
    fn triangle<const MODE: u8, const FLAT: bool>(&mut self, atlas: &Atlas, a: P, b: P, c: P, layer: u16) {
        let mode = MODE;
        let area = (b.x - a.x) as i64 * (c.y - a.y) as i64 - (c.x - a.x) as i64 * (b.y - a.y) as i64;
        // Horizon's front faces are counter-clockwise (OpenGL's default), so
        // negative area on this y-down screen; the rest are back faces. Turn
        // the front ones round for the edge functions below.
        if area >= 0 {
            return;
        }
        let (b, c, area) = (c, b, -area);
        let (w, h) = (self.w as i32, self.h as i32);
        let minx = (a.x.min(b.x).min(c.x) >> 4).max(0);
        let maxx = ((a.x.max(b.x).max(c.x) + 15) >> 4).min(w - 1);
        let miny = (a.y.min(b.y).min(c.y) >> 4).max(0);
        let maxy = ((a.y.max(b.y).max(c.y) + 15) >> 4).min(h - 1);
        if minx > maxx || miny > maxy {
            return;
        }
        self.drawn_triangles += 1;
        // attribute gradients per pixel, 16.16: through one reciprocal of
        // the area instead of twelve 64-bit divisions (all software here)
        let inv = area_reciprocal(area);
        let grad = |fa: i32, fb: i32, fc: i32| -> (i32, i32) {
            let (d1, d2) = ((fb - fa) as i64, (fc - fa) as i64);
            let nx = d1 * (c.y - a.y) as i64 - d2 * (b.y - a.y) as i64;
            let ny = d2 * (b.x - a.x) as i64 - d1 * (c.x - a.x) as i64;
            // (n · 16 · FIX) / area = n · 2^20 / area = n · inv / 2^32
            let g = |n: i64| ((n as i128 * inv as i128) >> 32) as i32;
            (g(nx), g(ny))
        };
        let gz = grad(a.z, b.z, c.z);
        let gu = grad(a.u, b.u, c.u);
        let gv = grad(a.v, b.v, c.v);
        let gr = grad(a.r, b.r, c.r);
        let gg = grad(a.g, b.g, c.g);
        let gb = grad(a.b, b.b, c.b);
        // value at the first pixel centre, 16.16
        let x0 = minx * 16 + 8;
        let y0 = miny * 16 + 8;
        let start = |va: i32, g: (i32, i32)| -> i32 {
            ((va as i64) << 16) as i32
                + ((g.0 as i64 * (x0 - a.x) as i64 + g.1 as i64 * (y0 - a.y) as i64) >> 4) as i32
        };
        let (mut rz, mut ru, mut rv, mut rr, mut rg, mut rb) = (
            start(a.z, gz),
            start(a.u, gu),
            start(a.v, gv),
            start(a.r, gr),
            start(a.g, gg),
            start(a.b, gb),
        );
        // edge functions (28.4 products), interior >= 0 for positive area
        let edge = |p: &P, q: &P, x: i32, y: i32| (q.x - p.x) * (y - p.y) - (q.y - p.y) * (x - p.x);
        let (mut e0, mut e1, mut e2) = (edge(&a, &b, x0, y0), edge(&b, &c, x0, y0), edge(&c, &a, x0, y0));
        let (dx0, dx1, dx2) = (-(b.y - a.y) * 16, -(c.y - b.y) * 16, -(a.y - c.y) * 16);
        let (dy0, dy1, dy2) = ((b.x - a.x) * 16, (c.x - b.x) * 16, (a.x - c.x) * 16);
        let sprite = (layer & !OPAQUE) as usize;
        if sprite >= atlas.layers {
            return;
        }
        if let Some(b) = self.layers_drawn.get_mut(sprite >> 3) {
            *b |= 1 << (sprite & 7);
        }
        let cutout = layer & OPAQUE == 0;
        let tie = if cutout && mode != TRANSLUCENT { 2 } else { 0 };
        // the sprite's texels: 16 a side, or 8 (an 8x8 atlas)
        let (side, sh) = if atlas.size == 8 { (8usize, 3u32) } else { (16, 4) };
        let colors = &atlas.colors[sprite * side * side..(sprite + 1) * side * side];
        let mask = &atlas.mask[sprite * side * side / 8..(sprite + 1) * side * side / 8];
        // the UVs count 16 texels a sprite: the same place on an 8x8 one is
        // one bit further down
        let (ush, um) = (28 - sh, side as i32 - 1);
        // the buffers by pointer in the loop: every index is inside (x in
        // minx..=maxx < w, y in miny..=maxy < h; texels masked to the sprite;
        // the depth's top byte indexes the 256 fog steps)
        debug_assert!(self.fog.len() == 256 && self.depth.len() >= self.w * self.h && self.color.len() >= self.w * self.h);
        let (depth_p, color_p, fog_p) = (self.depth.as_mut_ptr(), self.color.as_mut_ptr(), self.fog.as_ptr());
        let (colors_p, mask_p) = (colors.as_ptr(), mask.as_ptr());
        // a flat triangle's colour (all three corners the same, the gradients 0)
        let (fr, fg, fb) = ((a.r).clamp(0, 255) as u32, (a.g).clamp(0, 255) as u32, (a.b).clamp(0, 255) as u32);
        for y in miny..=maxy {
            let (mut f0, mut f1, mut f2) = (e0, e1, e2);
            // a triangle covers one run of a row: step only the edges to it,
            // the attributes jump there (the same values, wrapping as the
            // per-pixel steps did), and the row ends where the run does
            let mut x = minx;
            while x <= maxx && (f0 | f1 | f2) < 0 {
                f0 += dx0;
                f1 += dx1;
                f2 += dx2;
                x += 1;
            }
            let k = x - minx;
            let jump = |r: i32, g: i32| r.wrapping_add(g.wrapping_mul(k));
            let (mut z, mut u, mut v, mut r, mut g, mut bl) =
                (jump(rz, gz.0), jump(ru, gu.0), jump(rv, gv.0), jump(rr, gr.0), jump(rg, gg.0), jump(rb, gb.0));
            let row = y as usize * self.w;
            let sky = self.sky[y as usize];
            for x in x..=maxx {
                if (f0 | f1 | f2) < 0 {
                    break;
                }
                // SAFETY: the indices are inside the buffers (see above)
                unsafe {
                    let i = row + x as usize;
                    let d = (z >> 16).clamp(0, 0xFFFE) as u16;
                    let here = *depth_p.add(i);
                    // the crack lies on the block's own faces: it passes at
                    // equal depth (vanilla's LEQUAL and polygon offset)
                    let front = if mode == CRUMBLING {
                        u32::from(d) <= u32::from(here) + 2 + u32::from(here >> 6)
                    } else {
                        // a cut-out texture lying on a solid face (a side
                        // flame is 0.01 pixel off its wall, less than a
                        // depth step) wins the tie, whichever is drawn first
                        u32::from(d) < u32::from(here) + tie
                    };
                    if front {
                        let tu = ((u >> ush) & um) as usize;
                        let tv = ((v >> ush) & um) as usize;
                        if !cutout || *mask_p.add((tv << sh >> 3) + (tu >> 3)) >> (tu & 7) & 1 != 0 {
                            let t = *colors_p.add((tv << sh) + tu) as u32;
                            if mode == CRUMBLING {
                                // RenderPipelines.CRUMBLING: dst * src + src * dst
                                let dst = *color_p.add(i) as u32;
                                let mul = |ds: u32, ts: u32, max: u32| (ds * ts * 2 / max).min(max);
                                let (r5, g6, b5) = (mul(dst >> 11, t >> 11, 31), mul(dst >> 5 & 63, t >> 5 & 63, 63), mul(dst & 31, t & 31, 31));
                                *color_p.add(i) = ((r5 << 11) | (g6 << 5) | b5) as u16;
                            } else {
                                let (kr, kg, kb) = if FLAT { (fr, fg, fb) } else { ((r >> 16).clamp(0, 255) as u32, (g >> 16).clamp(0, 255) as u32, (bl >> 16).clamp(0, 255) as u32) };
                                let cr = (((t >> 11) * kr) >> 8) & 31;
                                let cg = ((((t >> 5) & 63) * kg) >> 8) & 63;
                                let cb = (((t & 31) * kb) >> 8) & 31;
                                let mut out = ((cr << 11) | (cg << 5) | cb) as u16;
                                let fog = *fog_p.add((d >> 8) as usize);
                                if fog != 0 {
                                    out = blend(out, sky, fog as u32);
                                }
                                if mode == TRANSLUCENT {
                                    *color_p.add(i) = blend(*color_p.add(i), out, 160);
                                } else {
                                    *color_p.add(i) = out;
                                    *depth_p.add(i) = d;
                                }
                            }
                        }
                    }
                }
                f0 += dx0;
                f1 += dx1;
                f2 += dx2;
                z += gz.0;
                u += gu.0;
                v += gv.0;
                if !FLAT {
                    r += gr.0;
                    g += gg.0;
                    bl += gb.0;
                }
            }
            e0 += dy0;
            e1 += dy1;
            e2 += dy2;
            rz += gz.1;
            ru += gu.1;
            rv += gv.1;
            rr += gr.1;
            rg += gg.1;
            rb += gb.1;
        }
    }

    /// A square facing the camera, `size` blocks wide, centred at `at`
    /// (blocks): a dropped item's icon (`px`: `pw`x`ph` 0xAARRGGBB), behind
    /// the world where the world is nearer, fogged as it is.
    pub fn billboard(&mut self, cam: &Camera, at: [f64; 3], size: f64, px: &[u32], pw: usize, ph: usize) {
        let basis = self.basis(cam);
        let d = [(at[0] * 256.0) as i32 - cam.x, (at[1] * 256.0) as i32 - cam.y, (at[2] * 256.0) as i32 - cam.z];
        let (x, y, z) = (dot(&basis[0], &d), dot(&basis[1], &d), dot(&basis[2], &d));
        if z < NEAR * 2 || z > self.view * 256 || pw == 0 || ph == 0 {
            return;
        }
        // 28.4 screen centre and half size
        let (cx, cyy) = (self.w as i64 * 8, self.h as i64 * 8);
        let sx = cx + x as i64 * self.focal / z as i64;
        let sy = cyy - y as i64 * self.focal / z as i64;
        let half = ((size * 128.0) as i64 * self.focal / z as i64).max(8);
        let (x0, x1) = (((sx - half) >> 4).max(0), ((sx + half) >> 4).min(self.w as i64 - 1));
        let (y0, y1) = (((sy - half) >> 4).max(0), ((sy + half) >> 4).min(self.h as i64 - 1));
        let depth = z.clamp(0, 0xFFFE) as u16;
        let fog = self.fog[(depth >> 8) as usize] as u32;
        for py in y0..=y1 {
            let tv = ((((py << 4) + 8 - (sy - half)) * ph as i64) / (2 * half)).clamp(0, ph as i64 - 1) as usize;
            let sky = self.sky[py as usize];
            for pxl in x0..=x1 {
                let i = py as usize * self.w + pxl as usize;
                if depth >= self.depth[i] {
                    continue;
                }
                let tu = ((((pxl << 4) + 8 - (sx - half)) * pw as i64) / (2 * half)).clamp(0, pw as i64 - 1) as usize;
                let t = px[tv * pw + tu];
                if t >> 24 < 128 {
                    continue;
                }
                let mut out = rgb(t >> 16 & 255, t >> 8 & 255, t & 255);
                if fog != 0 {
                    out = blend(out, sky, fog);
                }
                self.color[i] = out;
                self.depth[i] = depth;
            }
        }
    }

    /// The crack on a block being broken (`LevelRenderer`'s destroy-stage
    /// pass): `mesh` holds the block's faces with the crack's decal UVs and
    /// the stage's layer, blended over the world as `CRUMBLING` blends.
    /// A hash of the image (tests: did a draw change anything).
    pub fn color_hash(&self) -> u64 {
        self.color.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &c| (h ^ u64::from(c)).wrapping_mul(0x100_0000_01b3))
    }

    /// A textured quad of an entity model in the world (`corners` in blocks:
    /// an arrow's), depth-tested and fogged into the image; `tex`
    /// 0xAARRGGBB (alpha under 128 not drawn), `st` its texels,
    /// `shade` 0..=255 a channel. Both sides drawn (the caller culls).
    #[allow(clippy::too_many_arguments)]
    pub fn model_quad(&mut self, cam: &Camera, corners: [[f64; 3]; 4], st: [[f32; 2]; 4], tex: &[u32], tw: usize, th: usize, shade: [u32; 3]) {
        let basis = self.basis(cam);
        let (cx, cy) = (self.w as i64 * 8, self.h as i64 * 8);
        let mut p = [[0i32; 5]; 4];
        for (i, c) in corners.iter().enumerate() {
            let d = [(c[0] * 256.0) as i32 - cam.x, (c[1] * 256.0) as i32 - cam.y, (c[2] * 256.0) as i32 - cam.z];
            let (x, y, z) = (dot(&basis[0], &d), dot(&basis[1], &d), dot(&basis[2], &d));
            if z < NEAR || z > self.view * 256 {
                return;
            }
            let k = (self.focal << 32) / z as i64;
            let (sx, sy) = (cx + ((x as i64 * k) >> 32), cy - ((y as i64 * k) >> 32));
            if (sx - cx).abs() > GUARD as i64 || (sy - cy).abs() > GUARD as i64 {
                return;
            }
            p[i] = [sx as i32, sy as i32, z, (st[i][0] * 256.0) as i32, (st[i][1] * 256.0) as i32];
        }
        self.tex_triangle(p[0], p[1], p[2], tex, tw, th, shade);
        self.tex_triangle(p[0], p[2], p[3], tex, tw, th, shade);
    }

    /// `model_quad`'s triangles: 28.4 screen x y, z, 8.8 texels s t.
    #[allow(clippy::too_many_arguments)]
    fn tex_triangle(&mut self, a: [i32; 5], b: [i32; 5], c: [i32; 5], tex: &[u32], tw: usize, th: usize, shade: [u32; 3]) {
        let area = (b[0] - a[0]) as i64 * (c[1] - a[1]) as i64 - (c[0] - a[0]) as i64 * (b[1] - a[1]) as i64;
        if area == 0 || tw == 0 || th == 0 {
            return;
        }
        // either winding: the edge functions below want positive area (a
        // negative one turned round)
        let (b, c, area) = if area < 0 { (c, b, -area) } else { (b, c, area) };
        let (w, h) = (self.w as i32, self.h as i32);
        let minx = (a[0].min(b[0]).min(c[0]) >> 4).max(0);
        let maxx = ((a[0].max(b[0]).max(c[0]) + 15) >> 4).min(w - 1);
        let miny = (a[1].min(b[1]).min(c[1]) >> 4).max(0);
        let maxy = ((a[1].max(b[1]).max(c[1]) + 15) >> 4).min(h - 1);
        if minx > maxx || miny > maxy {
            return;
        }
        let inv = area_reciprocal(area);
        let grad = |fa: i32, fb: i32, fc: i32| -> (i32, i32) {
            let (d1, d2) = ((fb - fa) as i64, (fc - fa) as i64);
            let nx = d1 * (c[1] - a[1]) as i64 - d2 * (b[1] - a[1]) as i64;
            let ny = d2 * (b[0] - a[0]) as i64 - d1 * (c[0] - a[0]) as i64;
            let g = |n: i64| ((n as i128 * inv as i128) >> 32) as i32;
            (g(nx), g(ny))
        };
        let (gz, gs, gt) = (grad(a[2], b[2], c[2]), grad(a[3], b[3], c[3]), grad(a[4], b[4], c[4]));
        let (x0, y0) = (minx * 16 + 8, miny * 16 + 8);
        let start = |va: i32, g: (i32, i32)| ((va as i64) << 16) as i32 + ((g.0 as i64 * (x0 - a[0]) as i64 + g.1 as i64 * (y0 - a[1]) as i64) >> 4) as i32;
        let (mut rz, mut rs, mut rt) = (start(a[2], gz), start(a[3], gs), start(a[4], gt));
        let edge = |p: [i32; 5], q: [i32; 5], x: i32, y: i32| (q[0] - p[0]) * (y - p[1]) - (q[1] - p[1]) * (x - p[0]);
        let (mut e0, mut e1, mut e2) = (edge(a, b, x0, y0), edge(b, c, x0, y0), edge(c, a, x0, y0));
        let (dx0, dx1, dx2) = (-(b[1] - a[1]) * 16, -(c[1] - b[1]) * 16, -(a[1] - c[1]) * 16);
        let (dy0, dy1, dy2) = ((b[0] - a[0]) * 16, (c[0] - b[0]) * 16, (a[0] - c[0]) * 16);
        for y in miny..=maxy {
            let (mut f0, mut f1, mut f2) = (e0, e1, e2);
            let (mut z, mut s, mut t) = (rz, rs, rt);
            let row = y as usize * self.w;
            let sky = self.sky[y as usize];
            for x in minx..=maxx {
                if (f0 | f1 | f2) >= 0 {
                    let i = row + x as usize;
                    let d = (z >> 16).clamp(0, 0xFFFE) as u16;
                    if d < self.depth[i] {
                        let tu = ((s >> 24).clamp(0, tw as i32 - 1)) as usize;
                        let tv = ((t >> 24).clamp(0, th as i32 - 1)) as usize;
                        let px = tex[tv * tw + tu];
                        if px >> 24 >= 128 {
                            let ch = |shift: u32, bits: u32, sh: u32| ((px >> shift & 255) * sh / 255) >> (8 - bits);
                            // 0xAARRGGBB
                            let mut out = ((ch(16, 5, shade[0]) << 11) | (ch(8, 6, shade[1]) << 5) | ch(0, 5, shade[2])) as u16;
                            let fog = self.fog[(d >> 8) as usize];
                            if fog != 0 {
                                out = blend(out, sky, fog as u32);
                            }
                            self.color[i] = out;
                            self.depth[i] = d;
                        }
                    }
                }
                f0 += dx0;
                f1 += dx1;
                f2 += dx2;
                z += gz.0;
                s += gs.0;
                t += gt.0;
            }
            e0 += dy0;
            e1 += dy1;
            e2 += dy2;
            rz += gz.1;
            rs += gs.1;
            rt += gt.1;
        }
    }

    /// A mob's model quads (Horizon's `mobs::render` output, positions in
    /// blocks from `cam`), lit as `entity.wgsl` lights them: the texel times
    /// the vertex colour and the cardinal light of the normal, the overlay
    /// (hurt red, white flash) mixed over it, then the light level, fogged
    /// like the world. `translucent` picks the quads of translucent render
    /// types (blended) or the cutout ones (alpha under 0.1 dropped). The
    /// texture of a quad is `textures(id)`, its id in the V of its UVs
    /// (`MobTextures::rect`: 2 id..2 id + 1).
    #[optimize(speed)]
    pub fn mob_quads(&mut self, cam: &Camera, verts: &[horizon_motion_core::mesher::Vertex], textures: &crate::mobs::MobTextures, translucent: bool) {
        let basis = self.basis(cam);
        let (cx, cy) = (self.w as i64 * 8, self.h as i64 * 8);
        let light = mob_light_table();
        // vanilla's mob render types draw both sides (`entityCutoutNoCull`):
        // the faces turned to the eye first, then those turned away, which
        // show only through the gaps of a cutout texture (a skeleton's
        // ribs) and are mostly left out by the depth test
        for back_pass in [false, true] {
        'quads: for q in verts.chunks_exact(4) {
            let layer = q[0].layer;
            if (layer & OIT_ENTITY != 0) != translucent {
                continue;
            }
            let overlay = layer & 0xFFFF;
            // the energy swirl and the armour glint layers: not drawn here
            if overlay == ENERGY_SWIRL_OVERLAY || overlay == ARMOR_GLINT {
                continue;
            }
            let v_mid = (q[0].uv[1] + q[1].uv[1] + q[2].uv[1] + q[3].uv[1]) * 0.25;
            if v_mid < 0.0 {
                continue;
            }
            let id = (v_mid * 0.5) as u32;
            let Some(tex) = textures.get(id) else { continue };
            let v0 = (id * 2) as f32;
            let mut p = [[0i32; 5]; 4];
            for (i, vx) in q.iter().enumerate() {
                let d = [(vx.pos[0] * 256.0) as i32, (vx.pos[1] * 256.0) as i32, (vx.pos[2] * 256.0) as i32];
                let (x, y, z) = (dot(&basis[0], &d), dot(&basis[1], &d), dot(&basis[2], &d));
                if z < NEAR || z > self.view * 256 {
                    continue 'quads;
                }
                let k = perspective(self.focal, z);
                let (sx, sy) = (cx + ((x as i64 * k) >> 32), cy - ((y as i64 * k) >> 32));
                if (sx - cx).abs() > GUARD as i64 || (sy - cy).abs() > GUARD as i64 {
                    continue 'quads;
                }
                // texels in 1/16 (`ent_triangle` keeps 16 more bits: 192
                // texel wide textures, the sniffer's, fit)
                p[i] = [sx as i32, sy as i32, z, (vx.uv[0] * (tex.w * 16) as f32) as i32, ((vx.uv[1] - v0) * (tex.h * 16) as f32) as i32];
            }
            // the model's faces turn counter-clockwise to the eye
            let area = |a: [i32; 5], b: [i32; 5], c: [i32; 5]| (b[0] - a[0]) as i64 * (c[1] - a[1]) as i64 - (c[0] - a[0]) as i64 * (b[1] - a[1]) as i64;
            let back = area(p[0], p[1], p[2]) + area(p[0], p[2], p[3]) >= 0;
            let n = q[0].normal;
            // normal w 1: a culling render type (`mesher::CULL_BACK`)
            if back != back_pass || back && n[3] == 1 {
                continue;
            }
            // entity.wgsl: the cardinal light (normal w 0 keeps the colour);
            // a two-sided face's back (w < 0) is lit by the reversed normal
            let sign = if back && n[3] < 0 { -1.0 } else { 1.0 };
            let diffuse = if n[3].unsigned_abs() >= 64 {
                let (nx, ny, nz) = (sign * f32::from(n[0]) / 127.0, sign * f32::from(n[1]) / 127.0, sign * f32::from(n[2]) / 127.0);
                // normalize(0.2, 1, -0.7) and normalize(-0.2, 1, 0.7)
                let (a, b, c) = (0.163_846_75, 0.819_233_8, -0.573_463_6);
                let d0 = (a * nx + b * ny + c * nz).max(0.0);
                let d1 = (-a * nx + b * ny - c * nz).max(0.0);
                (((d0 + d1) * 0.6 + 0.4).min(1.0) * 256.0) as u32
            } else {
                256
            };
            let l = q[0].light;
            let level = ((l & 0xFF) >> 4).max((l >> 8 & 0xFF) >> 4).min(15) as usize;
            let lm = light[level];
            // the overlay texel: hurt red, the white flash's alpha by column
            let (ov, ova) = match overlay {
                1 | 8 => (255u32, 0xB2u32),
                5 => (256 + 255, white_alpha(15)),
                16..=31 => (256 + 255, white_alpha(overlay - 16)),
                _ => (0, 255),
            };
            let c = q[0].color;
            let mut mul = [0u32; 3];
            let mut add = [0u32; 3];
            for ch in 0..3 {
                let vc = c >> (8 * ch) & 255;
                // (texel * colour * diffuse * ova + overlay * (1 - ova)) * light
                mul[ch] = vc * diffuse / 256 * ova / 255 * lm / 256;
                let o = if ov > 255 || ch == 0 { ov & 255 } else { 0 };
                add[ch] = o * (255 - ova) / 255 * lm;
            }
            let alpha = c >> 24;
            self.ent_triangle(p[0], p[1], p[2], &tex, mul, add, alpha, translucent);
            self.ent_triangle(p[0], p[2], p[3], &tex, mul, add, alpha, translucent);
        }
        }
    }

    /// `mob_quads`' triangles: 28.4 screen x y, z, 12.4 texels s t.
    #[allow(clippy::too_many_arguments)]
    #[optimize(speed)]
    fn ent_triangle(&mut self, a: [i32; 5], b: [i32; 5], c: [i32; 5], tex: &EntityTexture<'_>, mul: [u32; 3], add: [u32; 3], alpha: u32, translucent: bool) {
        let area = (b[0] - a[0]) as i64 * (c[1] - a[1]) as i64 - (c[0] - a[0]) as i64 * (b[1] - a[1]) as i64;
        if area == 0 || tex.w == 0 || tex.h == 0 {
            return;
        }
        let (b, c, area) = if area < 0 { (c, b, -area) } else { (b, c, area) };
        let (w, h) = (self.w as i32, self.h as i32);
        let minx = (a[0].min(b[0]).min(c[0]) >> 4).max(0);
        let maxx = ((a[0].max(b[0]).max(c[0]) + 15) >> 4).min(w - 1);
        let miny = (a[1].min(b[1]).min(c[1]) >> 4).max(0);
        let maxy = ((a[1].max(b[1]).max(c[1]) + 15) >> 4).min(h - 1);
        if minx > maxx || miny > maxy {
            return;
        }
        self.drawn_triangles += 1;
        let inv = area_reciprocal(area);
        let grad = |fa: i32, fb: i32, fc: i32| -> (i32, i32) {
            let (d1, d2) = ((fb - fa) as i64, (fc - fa) as i64);
            let nx = d1 * (c[1] - a[1]) as i64 - d2 * (b[1] - a[1]) as i64;
            let ny = d2 * (b[0] - a[0]) as i64 - d1 * (c[0] - a[0]) as i64;
            let g = |n: i64| ((n as i128 * inv as i128) >> 32) as i32;
            (g(nx), g(ny))
        };
        let (gz, gs, gt) = (grad(a[2], b[2], c[2]), grad(a[3], b[3], c[3]), grad(a[4], b[4], c[4]));
        let (x0, y0) = (minx * 16 + 8, miny * 16 + 8);
        let start = |va: i32, g: (i32, i32)| ((va as i64) << 16) as i32 + ((g.0 as i64 * (x0 - a[0]) as i64 + g.1 as i64 * (y0 - a[1]) as i64) >> 4) as i32;
        let (mut rz, mut rs, mut rt) = (start(a[2], gz), start(a[3], gs), start(a[4], gt));
        let edge = |p: [i32; 5], q: [i32; 5], x: i32, y: i32| (q[0] - p[0]) * (y - p[1]) - (q[1] - p[1]) * (x - p[0]);
        let (mut e0, mut e1, mut e2) = (edge(a, b, x0, y0), edge(b, c, x0, y0), edge(c, a, x0, y0));
        let (dx0, dx1, dx2) = (-(b[1] - a[1]) * 16, -(c[1] - b[1]) * 16, -(a[1] - c[1]) * 16);
        let (dy0, dy1, dy2) = ((b[0] - a[0]) * 16, (c[0] - b[0]) * 16, (a[0] - c[0]) * 16);
        let (tw, th) = (tex.w as i32, tex.h as i32);
        for y in miny..=maxy {
            let (mut f0, mut f1, mut f2) = (e0, e1, e2);
            let (mut z, mut s, mut t) = (rz, rs, rt);
            let row = y as usize * self.w;
            let sky = self.sky[y as usize];
            for x in minx..=maxx {
                if (f0 | f1 | f2) >= 0 {
                    let i = row + x as usize;
                    let d = (z >> 16).clamp(0, 0xFFFE) as u16;
                    if d < self.depth[i] {
                        let tu = (s >> 20).clamp(0, tw - 1) as usize;
                        let tv = (t >> 20).clamp(0, th - 1) as usize;
                        let ti = tv * tex.w + tu;
                        let ta = tex.alpha.map_or(255, |al| u32::from(al[ti]));
                        // entity.wgsl discards alpha under 0.1
                        if ta * alpha >= 26 * 255 {
                            let px = u32::from(tex.rgb[ti]);
                            let ch = |v8: u32, k: usize| ((v8 * mul[k] + add[k]) >> 8).min(255);
                            let r = ch((px >> 11) << 3 | px >> 13, 0);
                            let g = ch((px >> 5 & 63) << 2 | (px >> 9 & 3), 1);
                            let bl = ch((px & 31) << 3 | (px >> 2 & 7), 2);
                            let mut out = rgb(r, g, bl);
                            let fog = self.fog[(d >> 8) as usize];
                            if fog != 0 {
                                out = blend(out, sky, fog as u32);
                            }
                            if translucent {
                                let k = ta * alpha / 255;
                                self.color[i] = blend(self.color[i], out, k + (k >> 7));
                            } else {
                                self.color[i] = out;
                                self.depth[i] = d;
                            }
                        }
                    }
                }
                f0 += dx0;
                f1 += dx1;
                f2 += dx2;
                z += gz.0;
                s += gs.0;
                t += gt.0;
            }
            e0 += dy0;
            e1 += dy1;
            e2 += dy2;
            rz += gz.1;
            rs += gs.1;
            rt += gt.1;
        }
    }

    /// A mesh drawn on its own (an entity drawn as a block: primed TNT).
    pub fn entity(&mut self, atlas: &Atlas, mesh: &SectionMesh, cam: &Camera) {
        let basis = self.basis(cam);
        self.quads(atlas, mesh, &mesh.solid, cam, &basis, 0);
        self.quads(atlas, mesh, &mesh.translucent, cam, &basis, TRANSLUCENT);
    }

    pub fn crack(&mut self, atlas: &Atlas, mesh: &SectionMesh, cam: &Camera) {
        let basis = self.basis(cam);
        self.quads(atlas, mesh, &mesh.solid, cam, &basis, CRUMBLING);
    }

    /// The image scaled to fill a `sw`x`sh` RGB565 screen.
    #[optimize(speed)]
    pub fn present(&self, screen: &mut [u16], sw: usize, sh: usize) {
        self.present_from(&self.color, screen, sw, sh);
    }

    /// A picture of the raster's size (a generated one) stretched to the screen.
    pub fn present_from(&self, color: &[u16], screen: &mut [u16], sw: usize, sh: usize) {
        // the usual case, twice the size: each pixel to a 2x2 block (the
        // same pixels as the general way, without a division a pixel)
        if sw == self.w * 2 && sh == self.h * 2 {
            for y in 0..self.h {
                let src = &color[y * self.w..][..self.w];
                let (top, rest) = screen[y * 2 * sw..].split_at_mut(sw);
                for (pair, &p) in top.chunks_exact_mut(2).zip(src) {
                    pair[0] = p;
                    pair[1] = p;
                }
                rest[..sw].copy_from_slice(top);
            }
            return;
        }
        // any other size: which column each screen column shows, worked out
        // once, not a division a pixel
        let cols: Vec<usize> = (0..sw).map(|x| x * self.w / sw).collect();
        let mut last: Option<(usize, usize)> = None;
        for y in 0..sh {
            let sy = y * self.h / sh;
            // a screen row showing the same row as the one above: copied
            if let Some((prev_sy, prev_y)) = last
                && prev_sy == sy
            {
                screen.copy_within(prev_y * sw..prev_y * sw + sw, y * sw);
                continue;
            }
            let src = &color[sy * self.w..][..self.w];
            let dst = &mut screen[y * sw..][..sw];
            for (p, &c) in dst.iter_mut().zip(&cols) {
                *p = src[c];
            }
            last = Some((sy, y));
        }
    }
}

/// A mob texture as `Raster::mob_quads` samples it: RGB565 texels and, when
/// any is not opaque, their alpha.
pub struct EntityTexture<'a> {
    pub w: usize,
    pub h: usize,
    pub rgb: &'a [u16],
    pub alpha: Option<&'a [u8]>,
}
/// gfx/entity_batch.rs's tag of a translucent render type's quads.
const OIT_ENTITY: u32 = 1 << 24;
/// gfx/entity_batch.rs's energy swirl overlay and mobs::render's armour glint.
const ENERGY_SWIRL_OVERLAY: u32 = 34;
const ARMOR_GLINT: u32 = 36;
/// `overlay::white_alpha`: the white row's alpha at column `u`.
fn white_alpha(u: u32) -> u32 {
    u32::from(horizon_render_core::overlay::white_alpha(u))
}
/// The light level's brightness for an entity, 0..=256 (the world's curve).
fn mob_light_table() -> [u32; 16] {
    let t = crate::scene::brightness_table();
    t.map(|b| b * 256 / 255)
}

#[inline(always)]
fn dot(axis: &[i32; 3], d: &[i32; 3]) -> i32 {
    ((axis[0] as i64 * d[0] as i64 + axis[1] as i64 * d[1] as i64 + axis[2] as i64 * d[2] as i64) >> 16) as i32
}

/// A progress bar for loading (no font needed).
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

/// A quad of the first-person hand, straight onto the `sw`x`sh` screen (at
/// its full resolution, after the world is scaled up), in camera space
/// (1/256 block, z forward), with its own texture (`tex`: `tw`x`th`
/// 0xAARRGGBB, `st` in texels): over the world (vanilla clears the depth
/// for the hand), cut out by alpha, its colour times `shade` (0..=256).
/// Returns the pixels drawn.
///
/// GameRenderer.renderItemInHand gives the hand its own projection: the
/// HUD field of view (70 degrees high, `Camera.calculateHudFov`) at the
/// window's aspect, whatever the world's view is.
#[allow(clippy::too_many_arguments)]
#[optimize(speed)]
pub fn hand_quad(screen: &mut [u16], sw: usize, sh: usize, p: [[i32; 3]; 4], st: [[f32; 2]; 4], tex: &[u32], tw: usize, th: usize, shade: [u32; 3], rec: Option<&mut Vec<u32>>) -> usize {
    if p.iter().any(|v| v[2] < NEAR) || tw == 0 || th == 0 {
        return 0;
    }
    let (cx, cy) = (sw as i64 * 8, sh as i64 * 8);
    // 28.4: half the height / tan 35
    let focal = sh as i64 * 8 * 10_000 / 7_002;
    let mut pts = [P::default(); 4];
    for i in 0..4 {
        let sx = cx + p[i][0] as i64 * focal / p[i][2] as i64;
        let sy = cy - p[i][1] as i64 * focal / p[i][2] as i64;
        if (sx - cx).abs() > GUARD as i64 || (sy - cy).abs() > GUARD as i64 {
            return 0;
        }
        pts[i] = P { x: sx as i32, y: sy as i32, z: p[i][2], u: (st[i][0] * 256.0) as i32, v: (st[i][1] * 256.0) as i32, r: 0, g: 0, b: 0 };
    }
    let mut n = 0;
    let mut rec = rec;
    for (a, b, c) in [(0, 1, 2), (0, 2, 3)] {
        n += hand_triangle(screen, sw, sh, pts[a], pts[b], pts[c], tex, tw, th, shade, rec.as_deref_mut());
    }
    n
}

/// `clamped_quotient(n, d, max)`, found from `guess` (the pixel before's):
/// along a row the texel changes by little, a check or two.
#[inline(always)]
fn requotient(n: i64, d: i64, max: i64, guess: i64) -> i64 {
    if n < d || max <= 0 {
        return 0;
    }
    // (the sums stay far under 2^56 and max under 128: no overflow)
    if n >= max * d {
        return max;
    }
    // 1 <= n / d < max here
    let mut q = guess.clamp(1, max - 1);
    while q * d > n {
        q -= 1;
    }
    while (q + 1) * d <= n {
        q += 1;
    }
    q
}

/// (n / d).clamp(0, max) for d > 0 (the division truncating towards zero),
/// by halving the range: the texel is one of a few, and a 64-bit division
/// is hundreds of cycles here.
#[inline(always)]
fn clamped_quotient(n: i64, d: i64, max: i64) -> usize {
    // negative quotients clamp to 0 (truncation keeps -1 < q < 0 at 0 too)
    if n < d || max <= 0 {
        return 0;
    }
    // n / d >= 1 here: n can overflow max * d only past what max can show
    if n / 1 >= max.saturating_mul(d) {
        return max as usize;
    }
    // the largest q in 1..max with q d <= n
    let (mut lo, mut hi) = (1i64, max - 1);
    while lo < hi {
        let mid = (lo + hi + 1) >> 1;
        if mid * d <= n {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo as usize
}

/// (the first-person hand's triangles as first written: the check's reference)
#[allow(dead_code)]
#[allow(clippy::too_many_arguments)]
fn hand_triangle_reference(screen: &mut [u16], sw: usize, sh: usize, a: P, b: P, c: P, tex: &[u32], tw: usize, th: usize, shade: [u32; 3]) -> usize {
    let area = (b.x - a.x) as i64 * (c.y - a.y) as i64 - (c.x - a.x) as i64 * (b.y - a.y) as i64;
    if area == 0 {
        return 0;
    }
    let (b, c) = if area < 0 { (c, b) } else { (b, c) };
    let minx = (a.x.min(b.x).min(c.x) >> 4).max(0);
    let maxx = ((a.x.max(b.x).max(c.x) + 15) >> 4).min(sw as i32 - 1);
    let miny = (a.y.min(b.y).min(c.y) >> 4).max(0);
    let maxy = ((a.y.max(b.y).max(c.y) + 15) >> 4).min(sh as i32 - 1);
    if minx > maxx || miny > maxy {
        return 0;
    }
    // 1/z as 2^30 / z (z >= NEAR); u/z, v/z with u, v in 1/256 texel
    let per = |p: &P| {
        let iz = (1i64 << 30) / i64::from(p.z);
        (iz, i64::from(p.u) * iz >> 8, i64::from(p.v) * iz >> 8)
    };
    let (pa, pb, pc) = (per(&a), per(&b), per(&c));
    let x0 = minx * 16 + 8;
    let y0 = miny * 16 + 8;
    let edge = |p: &P, q: &P, x: i32, y: i32| (q.x - p.x) as i64 * (y - p.y) as i64 - (q.y - p.y) as i64 * (x - p.x) as i64;
    let (mut e0, mut e1, mut e2) = (edge(&a, &b, x0, y0), edge(&b, &c, x0, y0), edge(&c, &a, x0, y0));
    let (dx0, dx1, dx2) = (-(b.y - a.y) as i64 * 16, -(c.y - b.y) as i64 * 16, -(a.y - c.y) as i64 * 16);
    let (dy0, dy1, dy2) = ((b.x - a.x) as i64 * 16, (c.x - b.x) as i64 * 16, (a.x - c.x) as i64 * 16);
    let mut drawn = 0;
    for y in miny..=maxy {
        let (mut f0, mut f1, mut f2) = (e0, e1, e2);
        let row = y as usize * sw;
        for x in minx..=maxx {
            if (f0 | f1 | f2) >= 0 {
                let (wa, wb, wc) = (f1 >> 8, f2 >> 8, f0 >> 8);
                let iz = wa * pa.0 + wb * pb.0 + wc * pc.0;
                if iz > 0 {
                    let u = (wa * pa.1 + wb * pb.1 + wc * pc.1) / iz;
                    let v = (wa * pa.2 + wb * pb.2 + wc * pc.2) / iz;
                    let tu = u.clamp(0, tw as i64 - 1) as usize;
                    let tv = v.clamp(0, th as i64 - 1) as usize;
                    let t = tex[tv * tw + tu];
                    if t >> 24 >= 128 {
                        drawn += 1;
                        let ch = |s: u32, k: u32| ((t >> s & 255) * k) >> 8;
                        screen[row + x as usize] = rgb(ch(16, shade[0]).min(255), ch(8, shade[1]).min(255), ch(0, shade[2]).min(255));
                    }
                }
            }
            f0 += dx0;
            f1 += dx1;
            f2 += dx2;
        }
        e0 += dy0;
        e1 += dy1;
        e2 += dy2;
    }
    drawn
}

/// Perspective-correct: u/z, v/z and 1/z weighted by the edge functions (f1
/// is a's weight, f2 b's, f0 c's), in integers (the calculator has no FPU).
#[allow(clippy::too_many_arguments)]
#[optimize(speed)]
fn hand_triangle(screen: &mut [u16], sw: usize, sh: usize, a: P, b: P, c: P, tex: &[u32], tw: usize, th: usize, shade: [u32; 3], mut rec: Option<&mut Vec<u32>>) -> usize {
    let area = (b.x - a.x) as i64 * (c.y - a.y) as i64 - (c.x - a.x) as i64 * (b.y - a.y) as i64;
    if area == 0 {
        return 0;
    }
    let (b, c) = if area < 0 { (c, b) } else { (b, c) };
    let minx = (a.x.min(b.x).min(c.x) >> 4).max(0);
    let maxx = ((a.x.max(b.x).max(c.x) + 15) >> 4).min(sw as i32 - 1);
    let miny = (a.y.min(b.y).min(c.y) >> 4).max(0);
    let maxy = ((a.y.max(b.y).max(c.y) + 15) >> 4).min(sh as i32 - 1);
    if minx > maxx || miny > maxy {
        return 0;
    }
    // 1/z as 2^30 / z (z >= NEAR); u/z, v/z with u, v in 1/256 texel
    let per = |p: &P| {
        let iz = (1i64 << 30) / i64::from(p.z);
        (iz, i64::from(p.u) * iz >> 8, i64::from(p.v) * iz >> 8)
    };
    let (pa, pb, pc) = (per(&a), per(&b), per(&c));
    let x0 = minx * 16 + 8;
    let y0 = miny * 16 + 8;
    let edge = |p: &P, q: &P, x: i32, y: i32| (q.x - p.x) as i64 * (y - p.y) as i64 - (q.y - p.y) as i64 * (x - p.x) as i64;
    let (mut e0, mut e1, mut e2) = (edge(&a, &b, x0, y0), edge(&b, &c, x0, y0), edge(&c, &a, x0, y0));
    let (dx0, dx1, dx2) = (-(b.y - a.y) as i64 * 16, -(c.y - b.y) as i64 * 16, -(a.y - c.y) as i64 * 16);
    let (dy0, dy1, dy2) = ((b.x - a.x) as i64 * 16, (c.x - b.x) as i64 * 16, (a.x - c.x) as i64 * 16);
    let mut drawn = 0;
    // a weight (an edge function >> 8) stepped a pixel along a row: its
    // whole step, and its remainder's (the shift's floor kept exact)
    let split = |d: i64| (d >> 8, d & 255);
    let (s0, s1, s2) = (split(dx0), split(dx1), split(dx2));
    let (max_u, max_v) = (tw as i64 - 1, th as i64 - 1);
    // a vertex's sums' steps for a weight step of d and d + 1
    let incs = |d: i64, p: (i64, i64, i64)| [[d * p.0, d * p.1, d * p.2], [(d + 1) * p.0, (d + 1) * p.1, (d + 1) * p.2]];
    let (inc_a, inc_b, inc_c) = (incs(s1.0, pa), incs(s2.0, pb), incs(s0.0, pc));
    for y in miny..=maxy {
        let (mut f0, mut f1, mut f2) = (e0, e1, e2);
        let row = y as usize * sw;
        // the run of the row inside the triangle (it is convex): step to it
        let mut x = minx;
        while x <= maxx && (f0 | f1 | f2) < 0 {
            f0 += dx0;
            f1 += dx1;
            f2 += dx2;
            x += 1;
        }
        if x <= maxx {
            // weights to 16 bits of headroom, and the sums over them, at the
            // run's first pixel; then from pixel to pixel by additions alone
            // (the very same integers as working each out)
            let (mut wa, mut wb, mut wc) = (f1 >> 8, f2 >> 8, f0 >> 8);
            let (mut ra, mut rb, mut rc) = (f1 & 255, f2 & 255, f0 & 255);
            let mut iz = wa * pa.0 + wb * pb.0 + wc * pc.0;
            let mut nu = wa * pa.1 + wb * pb.1 + wc * pc.1;
            let mut nv = wa * pa.2 + wb * pb.2 + wc * pc.2;
            let (mut tu, mut tv) = (0i64, 0i64);
            loop {
                if iz > 0 {
                    tu = requotient(nu, iz, max_u, tu);
                    tv = requotient(nv, iz, max_v, tv);
                    let t = tex[tv as usize * tw + tu as usize];
                    if t >> 24 >= 128 {
                        drawn += 1;
                        let ch = |s: u32, k: u32| ((t >> s & 255) * k) >> 8;
                        let c = rgb(ch(16, shade[0]).min(255), ch(8, shade[1]).min(255), ch(0, shade[2]).min(255));
                        screen[row + x as usize] = c;
                        // the pixels kept, to be put back while nothing changes
                        if let Some(r) = rec.as_deref_mut() {
                            r.push((row + x as usize) as u32);
                            r.push(u32::from(c));
                        }
                    }
                }
                f0 += dx0;
                f1 += dx1;
                f2 += dx2;
                x += 1;
                if x > maxx || (f0 | f1 | f2) < 0 {
                    break;
                }
                // each weight's step: its whole part, one more on a carry
                let mut step = |w: &mut i64, r: &mut i64, s: (i64, i64)| -> i64 {
                    *r += s.1;
                    let carry = *r >> 8;
                    *r &= 255;
                    let d = s.0 + carry;
                    *w += d;
                    d
                };
                // a weight steps by its whole part or one more: the sums'
                // steps for each, worked out once per triangle
                let (ca, cb, cc) = (step(&mut wa, &mut ra, s1) - s1.0, step(&mut wb, &mut rb, s2) - s2.0, step(&mut wc, &mut rc, s0) - s0.0);
                let (ka, kb, kc) = (&inc_a[ca as usize], &inc_b[cb as usize], &inc_c[cc as usize]);
                iz += ka[0] + kb[0] + kc[0];
                nu += ka[1] + kb[1] + kc[1];
                nv += ka[2] + kb[2] + kc[2];
            }
        }
        e0 += dy0;
        e1 += dy1;
        e2 += dy2;
    }
    drawn
}
/// The fast paths against the divisions they replace: every z and area the
/// table covers (for the focal lengths in use and more), and random texel
/// quotients. A mismatch, or None when all agree.
pub fn self_check() -> Option<String> {
    // the calculator's quarter sine table against Minecraft's whole one
    if !horizon_core::geometry::trig::nspire_quarter_matches() {
        return Some("the quarter sine table differs from the whole one".into());
    }
    for focal in [1828i64, 914, 3657, 2742, 1, 65_535] {
        for z in 1..RECIPROCALS as i32 + 64 {
            let (a, b) = (perspective(focal, z), (focal << 32) / i64::from(z));
            if a != b {
                return Some(format!("perspective focal {focal} z {z}: {a} vs {b}"));
            }
        }
    }
    for area in 1..RECIPROCALS as i64 + 64 {
        let (a, b) = (area_reciprocal(area), (1i64 << 52) / area);
        if a != b {
            return Some(format!("area {area}: {a} vs {b}"));
        }
    }
    let mut s = 0x2545_F491_4F6C_DD1Du64;
    let mut next = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    for _ in 0..1_000_000 {
        let d = (next() % (1 << 40)) as i64 + 1;
        let max = [0i64, 1, 7, 15, 31, 63][(next() % 6) as usize];
        let n = (next() % (1 << 46)) as i64 - (1 << 44);
        let n = if next() % 4 == 0 { d * (next() % 20) as i64 + (next() % d as u64) as i64 } else { n };
        let (a, b) = (clamped_quotient(n, d, max), (n / d).clamp(0, max) as usize);
        if a != b {
            return Some(format!("quotient {n} / {d} max {max}: {a} vs {b}"));
        }
        let guess = (next() % 70) as i64 - 3;
        let c = requotient(n, d, max, guess) as usize;
        if c != b {
            return Some(format!("requotient {n} / {d} max {max} from {guess}: {c} vs {b}"));
        }
    }
    // the hand: random textured triangles drawn both ways, every pixel compared
    let (sw, sh) = (320usize, 240usize);
    let (mut fast, mut slow) = (vec![0u16; sw * sh], vec![0u16; sw * sh]);
    for k in 0..3000 {
        let (tw, th) = [(16usize, 16usize), (16, 32), (8, 8)][k % 3];
        let tex: Vec<u32> = (0..tw * th).map(|_| (next() as u32) | if next() % 3 == 0 { 0 } else { 0xFF00_0000 }).collect();
        let mut pt = || P {
            x: (next() % 9000) as i32 - 2000,
            y: (next() % 7000) as i32 - 1500,
            z: NEAR + (next() % 4000) as i32,
            u: (next() % (tw as u64 * 256 + 600)) as i32 - 300,
            v: (next() % (th as u64 * 256 + 600)) as i32 - 300,
            r: 0,
            g: 0,
            b: 0,
        };
        let (a, b, c) = (pt(), pt(), pt());
        let shade = [200, 220, 255];
        let n1 = hand_triangle(&mut fast, sw, sh, a, b, c, &tex, tw, th, shade, None);
        let n2 = hand_triangle_reference(&mut slow, sw, sh, a, b, c, &tex, tw, th, shade);
        if n1 != n2 || fast != slow {
            return Some(format!("hand triangle {k}: {n1} vs {n2} pixels drawn, {} pixels differ", fast.iter().zip(&slow).filter(|(x, y)| x != y).count()));
        }
    }
    None
}

/// A frame being drawn over several shown frames (frame generation).
pub struct RenderJob {
    pub cam: Camera,
    basis: [[i32; 3]; 3],
    shown: Vec<(i32, usize)>,
    near: Vec<(i32, usize)>,
    solid: usize,
    translucent: usize,
    /// the sections there were when it began (changed: begin again)
    pub meshes: usize,
}

/// Frame generation (`Video Settings > Frame Generation`): the last whole
/// frame, with its depth and camera, moved to where the camera is now.
///
/// Every pixel of the old frame is a point in the world (its depth is the
/// distance along the view, as the rasterizer writes it): it is turned and
/// moved into the new camera and drawn there, the nearer one winning, one
/// pixel right and down as well where nothing lies yet (a surface coming
/// closer leaves no cracks). What no pixel reached looks back into the old
/// frame along its own direction: the sky stays sky, an uncovered gap
/// takes what lay behind, the screen's new edge takes the old edge.
/// Integer only (no FPU on the calculator).
pub struct Warp {
    pub out: Vec<u16>,
    depth: Vec<u16>,
    /// written only as a neighbour's stand-in (a real pixel replaces it)
    stand_in: Vec<u8>,
    src_color: Vec<u16>,
    src_depth: Vec<u16>,
    pub src_cam: Option<Camera>,
    /// each column's and row's direction, Q13 of the depth (x right, y up)
    cols: Vec<i32>,
    rows: Vec<i32>,
    /// 2^30 / n (a perspective divide becomes one 32x32 multiply)
    inv: Vec<u32>,
    /// this frame's column terms M[i][0] · col, Q13
    col_terms: Vec<[i32; 3]>,
}

const WQ: u32 = 13;
const INV_N: usize = 8192;

impl Warp {
    pub fn new(r: &Raster) -> Self {
        let (w, h) = (r.w, r.h);
        let cols = (0..w).map(|x| ((((x as i64 * 16 + 8) - w as i64 * 8) << WQ) / r.focal) as i32).collect();
        let rows = (0..h).map(|y| (((h as i64 * 8 - (y as i64 * 16 + 8)) << WQ) / r.focal) as i32).collect();
        let inv = (0..INV_N as u64).map(|n| if n == 0 { u32::MAX } else { ((1u64 << 30) / n) as u32 }).collect();
        Self { out: vec![0; w * h], depth: vec![u16::MAX; w * h], stand_in: vec![0; w * h], src_color: vec![0; w * h], src_depth: vec![u16::MAX; w * h], src_cam: None, cols, rows, inv, col_terms: vec![[0; 3]; w] }
    }
}

/// `n * f / d` for d > 0 below 2^16 (and larger, coarser): through the
/// reciprocal table, one 32x32->64 multiply.
#[inline(always)]
fn over(inv: &[u32], nf: i32, d: i32) -> i32 {
    // (the table has INV_N entries: both indexes are inside)
    debug_assert!(inv.len() == INV_N);
    unsafe {
        if (d as usize) < INV_N {
            ((nf as i64 * *inv.get_unchecked(d as usize) as i64) >> 30) as i32
        } else {
            ((nf as i64 * *inv.get_unchecked((d >> 3) as usize & (INV_N - 1)) as i64) >> 33) as i32
        }
    }
}

impl Raster {
    /// The frame just finished becomes the one pictures are made from (its
    /// buffers swapped in, nothing copied).
    pub fn keep_frame(&mut self, wp: &mut Warp, cam: Camera) {
        std::mem::swap(&mut self.color, &mut wp.src_color);
        std::mem::swap(&mut self.depth, &mut wp.src_depth);
        wp.src_cam = Some(cam);
    }

    /// `wp.out`: the kept frame as the camera `cam` sees it now. 32-bit
    /// fixed point (Q13 directions, depths in 1/256 block): a pixel costs
    /// three multiplies, two 32x32->64 multiplies and its stores.
    #[optimize(speed)]
    pub fn warp(&self, wp: &mut Warp, cam: &Camera) {
        let (w, h) = (self.w, self.h);
        let Some(sc) = wp.src_cam else { return };
        let bo = self.basis(&sc);
        let bn = self.basis(cam);
        // new view = M · old view + t; M = Bn · Boᵀ (Q13), t in 1/256 block
        let dotb = |a: &[i32; 3], b: &[i32; 3]| ((a[0] as i64 * b[0] as i64 + a[1] as i64 * b[1] as i64 + a[2] as i64 * b[2] as i64) >> (32 - WQ)) as i32;
        let m: [[i32; 3]; 3] = std::array::from_fn(|i| std::array::from_fn(|j| dotb(&bn[i], &bo[j])));
        let dc = [(sc.x - cam.x) as i64, (sc.y - cam.y) as i64, (sc.z - cam.z) as i64];
        let t: [i32; 3] = std::array::from_fn(|i| ((bn[i][0] as i64 * dc[0] + bn[i][1] as i64 * dc[1] + bn[i][2] as i64 * dc[2]) >> 16) as i32);
        let (cx, cy) = (w as i32 * 8, h as i32 * 8);
        let focal = self.focal as i32;
        for (px, ct) in wp.col_terms.iter_mut().enumerate() {
            let a = wp.cols[px];
            *ct = std::array::from_fn(|i| (m[i][0] * a) >> WQ);
        }
        wp.depth.fill(u16::MAX);
        wp.stand_in.fill(0);
        let (src_c, src_d, inv, cts) = (&wp.src_color, &wp.src_depth, &wp.inv, &wp.col_terms);
        let (out, dd, st) = (&mut wp.out, &mut wp.depth, &mut wp.stand_in);
        let (wi, hi) = (w as i32, h as i32);
        // 1. every old pixel moved to its new place
        debug_assert!(src_d.len() >= w * h && src_c.len() >= w * h && cts.len() >= w && out.len() >= w * h && dd.len() >= w * h && st.len() >= w * h);
        // (every index below is inside: row + px < w·h, di checked against w and h)
        let (src_d, src_c) = (&src_d[..w * h], &src_c[..w * h]);
        for py in 0..h {
            let b = wp.rows[py];
            let rb: [i32; 3] = std::array::from_fn(|i| ((m[i][1] * b) >> WQ) + m[i][2]);
            let row = py * w;
            let (zrow, crow) = (&src_d[row..row + w], &src_c[row..row + w]);
            for px in 0..w {
                let z = unsafe { *zrow.get_unchecked(px) };
                if z == u16::MAX {
                    continue;
                }
                let z = z as i32;
                let ct = unsafe { cts.get_unchecked(px) };
                let vz = ((z * (rb[2] + ct[2])) >> WQ) + t[2];
                if vz < NEAR || vz >= 1 << 16 {
                    continue;
                }
                let vx = ((z * (rb[0] + ct[0])) >> WQ) + t[0];
                let vy = ((z * (rb[1] + ct[1])) >> WQ) + t[1];
                let nx = (cx + over(inv, vx.clamp(-(1 << 19), 1 << 19) * focal, vz)) >> 4;
                let ny = (cy - over(inv, vy.clamp(-(1 << 19), 1 << 19) * focal, vz)) >> 4;
                if nx < 0 || ny < 0 || nx >= wi || ny >= hi {
                    continue;
                }
                let di = ny as usize * w + nx as usize;
                let nz = vz.min(0xFFFE) as u16;
                let c = unsafe { *crow.get_unchecked(px) };
                unsafe {
                    if *st.get_unchecked(di) != 0 || nz < *dd.get_unchecked(di) {
                        *out.get_unchecked_mut(di) = c;
                        *dd.get_unchecked_mut(di) = nz;
                        *st.get_unchecked_mut(di) = 0;
                    }
                    // stand-ins right and below where nothing is yet
                    if nx + 1 < wi && *dd.get_unchecked(di + 1) == u16::MAX {
                        *out.get_unchecked_mut(di + 1) = c;
                        *dd.get_unchecked_mut(di + 1) = nz;
                        *st.get_unchecked_mut(di + 1) = 1;
                    }
                    if ny + 1 < hi && *dd.get_unchecked(di + w) == u16::MAX {
                        *out.get_unchecked_mut(di + w) = c;
                        *dd.get_unchecked_mut(di + w) = nz;
                        *st.get_unchecked_mut(di + w) = 1;
                    }
                }
            }
        }
        // 2. what nothing reached: its direction looked up in the old frame
        // (every 8th column worked out, the ones between interpolated)
        let mt: [[i32; 3]; 3] = std::array::from_fn(|i| std::array::from_fn(|j| m[j][i]));
        let look = |px: usize, b: i32| -> Option<(i32, i32)> {
            let a = wp.cols[px.min(w - 1)] + if px >= w { (wp.cols[w - 1] - wp.cols[w - 2]) * (px - w + 1) as i32 } else { 0 };
            let d: [i32; 3] = std::array::from_fn(|i| ((mt[i][0] * a) >> WQ) + ((mt[i][1] * b) >> WQ) + mt[i][2]);
            if d[2] <= 1 << (WQ - 3) {
                return None;
            }
            Some((cx + over(inv, d[0] * focal, d[2]), cy - over(inv, d[1] * focal, d[2])))
        };
        const STEP: usize = 8;
        let mut grid: [Option<(i32, i32)>; 64] = [None; 64];
        for py in 0..h {
            let row = py * w;
            if !dd[row..row + w].contains(&u16::MAX) {
                continue;
            }
            let b = wp.rows[py];
            for (g, x) in (0..w + STEP).step_by(STEP).enumerate().take(64) {
                grid[g] = look(x, b);
            }
            let sky = self.sky[py];
            for px in 0..w {
                let i = row + px;
                if dd[i] != u16::MAX {
                    continue;
                }
                let (g, f) = (px / STEP, (px % STEP) as i32);
                let (Some(p0), Some(p1)) = (grid[g], grid[(g + 1).min(63)]) else {
                    out[i] = sky;
                    continue;
                };
                let sx = p0.0 + (((p1.0 - p0.0) * f) >> 3);
                let sy = p0.1 + (((p1.1 - p0.1) * f) >> 3);
                let sx = (sx >> 4).clamp(0, wi - 1) as usize;
                let sy = (sy >> 4).clamp(0, hi - 1) as usize;
                let si = sy * w + sx;
                out[i] = if src_d[si] == u16::MAX { sky } else { src_c[si] };
            }
        }
    }
}
