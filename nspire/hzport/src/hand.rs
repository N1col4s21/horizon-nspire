//! The first-person hand, as `ItemInHandRenderer.renderArmWithItem` draws
//! it: the bare right arm when the hand is empty, the held item alone
//! otherwise, posed each frame by Horizon's own first_person.rs
//! (`player_arm_pose`, `item_pose`, the swing's `SwingState`, the equip
//! `HandHeights` and the turning lag `HandSway`), under the view bobbing
//! (`bobView`). The geometry is Horizon's, made on the PC
//! (nspire-hudprobe --hand: the player model's arm, each item as the item
//! renderer submits it in the right hand); its textures are the GUI pack's.
use crate::gui::Gui;
use crate::raster::hand_quad;
use horizon_motion_core::first_person::{
    Hand, HandHeights, HandSway, ItemPose, SwingAnimation, SwingState, equip_displacement, item_pose, player_arm_pose,
};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub const HAND_PACK: &str = "nspire-hand.pack";
const QUAD_BYTES: usize = 4 * 20 + 12 + 4 + 1;

/// A quad of the arm or an item, in its own space; texels of `tex`.
struct Quad {
    pos: [[f32; 3]; 4],
    st: [[f32; 2]; 4],
    tex: usize,
    /// which way the face looks (Horizon's face normal, model space)
    normal: [f32; 3],
    color: u32,
    cull: bool,
}

struct Model {
    quads: Vec<Quad>,
    /// textures: pixels, width, height
    texs: Vec<(Vec<u32>, usize, usize)>,
}

pub struct FirstPerson {
    file: std::fs::File,
    index: HashMap<String, (u32, u32)>,
    arm_raw: Vec<u8>,
    arm: Option<Model>,
    /// the held item's model, by item id
    held: Option<(String, Option<Model>)>,
    swing: SwingState,
    heights: HandHeights,
    sway: HandSway,
    last_item: Option<String>,
    /// entity models drawn in the world (the pack's "entity:..." entries)
    entities: HashMap<String, Option<Model>>,
    /// the hand as last drawn: what it was (item, pose, light) and its
    /// pixels (index, colour pairs). The same again draws them back: the hand
    /// is opaque over the world, so the screen is the same, without its
    /// perspective-correct texturing a pixel (1 frame in 10 on the calculator)
    cache: Option<(HandKey, Vec<u32>, usize)>,
}

#[derive(PartialEq)]
struct HandKey {
    item: Option<String>,
    m: [u32; 16],
    bright: u32,
    size: (usize, usize),
}

/// The pack's quads, their textures found by atlas position in the GUI pack.
fn model(bytes: &[u8], count: usize, gui: &mut Gui) -> Model {
    let (aw, ah) = gui.atlas_size();
    let mut texs: Vec<(Vec<u32>, usize, usize)> = Vec::new();
    let mut by_rect: HashMap<(u32, u32), (usize, [f32; 4])> = HashMap::new();
    let mut quads = Vec::with_capacity(count);
    for q in bytes.chunks_exact(QUAD_BYTES).take(count) {
        let f = |i: usize| f32::from_le_bytes(q[i * 4..i * 4 + 4].try_into().unwrap());
        let pos = [0, 1, 2, 3].map(|v| [f(v * 5), f(v * 5 + 1), f(v * 5 + 2)]);
        let uv = [0, 1, 2, 3].map(|v| [f(v * 5 + 3), f(v * 5 + 4)]);
        let normal = [f(20), f(21), f(22)];
        let color = u32::from_le_bytes(q[92..96].try_into().unwrap());
        let cull = q[96] & 1 != 0;
        // the sprite under the quad's middle
        let mid = [uv.iter().map(|t| t[0]).sum::<f32>() / 4.0, uv.iter().map(|t| t[1]).sum::<f32>() / 4.0];
        let Some((x, y, w, h, px, r)) = gui.texture_at(mid[0], mid[1]).map(|(w, h, px, r)| (r[0] as u32, r[1] as u32, w, h, px, r)) else {
            continue;
        };
        let (tex, r) = *by_rect.entry((x, y)).or_insert_with(|| {
            texs.push((px, w, h));
            (texs.len() - 1, r)
        });
        let (tw, th) = (texs[tex].1 as f32, texs[tex].2 as f32);
        let st = uv.map(|[u, v]| [(u * aw as f32 - r[0]) * tw / r[2], (v * ah as f32 - r[1]) * th / r[3]]);
        quads.push(Quad { pos, st, tex, normal, color, cull });
    }
    Model { quads, texs }
}

impl FirstPerson {
    pub fn load(root: &Path) -> Result<Self, crate::scene::Error> {
        // read at the held item's place: kept as it is (each item zlib'd in it)
        let mut file = std::fs::File::open(root.join(HAND_PACK))?;
        let mut head = [0u8; 12];
        file.read_exact(&mut head)?;
        if &head[..8] != b"HZHND004" {
            return Err("not a Horizon hand pack".into());
        }
        let arm_quads = u32::from_le_bytes(head[8..12].try_into().unwrap()) as usize;
        let mut arm_raw = vec![0u8; arm_quads * QUAD_BYTES];
        file.read_exact(&mut arm_raw)?;
        let mut b4 = [0u8; 4];
        file.read_exact(&mut b4)?;
        let n = u32::from_le_bytes(b4) as usize;
        let mut index = HashMap::with_capacity(n);
        let mut r = std::io::BufReader::new(&mut file);
        for _ in 0..n {
            let mut b2 = [0u8; 2];
            r.read_exact(&mut b2)?;
            let mut name = vec![0u8; u16::from_le_bytes(b2) as usize];
            r.read_exact(&mut name)?;
            let mut b8 = [0u8; 8];
            r.read_exact(&mut b8)?;
            let at = u32::from_le_bytes(b8[..4].try_into().unwrap());
            let len = u32::from_le_bytes(b8[4..].try_into().unwrap());
            index.insert(String::from_utf8_lossy(&name).into_owned(), (at, len));
        }
        drop(r);
        Ok(Self {
            file,
            index,
            arm_raw,
            arm: None,
            held: None,
            swing: SwingState::default(),
            heights: HandHeights::default(),
            sway: HandSway::default(),
            last_item: None,
            entities: HashMap::new(),
            cache: None,
        })
    }

    /// An entity model of the pack (`name`: "entity:arrow") placed in the
    /// world by `m` (model space to blocks), lit by `light`, into the image.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_entity(&mut self, name: &str, r: &mut crate::raster::Raster, cam: &crate::raster::Camera, gui: &mut Gui, m: glam::Mat4, origin: [f64; 3], light: u8, eye: [f64; 3]) {
        if !self.entities.contains_key(name) {
            let loaded = self.index.get(name).copied().and_then(|(at, len)| {
                let mut z = vec![0u8; len as usize];
                self.file.seek(SeekFrom::Start(u64::from(at))).ok()?;
                self.file.read_exact(&mut z).ok()?;
                let b = miniz_oxide::inflate::decompress_to_vec_zlib(&z).ok()?;
                let count = u32::from_le_bytes(b.get(..4)?.try_into().ok()?) as usize;
                Some(model(&b[4..], count, gui))
            });
            self.entities.insert(name.to_string(), loaded);
        }
        let Some(Some(model)) = self.entities.get(name) else { return };
        let level = (light >> 4).max(light & 15) as f32 / 15.0;
        let bright = 0.1 + 0.9 * level / (4.0 - 3.0 * level);
        // relative to `origin` in f32, then placed (keeps the precision far from 0)
        let to_eye = glam::Vec3::new((eye[0] - origin[0]) as f32, (eye[1] - origin[1]) as f32, (eye[2] - origin[2]) as f32);
        for q in &model.quads {
            let v = q.pos.map(|p| m.transform_point3(glam::Vec3::from(p)));
            let n = m.transform_vector3(glam::Vec3::from(q.normal)).normalize_or_zero();
            let centre = (v[0] + v[1] + v[2] + v[3]) * 0.25;
            // `entityCutout` culls faces turned away from the eye
            if q.cull && n.dot(to_eye - centre) <= 0.0 {
                continue;
            }
            let face = (0.6 + 0.4 * n.dot(glam::Vec3::new(0.2, 1.0, 0.7).normalize()).abs()).min(1.0);
            let k = |shift: u32| ((q.color >> shift & 255) as f32 * face * bright) as u32;
            let corners = v.map(|p| [origin[0] + f64::from(p.x), origin[1] + f64::from(p.y), origin[2] + f64::from(p.z)]);
            let (px, tw, th) = &model.texs[q.tex];
            r.model_quad(cam, corners, q.st, px, *tw, *th, [k(0), k(8), k(16)]);
        }
    }

    /// The swing's progress this frame (`getAttackAnim`), 0..1.
    pub fn attack(&self, partial: f32) -> f32 {
        self.swing.animation(partial)
    }
    /// `swing(InteractionHand.MAIN_HAND)`: breaking, or a click that did something.
    pub fn swing(&mut self) {
        self.swing.start_if_able(Hand::Main, SwingAnimation::DEFAULT, SwingAnimation::DEFAULT.duration);
    }

    /// One game tick: the swing, the hand lowering and rising again when the
    /// held item changes (`FirstPersonHandsAndItems.tick`), and the sway
    /// easing after the view (`LocalPlayer.applyInput`; pitch, yaw in degrees).
    pub fn tick(&mut self, item: Option<&str>, pitch: f32, yaw: f32) {
        self.swing.tick();
        self.sway.tick(pitch, yaw);
        let changed = self.last_item.as_deref() != item;
        self.last_item = item.map(str::to_string);
        self.heights.tick(false, 1.0, [changed, false]);
    }

    /// An item's model from the pack, read at its place.
    fn read_model(&mut self, item: &str, gui: &mut Gui) -> Option<Model> {
        let (at, len) = self.index.get(item).copied()?;
        let mut z = vec![0u8; len as usize];
        self.file.seek(SeekFrom::Start(u64::from(at))).ok()?;
        self.file.read_exact(&mut z).ok()?;
        let b = miniz_oxide::inflate::decompress_to_vec_zlib(&z).ok()?;
        let count = u32::from_le_bytes(b.get(..4)?.try_into().ok()?) as usize;
        Some(model(&b[4..], count, gui))
    }

    fn item_model(&mut self, item: &str, gui: &mut Gui) -> Option<&Model> {
        if self.held.as_ref().is_none_or(|(id, _)| id != item) {
            let mut loaded = self.read_model(item, gui);
            // A model drawn with textures the GUI pack doesn't hold (a block
            // entity's: chests, shulker boxes, banners, pots...) comes out
            // empty: the item's GUI icon instead, on a flat generated item's
            // shape (paper's quads, their texels read from the icon).
            if loaded.as_ref().is_none_or(|m| m.quads.is_empty())
                && let Some(icon) = crate::hud::icon_for(gui, item).and_then(|n| gui.sprite_pixels(&n))
                && let Some(mut flat) = self.read_model("minecraft:paper", gui)
            {
                let (iw, ih, px) = icon;
                for q in &mut flat.quads {
                    let (_, tw, th) = &flat.texs[q.tex];
                    let (sx, sy) = (iw as f32 / *tw as f32, ih as f32 / *th as f32);
                    q.st = q.st.map(|[u, v]| [u * sx, v * sy]);
                    q.tex = 0;
                }
                flat.texs = vec![(px, iw, ih)];
                loaded = Some(flat);
            }
            self.held = Some((item.to_string(), loaded));
        }
        self.held.as_ref().and_then(|(_, m)| m.as_ref())
    }

    /// The hand onto the `sw`x`sh` screen (after the world is presented, at
    /// its full resolution), lit as the block at the eyes, under the `bob`
    /// pose, the view at `pitch`, `yaw` (degrees). Returns the pixels drawn.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&mut self, screen: &mut [u16], sw: usize, sh: usize, gui: &mut Gui, item: Option<&str>, light: u8, partial: f32, bob: glam::Mat4, pitch: f32, yaw: f32, pose: Option<ItemPose>) -> usize {
        let attack = self.swing.animation(partial);
        let height = self.heights.interpolated(partial)[0];
        let inverse_height = equip_displacement(height, 1.0);
        // renderItemInHand: bobView, then renderHandsWithItems' sway
        let [sx, sy] = self.sway.rotation(partial, pitch, yaw);
        let view = bob * glam::Mat4::from_rotation_x(sx.to_radians()) * glam::Mat4::from_rotation_y(sy.to_radians());
        if self.arm.is_none() {
            let raw = std::mem::take(&mut self.arm_raw);
            self.arm = Some(model(&raw, raw.len() / QUAD_BYTES, gui));
        }
        let held = item.filter(|id| self.index.contains_key(*id) || crate::hud::icon_for(gui, id).is_some());
        if let Some(id) = held {
            self.item_model(id, gui);
        }
        // the brighter of sky and block light at the eyes (no day cycle yet)
        let level = (light >> 4).max(light & 15) as f32 / 15.0;
        let bright = 0.1 + 0.9 * level / (4.0 - 3.0 * level);
        // renderArmWithItem: the item in the hand, or the bare arm
        let (m, model) = match &self.held {
            Some((_, Some(model))) if held.is_some() => {
                // an item in use (a bow drawn, a potion drunk), else the swing
                let pose = pose.unwrap_or(ItemPose::Swing);
                (view * item_pose(false, inverse_height, attack, pose), Some(model))
            }
            _ => (view * player_arm_pose(false, inverse_height, attack), self.arm.as_ref()),
        };
        match model {
            Some(model) => {
                let key = HandKey { item: held.map(str::to_string), m: m.to_cols_array().map(f32::to_bits), bright: bright.to_bits(), size: (sw, sh) };
                if let Some((k, pixels, n)) = &self.cache
                    && *k == key
                {
                    for pair in pixels.chunks_exact(2) {
                        screen[pair[0] as usize] = pair[1] as u16;
                    }
                    return *n;
                }
                let mut pixels = self.cache.take().map(|(_, p, _)| p).unwrap_or_default();
                pixels.clear();
                let n = draw_models(screen, sw, sh, &[model], m, bright, Some(&mut pixels));
                self.cache = Some((key, pixels, n));
                n
            }
            None => 0,
        }
    }
}
/// Models' quads posed by `m` (view space: x right, y up, z towards the
/// viewer) into the rasterizer's camera space (1/256 block, z forward), far
/// quads first, faces turned away left out.
fn draw_models(screen: &mut [u16], sw: usize, sh: usize, models: &[&Model], m: glam::Mat4, bright: f32, mut rec: Option<&mut Vec<u32>>) -> usize {
    let mut order: Vec<(f32, usize, usize)> = models
        .iter()
        .enumerate()
        .flat_map(|(k, model)| {
            model.quads.iter().enumerate().map(move |(i, q)| (q.pos.iter().map(|p| m.transform_point3(glam::Vec3::from(*p)).z).sum::<f32>(), k, i))
        })
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut drawn = 0;
    for (_, k, i) in order {
        let model = models[k];
        let q = &model.quads[i];
        let v = q.pos.map(|v| m.transform_point3(glam::Vec3::from(v)));
        // back-face culling by Horizon's face normal (a flat item's back face
        // lies 1/16 behind its front: drawn, it shows beside it as a double)
        let n = m.transform_vector3(glam::Vec3::from(q.normal)).normalize_or_zero();
        let centre = (v[0] + v[1] + v[2] + v[3]) * 0.25;
        if q.cull && n.dot(centre) >= 0.0 {
            continue;
        }
        let p = v.map(|v| [(v.x * 256.0) as i32, (v.y * 256.0) as i32, (-v.z * 256.0) as i32]);
        // the face's shade (Lighting.setupFor3DItems' two lights, roughly: lit from up front)
        let face = (0.6 + 0.4 * n.dot(glam::Vec3::new(0.2, 1.0, 0.7).normalize()).abs()).min(1.0);
        let k = |shift: u32| ((q.color >> shift & 255) as f32 * face * bright) as u32;
        let (px, tw, th) = &model.texs[q.tex];
        drawn += hand_quad(screen, sw, sh, p, q.st, px, *tw, *th, [k(0), k(8), k(16)], rec.as_deref_mut());
    }
    drawn
}
