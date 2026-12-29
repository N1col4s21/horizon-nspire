//! Horizon's GUI on the calculator. Horizon's own screens and HUD draw into a
//! `HudBatch` over a `HudAtlas` (horizon-render-core); this draws the batch
//! onto the 320x240 screen in place of the GPU (`HudRenderer`). 320x240 is
//! exactly Horizon's smallest GUI, so the batch is in screen pixels (scale 1).
//!
//! The atlas's pixels stay on flash, sprite by sprite (`nspire-gui.pack`,
//! written on the PC by nspire-hudprobe, each sprite at its GUI size), and
//! are inflated into a cache as screens draw them. Glyphs the font draws at
//! run time arrive as the batch's patches, as they do on the GPU.
use horizon_render_core::hud::{Blend, HudAtlas, HudBatch, HudVertex, Rect};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// The pack's file name in the data folder.
pub const GUI_PACK: &str = "nspire-gui.pack";
/// Bytes of inflated sprites kept.
/// decoded sprites kept (the HUD and an inventory screen use well under this)
const CACHE_BYTES: usize = 320 << 10;
/// Atlas cells of the sprite index, in texels.
const CELL: u32 = 64;

/// A stored sprite: where it is in the atlas, and in the pack.
struct Entry {
    x0: u32,
    y0: u32,
    tw: u32,
    th: u32,
    sw: u32,
    sh: u32,
    offset: u64,
    len: u32,
}

/// Pixels as 0xAARRGGBB.
struct Image {
    w: u32,
    h: u32,
    /// the pixels (0xAARRGGBB) in bands of `BAND` rows: a 256x256 screen
    /// background as one 256 KB block no longer found room late in a game
    bands: Vec<Vec<u32>>,
}
/// Rows a band of an image holds (16 KB for a 256 wide one).
const BAND: usize = 16;
impl Image {
    fn new(w: u32, h: u32) -> Self {
        Self { w, h, bands: Vec::new() }
    }
    /// Its pixels from `px` (row after row).
    fn from_pixels(w: u32, h: u32, px: &[u32]) -> Self {
        let mut img = Self::new(w, h);
        for band in px.chunks((w as usize * BAND).max(1)) {
            img.bands.push(band.to_vec());
        }
        img
    }
    /// (A band with nothing in it, every pixel clear, is kept empty: a
    /// screen background fills little more than half of its 256x256.)
    fn row(&self, y: usize) -> &[u32] {
        static CLEAR: [u32; 1024] = [0; 1024];
        let w = self.w as usize;
        let band = &self.bands[y / BAND];
        if band.is_empty() { &CLEAR[..w.min(1024)] } else { &band[(y % BAND) * w..(y % BAND + 1) * w] }
    }
    fn at(&self, x: usize, y: usize) -> u32 {
        self.bands[y / BAND].get((y % BAND) * self.w as usize + x).copied().unwrap_or(0)
    }
    fn bytes(&self) -> usize {
        self.bands.iter().map(|b| b.len() * 4).sum()
    }
    fn to_vec(&self) -> Vec<u32> {
        (0..self.h as usize).flat_map(|y| self.row(y).iter().copied()).collect()
    }
}

/// A glyph the font rasterized into the atlas's glyph region.
struct Glyph {
    x0: u32,
    y0: u32,
    image: Image,
}

pub struct Gui {
    pub atlas: HudAtlas,
    file: File,
    aw: u32,
    ah: u32,
    glyph_region: u32,
    entries: Vec<Entry>,
    cells: Vec<Vec<u16>>,
    cols: u32,
    cache: HashMap<u16, (Image, u64)>,
    cached: usize,
    clock: u64,
    glyphs: Vec<Glyph>,
    /// Menu Image Memory: the cached pictures' budget, bytes
    pub cache_limit: usize,
    /// `misc/enchanted_glint_item`'s pixels, read when first drawn
    glint: Option<Option<(usize, usize, Vec<u32>)>>,
    /// the resources' folder
    root: std::path::PathBuf,
}

/// `TextureTransform.setupGlintTexturing` (item_render.rs `Glint::uv`) at
/// the GUI's scale 8, glint speed 0.5: where the repeating glint texture is
/// sampled for an item's atlas UV at `millis`.
pub fn glint_uv(model: [f32; 2], millis: u64) -> [f32; 2] {
    let ticks = (millis as f64 * 0.5 * 8.0) as i64;
    let offset0 = (ticks % 110_000) as f32 / 110_000.0;
    let offset1 = (ticks % 30_000) as f32 / 30_000.0;
    let (sin, cos) = (std::f32::consts::PI / 18.0).sin_cos();
    let scale = 8.0;
    [model[0] * scale * cos - model[1] * scale * sin - offset0, model[0] * scale * sin + model[1] * scale * cos + offset1]
}

/// The enchantment glint over an item drawn at (`x`, `y`), `w` x `h`, from
/// its atlas `rect` (`itemGlintRenderType`: the glint where the item is).
pub fn glint_quad(batch: &mut HudBatch, rect: Rect, x: f32, y: f32, w: f32, h: f32) {
    let millis = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    let p = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
    let uv = [[rect.u0, rect.v0], [rect.u1, rect.v0], [rect.u1, rect.v1], [rect.u0, rect.v1]];
    let g = uv.map(|m| {
        let g = glint_uv(m, millis);
        // (never exactly 0: that marks a plain quad)
        [if g[0] == 0.0 { 1e-6 } else { g[0] }, g[1]]
    });
    batch.quad_glint(p, uv, g, u32::MAX);
}

fn read_u32(r: &mut impl Read) -> std::io::Result<u32> {
    let mut b = [0; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}
fn read_u16(r: &mut impl Read) -> std::io::Result<u16> {
    let mut b = [0; 2];
    r.read_exact(&mut b)?;
    Ok(u16::from_le_bytes(b))
}

impl Gui {
    /// The atlas from `root`'s pack, and Horizon's fonts from `root`.
    pub fn load(root: &Path) -> Result<Self, crate::scene::Error> {
        let path = root.join(GUI_PACK);
        let mut r = std::io::BufReader::with_capacity(16 << 10, File::open(&path)?);
        let mut magic = [0; 8];
        r.read_exact(&mut magic)?;
        if &magic != b"HZGUI001" {
            return Err("not a Horizon GUI pack".into());
        }
        let (aw, ah, glyph_region) = (read_u32(&mut r)?, read_u32(&mut r)?, read_u32(&mut r)?);
        let count = read_u32(&mut r)?;
        let mut sprites = HashMap::with_capacity(count as usize);
        let mut entries = Vec::new();
        let mut at = 8 + 16u64;
        for _ in 0..count {
            let n = read_u16(&mut r)? as usize;
            let mut name = vec![0; n];
            r.read_exact(&mut name)?;
            let mut f = [0f32; 4];
            for v in &mut f {
                *v = f32::from_bits(read_u32(&mut r)?);
            }
            let rect = Rect { u0: f[0], v0: f[1], u1: f[2], v1: f[3], w: read_u32(&mut r)?, h: read_u32(&mut r)? };
            let mut stored = [0u8];
            r.read_exact(&mut stored)?;
            at += 2 + n as u64 + 24 + 1;
            // the item textures: the hotbar's icons are the prerendered
            // nspire_item/ ones, so their names aren't kept; where their
            // pixels are is (the held item's textures, hand.rs, are found by
            // atlas position). The block textures' names stay when stored:
            // a block's crumbs ask for its particle sprite by name.
            let block = name.starts_with(b"block/");
            let skip = name.starts_with(b"item/") || (block && stored[0] != 1);
            if (skip || block) && stored[0] != 1 {
                continue;
            }
            if stored[0] == 1 {
                let (sw, sh, len) = (read_u16(&mut r)? as u32, read_u16(&mut r)? as u32, read_u32(&mut r)?);
                at += 8;
                let (tw, th) = rect.texels((aw, ah));
                entries.push(Entry {
                    x0: (rect.u0 * aw as f32).round() as u32,
                    y0: (rect.v0 * ah as f32).round() as u32,
                    tw,
                    th,
                    sw,
                    sh,
                    offset: at,
                    len,
                });
                r.seek_relative(len as i64)?;
                at += len as u64;
            }
            if !skip {
                sprites.insert(String::from_utf8(name).map_err(|_| "bad sprite name")?, rect);
            }
        }
        drop(r);
        // which stored sprites cover each atlas cell
        let cols = aw.div_ceil(CELL);
        let mut cells = vec![Vec::new(); (cols * ah.div_ceil(CELL)) as usize];
        for (i, e) in entries.iter().enumerate() {
            for cy in e.y0 / CELL..=(e.y0 + e.th - 1) / CELL {
                for cx in e.x0 / CELL..=(e.x0 + e.tw - 1) / CELL {
                    cells[(cy * cols + cx) as usize].push(i as u16);
                }
            }
        }
        // the sprites' gui.scaling (nine-slice borders) from their .png.mcmeta
        horizon_render_core::ui::load_metadata(root);
        let atlas = HudAtlas::nspire_new(root, (aw, ah), glyph_region, sprites)?;
        Ok(Self {
            atlas,
            file: File::open(&path)?,
            aw,
            ah,
            glyph_region,
            entries,
            cells,
            cols,
            cache: HashMap::new(),
            cached: 0,
            clock: 0,
            glyphs: Vec::new(),
            cache_limit: CACHE_BYTES,
            glint: None,
            root: root.to_path_buf(),
        })
    }

    /// Frees the inflated sprites (the world build needs the memory).
    pub fn trim(&mut self) {
        self.cache.clear();
        self.cached = 0;
    }

    /// A new batch the size of the screen (GUI scale 1).
    pub fn batch(&self) -> HudBatch {
        HudBatch::new([320, 240])
    }

    /// The stored sprite holding atlas texel (x, y).
    fn entry_at(&self, x: u32, y: u32) -> Option<u16> {
        let cell = self.cells.get(((y / CELL) * self.cols + x / CELL) as usize)?;
        cell.iter()
            .copied()
            .find(|&i| {
                let e = &self.entries[i as usize];
                x >= e.x0 && y >= e.y0 && x < e.x0 + e.tw && y < e.y0 + e.th
            })
    }

    fn image(&mut self, i: u16) -> Option<&Image> {
        self.clock += 1;
        if !self.cache.contains_key(&i) {
            let e = &self.entries[i as usize];
            let n = (e.sw * e.sh) as usize;
            let bytes = n * 4;
            // evict the least recently drawn until it fits (before its block)
            while self.cached + bytes > self.cache_limit && !self.cache.is_empty() {
                let old = *self.cache.iter().min_by_key(|(_, (_, t))| *t).unwrap().0;
                let (img, _) = self.cache.remove(&old).unwrap();
                self.cached -= img.bytes();
            }
            let mut z = vec![0; e.len as usize];
            self.file.seek(SeekFrom::Start(e.offset)).ok()?;
            self.file.read_exact(&mut z).ok()?;
            // inflated a piece at a time straight into the pixels, one block
            // of their size (a 256x256 tab background once took ~1 MB here:
            // a doubling RGBA buffer and the pixels beside it)
            let mut img = Image::new(e.sw, e.sh);
            let mut src = horizon_core::nspire_fs::Inflate::new(&z[..]);
            let mut chunk = [0u8; 1024];
            let per_band = (e.sw as usize * BAND).max(1);
            let mut left = n;
            while left > 0 {
                let size = left.min(per_band);
                let mut band: Vec<u32> = Vec::new();
                band.try_reserve_exact(size).ok()?;
                while band.len() < size {
                    let want = ((size - band.len()) * 4).min(chunk.len());
                    src.read_exact(&mut chunk[..want]).ok()?;
                    band.extend(chunk[..want].chunks_exact(4).map(|p| u32::from(p[3]) << 24 | u32::from(p[0]) << 16 | u32::from(p[1]) << 8 | u32::from(p[2])));
                }
                // nothing to see in it: no memory for it
                if band.iter().all(|&p| p >> 24 == 0) && e.sw <= 1024 {
                    band = Vec::new();
                }
                img.bands.push(band);
                left -= size;
            }
            drop(src);
            drop(z);
            self.cached += img.bytes();
            self.cache.insert(i, (img, self.clock));
        }
        let slot = self.cache.get_mut(&i)?;
        slot.1 = self.clock;
        Some(&slot.0)
    }

    /// Lets go of the big cached sprites (screen backgrounds: a creative
    /// tab's is 256 KB) when their screen closes; the icons stay.
    pub fn drop_large(&mut self) {
        let before = self.cached;
        self.cache.retain(|_, (img, _)| img.bytes() <= 16 << 10);
        self.cached = self.cache.values().map(|(img, _)| img.bytes()).sum();
        let _ = before;
    }

    /// A stored sprite's pixels (0xAARRGGBB) and size: an item's icon for its
    /// dropped entity, `nspire_item/<id>` (hud.rs `icon_for`).
    pub fn sprite_pixels(&mut self, name: &str) -> Option<(usize, usize, Vec<u32>)> {
        let r = *self.atlas.sprites.get(name)?;
        let (x, y) = ((r.u0 * self.aw as f32).round() as u32, (r.v0 * self.ah as f32).round() as u32);
        let i = self.entry_at(x, y)?;
        let img = self.image(i)?;
        Some((img.w as usize, img.h as usize, img.to_vec()))
    }

    /// The stored sprite at atlas position (u, v): its pixels, size, and its
    /// atlas texel rect (x, y, w, h) to map the atlas's u, v into it.
    pub fn texture_at(&mut self, u: f32, v: f32) -> Option<(usize, usize, Vec<u32>, [f32; 4])> {
        let (x, y) = ((u * self.aw as f32) as u32, (v * self.ah as f32) as u32);
        let i = self.entry_at(x, y)?;
        let e = &self.entries[i as usize];
        let r = [e.x0 as f32, e.y0 as f32, e.tw as f32, e.th as f32];
        let img = self.image(i)?;
        Some((img.w as usize, img.h as usize, img.to_vec(), r))
    }
    /// The atlas size, texels.
    pub fn atlas_size(&self) -> (u32, u32) {
        (self.aw, self.ah)
    }

    /// The batch's run-time glyphs into the glyph store.
    fn take_patches(&mut self, batch: &HudBatch) {
        for p in &batch.patches {
            let (x0, y0, w, h) = (p.x, p.y, p.width, p.height);
            // a reset font cache reuses the region: drop what the glyph covers
            self.glyphs.retain(|g| {
                g.x0 >= x0 + w || g.x0 + g.image.w <= x0 || g.y0 >= y0 + h || g.y0 + g.image.h <= y0
            });
            let px: Vec<u32> = p
                .rgba
                .chunks_exact(4)
                .map(|c| u32::from(c[3]) << 24 | u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]))
                .collect();
            self.glyphs.push(Glyph { x0, y0, image: Image::from_pixels(w, h, &px) });
        }
    }

    /// Draws `batch` onto `screen` (320x240 RGB565).
    #[optimize(speed)]
    pub fn draw(&mut self, batch: &HudBatch, screen: &mut [u16]) {
        self.take_patches(batch);
        let full = [0, 0, 320, 240];
        for (range, blend) in batch.runs() {
            let clip = match blend {
                Blend::Depth(c) => [c[0] as i32, c[1] as i32, (c[0] + c[2]) as i32, (c[1] + c[3]) as i32],
                Blend::Vignette | Blend::EndPortal => continue,
                _ => full,
            };
            let clip = [clip[0].max(0), clip[1].max(0), clip[2].min(320), clip[3].min(240)];
            let v = &batch.vertices[range.start as usize..range.end as usize];
            let mut i = 0;
            while i + 3 <= v.len() {
                // Horizon's quads are two triangles (0 1 2, 0 2 3)
                if i + 6 <= v.len() && v[i].glint_uv != [0.0, 0.0] {
                    self.glint_rect(&[v[i], v[i + 1], v[i + 2], v[i + 5]], clip, screen);
                    i += 6;
                    continue;
                }
                if i + 6 <= v.len() && same(&v[i], &v[i + 3]) && same(&v[i + 2], &v[i + 4]) {
                    if self.rect(&[v[i], v[i + 1], v[i + 2], v[i + 5]], blend, clip, screen) {
                        i += 6;
                        continue;
                    }
                }
                self.triangle(&v[i..i + 3], blend, clip, screen);
                i += 3;
            }
        }
    }

    /// The texture behind a quad or triangle: stored sprite, or glyph.
    /// Returns (image, its atlas origin and size in texels).
    fn source(&mut self, u: f32, v: f32) -> Option<(&Image, [f32; 4])> {
        let (x, y) = ((u * self.aw as f32) as u32, (v * self.ah as f32) as u32);
        if y >= self.glyph_region {
            let g = self.glyphs.iter().rev().find(|g| {
                x >= g.x0 && y >= g.y0 && x < g.x0 + g.image.w && y < g.y0 + g.image.h
            })?;
            let r = [g.x0 as f32, g.y0 as f32, g.image.w as f32, g.image.h as f32];
            return Some((&g.image, r));
        }
        let i = self.entry_at(x, y)?;
        let e = &self.entries[i as usize];
        let r = [e.x0 as f32, e.y0 as f32, e.tw as f32, e.th as f32];
        self.image(i).map(|img| (img, r))
    }

    /// A glint quad (`HudBatch::quad_glint`, corners top left, top right,
    /// bottom right, bottom left): the glint texture at the scrolled
    /// `glint_uv`, added where the item's own pixels are (GlintAlpha 0.75).
    fn glint_rect(&mut self, q: &[HudVertex; 4], clip: [i32; 4], screen: &mut [u16]) {
        if self.glint.is_none() {
            // (not in the GUI pack: read from its .png, as the game does)
            let path = self.root.join("assets/minecraft/textures/misc/enchanted_glint_item.png");
            self.glint = Some(horizon_render_core::hud::decode(&path).ok().map(|(w, h, rgba)| {
                (w as usize, h as usize, rgba.chunks_exact(4).map(|p| u32::from(p[3]) << 24 | u32::from(p[0]) << 16 | u32::from(p[1]) << 8 | u32::from(p[2])).collect())
            }));
        }
        let (x0, y0, x1, y1) = (q[0].pos[0], q[0].pos[1], q[2].pos[0], q[2].pos[1]);
        let (ua, va, ub, vb) = (q[0].uv[0], q[0].uv[1], q[2].uv[0], q[2].uv[1]);
        let mid = ((ua + ub) * 0.5, (va + vb) * 0.5);
        let (aw, ah) = (self.aw as f32, self.ah as f32);
        let Some((img, r)) = self.source(mid.0, mid.1) else { return };
        let (iw, ih, icon) = (img.w as usize, img.h as usize, img.to_vec());
        let (kx, ky) = (iw as f32 / r[2], ih as f32 / r[3]);
        let Some(Some((gw, gh, glint))) = self.glint.as_ref() else { return };
        let (px0, px1) = ((x0.round() as i32).max(clip[0]), (x1.round() as i32).min(clip[2]));
        let (py0, py1) = ((y0.round() as i32).max(clip[1]), (y1.round() as i32).min(clip[3]));
        for py in py0..py1 {
            let fy = (py as f32 + 0.5 - y0) / (y1 - y0);
            for px in px0..px1 {
                let fx = (px as f32 + 0.5 - x0) / (x1 - x0);
                let (u, v) = (ua + (ub - ua) * fx, va + (vb - va) * fy);
                let (sx, sy) = (((u * aw - r[0]) * kx) as usize, ((v * ah - r[1]) * ky) as usize);
                if sx >= iw || sy >= ih || icon[sy * iw + sx] >> 24 < 128 {
                    continue;
                }
                // bilinear in the quad's glint corners
                let lerp = |a: [f32; 2], b: [f32; 2], t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
                let top = lerp(q[0].glint_uv, q[1].glint_uv, fx);
                let bottom = lerp(q[3].glint_uv, q[2].glint_uv, fx);
                let g = lerp(top, bottom, fy);
                let gx = ((g[0].rem_euclid(1.0)) * *gw as f32) as usize % gw;
                let gy = ((g[1].rem_euclid(1.0)) * *gh as f32) as usize % gh;
                let c = glint[gy * gw + gx];
                let (gr, gg, gb) = ((c >> 16 & 255) * 3 / 4, (c >> 8 & 255) * 3 / 4, (c & 255) * 3 / 4);
                let d = &mut screen[py as usize * 320 + px as usize];
                let (r5, g6, b5) = (u32::from(*d >> 11), u32::from(*d >> 5 & 63), u32::from(*d & 31));
                let (r5, g6, b5) = ((r5 + (gr >> 3)).min(31), (g6 + (gg >> 2)).min(63), (b5 + (gb >> 3)).min(31));
                *d = (r5 << 11 | g6 << 5 | b5) as u16;
            }
        }
    }

    /// An axis-aligned quad with an axis-aligned texture: the GUI's usual
    /// case, drawn with fixed-point steps. False when the quad isn't one.
    #[optimize(speed)]
    fn rect(&mut self, q: &[HudVertex; 4], blend: Blend, clip: [i32; 4], screen: &mut [u16]) -> bool {
        let (xs, ys) = (q.map(|v| v.pos[0]), q.map(|v| v.pos[1]));
        let (x0, x1) = (xs.iter().cloned().fold(f32::MAX, f32::min), xs.iter().cloned().fold(f32::MIN, f32::max));
        let (y0, y1) = (ys.iter().cloned().fold(f32::MAX, f32::min), ys.iter().cloned().fold(f32::MIN, f32::max));
        // every corner on the box, u following x and v following y
        let corner = |x: f32, y: f32| q.iter().find(|v| v.pos[0] == x && v.pos[1] == y);
        let (Some(a), Some(b), Some(c), Some(d)) = (corner(x0, y0), corner(x1, y1), corner(x1, y0), corner(x0, y1)) else {
            return false;
        };
        if c.uv[0] != b.uv[0] || c.uv[1] != a.uv[1] || d.uv[0] != a.uv[0] || d.uv[1] != b.uv[1] {
            return false;
        }
        // one colour, or a vertical gradient (fillGradient): top row a == c, bottom row d == b
        if a.color != c.color || d.color != b.color {
            return false;
        }
        let gradient = a.color != b.color;
        let (px0, px1) = ((x0.round() as i32).max(clip[0]), (x1.round() as i32).min(clip[2]));
        let (py0, py1) = ((y0.round() as i32).max(clip[1]), (y1.round() as i32).min(clip[3]));
        if px0 >= px1 || py0 >= py1 || x1 <= x0 || y1 <= y0 {
            return true;
        }
        let color = a.color;
        let (ua, va, ub, vb) = (a.uv[0], a.uv[1], b.uv[0], b.uv[1]);
        let mid = ((ua + ub) * 0.5, (va + vb) * 0.5);
        let (aw, ah) = (self.aw as f32, self.ah as f32);
        let Some((img, r)) = self.source(mid.0, mid.1) else {
            return true;
        };
        // texel of the stored image at the first pixel centre, and per pixel, 16.16
        let (kx, ky) = (img.w as f32 / r[2], img.h as f32 / r[3]);
        let s = |u: f32| (u * aw - r[0]) * kx;
        let t = |v: f32| (v * ah - r[1]) * ky;
        let ds = (s(ub) - s(ua)) / (x1 - x0);
        let dt = (t(vb) - t(va)) / (y1 - y0);
        let s0 = s(ua) + (px0 as f32 + 0.5 - x0) * ds;
        let t0 = t(va) + (py0 as f32 + 0.5 - y0) * dt;
        let (fs, fds) = ((s0 * 65536.0) as i32, (ds * 65536.0) as i32);
        let (mut ft, fdt) = ((t0 * 65536.0) as i32, (dt * 65536.0) as i32);
        let (w, h) = (img.w as i32, img.h as i32);
        let mut tint = Tint::new(color);
        let (top, bottom) = (Tint::new(a.color), Tint::new(b.color));
        let span = (py1 - py0).max(1) as u32;
        for py in py0..py1 {
            if gradient {
                // the row's colour between top and bottom, in integers
                let k = (py - py0) as u32 * 256 / span;
                tint = Tint([0, 1, 2, 3].map(|i| (top.0[i] * (256 - k) + bottom.0[i] * k) >> 8));
            }
            let ty = (ft >> 16).clamp(0, h - 1) as usize;
            let row = img.row(ty);
            let out = &mut screen[py as usize * 320..py as usize * 320 + 320];
            let mut fx = fs;
            for px in px0..px1 {
                let texel = row[(fx >> 16).clamp(0, w - 1) as usize];
                put(&mut out[px as usize], tint.apply(texel), blend);
                fx += fds;
            }
            ft += fdt;
        }
        true
    }

    /// Any other triangle (rotated items, clipped polygons): barycentric, in floats.
    #[optimize(speed)]
    fn triangle(&mut self, t: &[HudVertex], blend: Blend, clip: [i32; 4], screen: &mut [u16]) {
        let [a, b, c] = [t[0], t[1], t[2]];
        let area = (b.pos[0] - a.pos[0]) * (c.pos[1] - a.pos[1]) - (c.pos[0] - a.pos[0]) * (b.pos[1] - a.pos[1]);
        if area.abs() < 1e-6 {
            return;
        }
        let xmin = (a.pos[0].min(b.pos[0]).min(c.pos[0]).floor() as i32).max(clip[0]);
        let xmax = (a.pos[0].max(b.pos[0]).max(c.pos[0]).ceil() as i32).min(clip[2]);
        let ymin = (a.pos[1].min(b.pos[1]).min(c.pos[1]).floor() as i32).max(clip[1]);
        let ymax = (a.pos[1].max(b.pos[1]).max(c.pos[1]).ceil() as i32).min(clip[3]);
        if xmin >= xmax || ymin >= ymax {
            return;
        }
        let mid = ((a.uv[0] + b.uv[0] + c.uv[0]) / 3.0, (a.uv[1] + b.uv[1] + c.uv[1]) / 3.0);
        let (aw, ah) = (self.aw as f32, self.ah as f32);
        let Some((img, r)) = self.source(mid.0, mid.1) else {
            return;
        };
        let (kx, ky) = (img.w as f32 / r[2], img.h as f32 / r[3]);
        let tint = [Tint::new(a.color), Tint::new(b.color), Tint::new(c.color)];
        for py in ymin..ymax {
            for px in xmin..xmax {
                let (x, y) = (px as f32 + 0.5, py as f32 + 0.5);
                let w0 = ((b.pos[0] - x) * (c.pos[1] - y) - (c.pos[0] - x) * (b.pos[1] - y)) / area;
                let w1 = ((c.pos[0] - x) * (a.pos[1] - y) - (a.pos[0] - x) * (c.pos[1] - y)) / area;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let u = a.uv[0] * w0 + b.uv[0] * w1 + c.uv[0] * w2;
                let v = a.uv[1] * w0 + b.uv[1] * w1 + c.uv[1] * w2;
                let sx = (((u * aw - r[0]) * kx) as i32).clamp(0, img.w as i32 - 1) as usize;
                let sy = (((v * ah - r[1]) * ky) as i32).clamp(0, img.h as i32 - 1) as usize;
                let texel = img.at(sx, sy);
                // the colour of the nearest corner (GUI triangles are flat-coloured)
                let k = if w0 >= w1 && w0 >= w2 { 0 } else if w1 >= w2 { 1 } else { 2 };
                put(&mut screen[py as usize * 320 + px as usize], tint[k].apply(texel), blend);
            }
        }
    }
}

fn same(a: &HudVertex, b: &HudVertex) -> bool {
    a.pos == b.pos && a.uv == b.uv && a.color == b.color
}

/// A vertex colour (`rgba` packs r in the low byte), multiplied into texels.
#[derive(Clone, Copy)]
struct Tint([u32; 4]);
impl Tint {
    fn new(c: u32) -> Self {
        Self([c & 255, c >> 8 & 255, c >> 16 & 255, c >> 24])
    }
    /// texel 0xAARRGGBB times the tint, as 0xAARRGGBB
    fn apply(self, t: u32) -> u32 {
        if self.0 == [255; 4] {
            return t;
        }
        // v * k / 255 without a division (the ARM9 has none): * 257 >> 16
        let m = |v: u32, k: u32| ((v * k + 128) * 257) >> 16;
        let a = m(t >> 24, self.0[3]);
        a << 24 | m(t >> 16 & 255, self.0[0]) << 16 | m(t >> 8 & 255, self.0[1]) << 8 | m(t & 255, self.0[2])
    }
}

/// Blends 0xAARRGGBB into an RGB565 pixel.
fn put(dst: &mut u16, c: u32, blend: Blend) {
    let a = c >> 24;
    if a == 0 {
        return;
    }
    let (sr, sg, sb) = (c >> 16 & 255, c >> 8 & 255, c & 255);
    if a == 255 && !matches!(blend, Blend::Additive | Blend::Invert) {
        *dst = ((sr >> 3) << 11 | (sg >> 2) << 5 | sb >> 3) as u16;
        return;
    }
    // no divisions on the calculator: 565 widened by bit copying, / 255 as * 257 >> 16
    let d = *dst as u32;
    let (r5, g6, b5) = (d >> 11, d >> 5 & 63, d & 31);
    let (dr, dg, db) = (r5 << 3 | r5 >> 2, g6 << 2 | g6 >> 4, b5 << 3 | b5 >> 2);
    let div255 = |v: u32| ((v + 128) * 257) >> 16;
    let (r, g, b) = match blend {
        Blend::Additive => ((dr + div255(sr * a)).min(255), (dg + div255(sg * a)).min(255), (db + div255(sb * a)).min(255)),
        // BlendFunction.INVERT: src * (1 - dst) + dst * (1 - src)
        Blend::Invert => {
            let inv = |s: u32, d: u32| div255(s * (255 - d) + d * (255 - s));
            (inv(sr, dr), inv(sg, dg), inv(sb, db))
        }
        _ => {
            let mix = |s: u32, d: u32| div255(s * a + d * (255 - a));
            (mix(sr, dr), mix(sg, dg), mix(sb, db))
        }
    };
    *dst = ((r >> 3) << 11 | (g >> 2) << 5 | b >> 3) as u16;
}
