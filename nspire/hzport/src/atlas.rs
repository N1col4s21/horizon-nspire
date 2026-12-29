//! Horizon's sprite layers at 16x16 RGB565 with a 1-bit alpha mask, as
//! exported on the PC (nspire-renderprobe NSPIRE_ATLAS) from the layers
//! Horizon's RenderAssets builds; or each layer at 8x8 (`halve`: a quarter
//! of the memory, kinder to the CPU's cache), as the header says.

pub struct Atlas {
    pub layers: usize,
    /// texels a side: 16, or 8
    pub size: usize,
    /// layer * size² + y * size + x
    pub colors: Vec<u16>,
    /// layer * size²/8 + y * size/8 + x / 8, bit x % 8
    pub mask: Vec<u8>,
    pub translucent: Vec<bool>,
}

impl Atlas {
    pub fn parse(b: &[u8]) -> Result<Atlas, String> {
        if b.len() < 12 || &b[..4] != b"HZAT" {
            return Err("atlas: bad header".into());
        }
        let layers = u32::from_le_bytes(b[4..8].try_into().unwrap()) as usize;
        let size = u32::from_le_bytes(b[8..12].try_into().unwrap()) as usize;
        let (c, m) = (size * size * 2, size * size / 8);
        if !(size == 16 || size == 8) || b.len() != 12 + layers * (c + m + 1) {
            return Err("atlas: wrong size".into());
        }
        let body = &b[12..];
        let colors = body[..layers * c]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let mask = body[layers * c..layers * (c + m)].to_vec();
        let translucent = body[layers * (c + m)..].iter().map(|&t| t != 0).collect();
        Ok(Atlas {
            layers,
            size,
            colors,
            mask,
            translucent,
        })
    }
}

impl Atlas {
    /// Block Textures 8x8: the 16x16 layers halved in memory, as `halve`
    /// makes an 8x8 file (a quarter of the colours, an eighth of the mask).
    pub fn halve_in_place(&mut self) {
        if self.size != 16 {
            return;
        }
        let mut colors = Vec::with_capacity(self.layers * 64);
        let mut mask = Vec::with_capacity(self.layers * 8);
        for l in 0..self.layers {
            let px = &self.colors[l * 256..l * 256 + 256];
            let opaque = |x: usize, y: usize| self.mask[l * 32 + y * 2 + x / 8] >> (x % 8) & 1 != 0;
            for y in 0..8 {
                let mut row = 0u8;
                for x in 0..8 {
                    let cells = [(2 * x, 2 * y), (2 * x + 1, 2 * y), (2 * x, 2 * y + 1), (2 * x + 1, 2 * y + 1)];
                    let solid = cells.iter().filter(|&&(cx, cy)| opaque(cx, cy)).count();
                    let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
                    for &(cx, cy) in &cells {
                        if solid == 0 || opaque(cx, cy) {
                            let c = u32::from(px[cy * 16 + cx]);
                            r += c >> 11;
                            g += c >> 5 & 63;
                            b += c & 31;
                            n += 1;
                        }
                    }
                    colors.push((((r + n / 2) / n) << 11 | ((g + n / 2) / n) << 5 | (b + n / 2) / n) as u16);
                    if solid >= 2 {
                        row |= 1 << x;
                    }
                }
                mask.push(row);
            }
        }
        // the 16x16 copies go before the 8x8 ones are kept (one at a time in memory)
        self.colors = Vec::new();
        self.colors = colors;
        self.mask = mask;
        self.size = 8;
    }
}

/// A 16x16 atlas file at 8x8 (PC side, `hzport-pc --atlas8`): each texel the
/// mean of a 2x2 block, opaque where at least two of the four are.
pub fn halve(b: &[u8]) -> Result<Vec<u8>, String> {
    let a = Atlas::parse(b)?;
    if a.size != 16 {
        return Err("atlas: not 16x16".into());
    }
    let mut out = b[..8].to_vec();
    out.extend((8u32).to_le_bytes());
    let mut masks = Vec::with_capacity(a.layers * 8);
    for l in 0..a.layers {
        let px = &a.colors[l * 256..l * 256 + 256];
        let opaque = |x: usize, y: usize| a.mask[l * 32 + y * 2 + x / 8] >> (x % 8) & 1 != 0;
        let mut mrow = [0u8; 8];
        for y in 0..8 {
            for x in 0..8 {
                let cells = [(2 * x, 2 * y), (2 * x + 1, 2 * y), (2 * x, 2 * y + 1), (2 * x + 1, 2 * y + 1)];
                // the mean of the opaque ones (cutouts keep their colour at the edge)
                let solid: Vec<(usize, usize)> = cells.iter().copied().filter(|&(cx, cy)| opaque(cx, cy)).collect();
                let pick = if solid.is_empty() { cells.to_vec() } else { solid.clone() };
                let (mut r, mut g, mut bl) = (0u32, 0u32, 0u32);
                for &(cx, cy) in &pick {
                    let c = u32::from(px[cy * 16 + cx]);
                    r += c >> 11;
                    g += c >> 5 & 63;
                    bl += c & 31;
                }
                let n = pick.len() as u32;
                let c = ((r + n / 2) / n) << 11 | ((g + n / 2) / n) << 5 | (bl + n / 2) / n;
                out.extend((c as u16).to_le_bytes());
                if solid.len() >= 2 {
                    mrow[y] |= 1 << x;
                }
            }
        }
        masks.extend(mrow);
    }
    out.extend(masks);
    out.extend(a.translucent.iter().map(|&t| u8::from(t)));
    Ok(out)
}

/// The animated sprites (fire, water, lava, portals, ...): Horizon's
/// `SpriteAnimation`s as nspire-renderprobe exports them (`NSPIRE_ANIM`).
/// The frames stay on flash; each game tick the layers drawn lately get the
/// frame they show now written into the atlas (`SpriteContents.AnimationState
/// .drawToAtlas`: an interpolating animation mixes it with the next one).
pub const ANIMATIONS: &str = "nspire.anim";

struct Animation {
    layer: u32,
    offset: u32,
    /// runs of ticks showing one frame on its way to the next: frame, next, ticks
    runs: Vec<(u8, u8, u16)>,
    /// where the clip is: the run, and the tick in it
    at: (usize, u16),
    /// what the atlas holds of it: frame, next, thousandths (None: its first frame)
    shown: Option<(u8, u8, u16)>,
}

pub struct Animations {
    file: std::fs::File,
    list: Vec<Animation>,
}

const FRAME: usize = 512 + 32;

impl Animations {
    pub fn open(path: &std::path::Path) -> Option<Self> {
        use std::io::Read;
        let mut file = std::fs::File::open(path).ok()?;
        let mut head = [0u8; 8];
        file.read_exact(&mut head).ok()?;
        if &head[..4] != b"HZAN" {
            return None;
        }
        let n = u32::from_le_bytes(head[4..8].try_into().unwrap()) as usize;
        let mut list = Vec::with_capacity(n);
        for _ in 0..n {
            let mut e = [0u8; 20];
            file.read_exact(&mut e).ok()?;
            let u = |i: usize| u32::from_le_bytes(e[i..i + 4].try_into().unwrap());
            let mut runs = vec![0u8; u(16) as usize * 4];
            file.read_exact(&mut runs).ok()?;
            let runs = runs.chunks_exact(4).map(|r| (r[0], r[1], u16::from_le_bytes([r[2], r[3]]).max(1))).collect();
            list.push(Animation { layer: u(0), offset: u(12), runs, at: (0, 0), shown: None });
        }
        Some(Self { file, list })
    }

    /// One game tick: every clip a tick on; the layers in `used` (a bit a
    /// layer: those drawn since the last tick) shown as they are now.
    pub fn tick(&mut self, atlas: &mut Atlas, used: &[u8]) {
        use std::io::{Read, Seek, SeekFrom};
        for a in &mut self.list {
            if a.runs.is_empty() {
                continue;
            }
            a.at.1 += 1;
            if a.at.1 >= a.runs[a.at.0].2 {
                a.at = ((a.at.0 + 1) % a.runs.len(), 0);
            }
            let l = a.layer as usize;
            if l >= atlas.layers || used.get(l >> 3).is_none_or(|b| b >> (l & 7) & 1 == 0) {
                continue;
            }
            let (frame, next, len) = a.runs[a.at.0];
            let millis = if next != frame { (u32::from(a.at.1) * 1000 / u32::from(len)) as u16 } else { 0 };
            let now = (frame, if millis == 0 { frame } else { next }, millis);
            if a.shown == Some(now) {
                continue;
            }
            let mut read = |f: u8| -> Option<[u8; FRAME]> {
                let mut b = [0u8; FRAME];
                self.file.seek(SeekFrom::Start(u64::from(a.offset) + u64::from(f) * FRAME as u64)).ok()?;
                self.file.read_exact(&mut b).ok()?;
                Some(b)
            };
            let Some(first) = read(frame) else { continue };
            let second = if millis > 0 { read(next) } else { None };
            // the 16x16 picture: the frame, mixed towards the next by channel
            let mut px = [0u16; 256];
            for (i, p) in px.iter_mut().enumerate() {
                let c = u32::from(u16::from_le_bytes([first[i * 2], first[i * 2 + 1]]));
                *p = match &second {
                    Some(s) => {
                        let d = u32::from(u16::from_le_bytes([s[i * 2], s[i * 2 + 1]]));
                        let mix = |a: u32, b: u32| (a * (1000 - u32::from(millis)) + b * u32::from(millis)) / 1000;
                        (mix(c >> 11, d >> 11) << 11 | mix(c >> 5 & 63, d >> 5 & 63) << 5 | mix(c & 31, d & 31)) as u16
                    }
                    None => c as u16,
                };
            }
            let mask = &first[512..];
            if atlas.size == 16 {
                atlas.colors[l * 256..l * 256 + 256].copy_from_slice(&px);
                atlas.mask[l * 32..l * 32 + 32].copy_from_slice(mask);
            } else {
                // an 8x8 atlas: as `halve` makes its layers
                let opaque = |x: usize, y: usize| mask[y * 2 + x / 8] >> (x % 8) & 1 != 0;
                for y in 0..8 {
                    let mut row = 0u8;
                    for x in 0..8 {
                        let cells = [(2 * x, 2 * y), (2 * x + 1, 2 * y), (2 * x, 2 * y + 1), (2 * x + 1, 2 * y + 1)];
                        let solid = cells.iter().filter(|&&(cx, cy)| opaque(cx, cy)).count();
                        let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
                        for &(cx, cy) in &cells {
                            if solid == 0 || opaque(cx, cy) {
                                let c = u32::from(px[cy * 16 + cx]);
                                r += c >> 11;
                                g += c >> 5 & 63;
                                b += c & 31;
                                n += 1;
                            }
                        }
                        atlas.colors[l * 64 + y * 8 + x] = (((r + n / 2) / n) << 11 | ((g + n / 2) / n) << 5 | (b + n / 2) / n) as u16;
                        if solid >= 2 {
                            row |= 1 << x;
                        }
                    }
                    atlas.mask[l * 8 + y] = row;
                }
            }
            a.shown = Some(now);
        }
    }
}
