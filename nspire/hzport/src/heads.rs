//! Heads and skulls placed as blocks: Horizon's `SkullBlockRenderer` path of
//! horizon-client-render's block_entity_render.rs, as it is there: its skull
//! kinds (`classify`), `Kind::Skull`'s transform (on the floor turned by the
//! rotation segment, on a wall pushed back against it) and `draw_part` (the
//! cardinal light baked into the colour from each face's normal), with the
//! models from the mob pack and the mobs' textures. Their block has no model
//! of its own: without this a placed head was invisible.
use crate::mobs::MobTextures;
use crate::raster::{Camera, Raster};
use glam::{Mat4, Quat, Vec3};
use horizon_motion_core::mesher::Vertex;
use horizon_motion_core::mobs::Part;
use horizon_render_core::world::World;
use horizon_world::registry::{BlockRegistry, BlockStateId};
use std::collections::HashMap;

/// The head models (`minecraft:<name>#main`) the mob pack carries, in order.
pub const MODELS: [&str; 7] = ["skeleton_skull", "wither_skeleton_skull", "zombie_head", "creeper_head", "dragon_skull", "piglin_head", "player_head"];
/// Each model's texture (`SkullBlockRenderer.SKIN_BY_TYPE`; a player head
/// without a profile shows the default skin).
const TEXTURES: [&str; 7] = [
    "entity/skeleton/skeleton",
    "entity/skeleton/wither_skeleton",
    "entity/zombie/zombie",
    "entity/creeper/creeper",
    "entity/enderdragon/dragon",
    "entity/piglin/piglin",
    "entity/player/slim/steve",
];

#[derive(Clone, Copy)]
struct Kind {
    model: u8,
    /// on a wall: its `facing`; on the floor: None
    wall: Option<&'static str>,
    /// on the floor: the `rotation` property (16 steps of 22.5 degrees)
    segment: u8,
}

/// The other block entities' models, in the mob pack's order (mobs.rs
/// `EXTRA_MODELS` from `BLOCK_ENTITY_MODEL`).
const BE_CHEST: usize = 0;
const BE_SHULKER: usize = 3;
const BE_BANNER: usize = 4;
const BE_WALL_BANNER: usize = 6;
const BE_BELL: usize = 8;
const BE_POT_BASE: usize = 9;
const BE_POT_SIDES: usize = 10;
const BE_CONDUIT: usize = 11;

/// block_entity_render.rs `DYES`: names and diffuse colours.
const DYES: [(&str, u32); 16] = [
    ("white", 0xF9FFFE),
    ("orange", 0xF9801D),
    ("magenta", 0xC74EBD),
    ("light_blue", 0x3AB3DA),
    ("yellow", 0xFED83D),
    ("lime", 0x80C71F),
    ("pink", 0xF38BAA),
    ("gray", 0x474F52),
    ("light_gray", 0x9D9D97),
    ("cyan", 0x169C9C),
    ("purple", 0x8932B8),
    ("blue", 0x3C44AA),
    ("brown", 0x835432),
    ("green", 0x5E7C16),
    ("red", 0xB02E26),
    ("black", 0x1D1D21),
];

/// The block entities with a renderer of their own (block_entity_render.rs
/// `classify`'s kinds, but the heads and signs): without it the block drew nothing.
#[derive(Clone)]
enum BlockEntity {
    /// texture, 0 single / 1 left / 2 right, y rotation
    Chest(&'static str, u8, f32),
    Shulker(String, &'static str),
    /// dye colour, on a wall, angle
    Banner(u32, bool, f32),
    Bell,
    Pot(f32),
    Conduit,
    EndPortal,
    Lectern(f32),
}

fn clockwise(facing: &str) -> &'static str {
    match facing {
        "north" => "east",
        "east" => "south",
        "south" => "west",
        _ => "north",
    }
}

fn classify(name: &str, prop: &dyn Fn(&str) -> Option<String>) -> Option<BlockEntity> {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    let facing = || facing_of(&prop("facing").unwrap_or_default());
    let chest = |single: &'static str, left: &'static str, right: &'static str| {
        let part = match prop("type").as_deref() {
            Some("left") => 1,
            Some("right") => 2,
            _ => 0,
        };
        Some(BlockEntity::Chest([single, left, right][usize::from(part)], part, y_rot(facing())))
    };
    let unwaxed = name.strip_prefix("waxed_").unwrap_or(name);
    match unwaxed {
        "chest" => return chest("entity/chest/normal", "entity/chest/normal_left", "entity/chest/normal_right"),
        "trapped_chest" => return chest("entity/chest/trapped", "entity/chest/trapped_left", "entity/chest/trapped_right"),
        "ender_chest" => return chest("entity/chest/ender", "entity/chest/ender", "entity/chest/ender"),
        "copper_chest" => return chest("entity/chest/copper", "entity/chest/copper_left", "entity/chest/copper_right"),
        "exposed_copper_chest" => return chest("entity/chest/copper_exposed", "entity/chest/copper_exposed_left", "entity/chest/copper_exposed_right"),
        "weathered_copper_chest" => return chest("entity/chest/copper_weathered", "entity/chest/copper_weathered_left", "entity/chest/copper_weathered_right"),
        "oxidized_copper_chest" => return chest("entity/chest/copper_oxidized", "entity/chest/copper_oxidized_left", "entity/chest/copper_oxidized_right"),
        "shulker_box" => return Some(BlockEntity::Shulker("entity/shulker/shulker".into(), facing())),
        "bell" => return Some(BlockEntity::Bell),
        "decorated_pot" => return Some(BlockEntity::Pot(y_rot(facing()))),
        "conduit" => return Some(BlockEntity::Conduit),
        "end_portal" => return Some(BlockEntity::EndPortal),
        "lectern" if prop("has_book").as_deref() == Some("true") => return Some(BlockEntity::Lectern(y_rot(clockwise(facing())))),
        _ => {}
    }
    // longest dye names first ("light_gray" before "gray")
    let mut order: Vec<usize> = (0..16).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(DYES[i].0.len()));
    let (dye, rest) = order.into_iter().find_map(|i| name.strip_prefix(DYES[i].0).and_then(|r| r.strip_prefix('_')).map(|r| (i, r)))?;
    match rest {
        "shulker_box" => Some(BlockEntity::Shulker(format!("entity/shulker/shulker_{}", DYES[dye].0), facing())),
        "banner" => Some(BlockEntity::Banner(DYES[dye].1, false, prop("rotation").and_then(|r| r.parse::<f32>().ok()).unwrap_or(0.0) * 22.5)),
        "wall_banner" => Some(BlockEntity::Banner(DYES[dye].1, true, y_rot(facing()))),
        _ => None,
    }
}

/// `Direction.getRotation` (block_entity_render.rs `direction_rotation`).
fn direction_rotation(facing: &str) -> Quat {
    use std::f32::consts::PI;
    let xyz = |x: f32, y: f32, z: f32| Quat::from_euler(glam::EulerRot::XYZ, x, y, z);
    match facing {
        "down" => Quat::from_rotation_x(PI),
        "north" => xyz(PI / 2.0, 0.0, PI),
        "south" => Quat::from_rotation_x(PI / 2.0),
        "west" => xyz(PI / 2.0, 0.0, PI / 2.0),
        "east" => xyz(PI / 2.0, 0.0, -PI / 2.0),
        _ => Quat::IDENTITY,
    }
}

fn around(rotation: Mat4, pivot: Vec3) -> Mat4 {
    Mat4::from_translation(pivot) * rotation * Mat4::from_translation(-pivot)
}

/// A child part by name, anywhere below `part`.
fn child<'a>(part: &'a Part, name: &str) -> Option<&'a Part> {
    if part.name == name {
        return Some(part);
    }
    part.children.iter().find_map(|c| child(c, name))
}

/// The vertices from `from` on multiplied by an RGB tint (0xRRGGBB; the
/// colours are 0xAABBGGRR).
fn tint(out: &mut [Vertex], rgb: u32) {
    let (r, g, b) = (rgb >> 16 & 255, rgb >> 8 & 255, rgb & 255);
    for v in out {
        let c = v.color;
        let (cr, cg, cb) = (c & 255, c >> 8 & 255, c >> 16 & 255);
        v.color = (c & 0xFF00_0000) | (cb * b / 255) << 16 | (cg * g / 255) << 8 | (cr * r / 255);
    }
}

pub struct Heads {
    models: Vec<Part>,
    kinds: HashMap<u32, Kind>,
    /// the other block entities' models (`BE_*`) and states
    pub be_models: Vec<Part>,
    be_kinds: HashMap<u32, BlockEntity>,
    /// the heads in the loaded chunks
    list: Vec<([i32; 3], u32)>,
    /// the enchanting book's model (`BookModel`)
    pub book: Option<Part>,
    /// the enchanting table's states
    table_states: std::collections::HashSet<u32>,
    /// the enchanting tables in the loaded chunks, each with its book
    /// (`EnchantingTableBlockEntity`'s fields)
    tables: Vec<([i32; 3], horizon_render_core::block_entity_anim::EnchantingBook)>,
    /// `EnchantingTableBlockEntity.RANDOM`, shared by every table
    random: horizon_core::random::LegacyRandom,
}

/// `classify`'s skull names: the block's model index.
fn skull(base: &str) -> Option<u8> {
    Some(match base {
        "skeleton_skull" => 0,
        "wither_skeleton_skull" => 1,
        "zombie_head" => 2,
        "creeper_head" => 3,
        "dragon_head" => 4,
        "piglin_head" => 5,
        "player_head" => 6,
        _ => return None,
    })
}
fn y_rot(facing: &str) -> f32 {
    match facing {
        "west" => 90.0,
        "north" => 180.0,
        "east" => 270.0,
        _ => 0.0,
    }
}
fn opposite(facing: &str) -> &'static str {
    match facing {
        "north" => "south",
        "south" => "north",
        "west" => "east",
        "east" => "west",
        "up" => "down",
        _ => "up",
    }
}
fn step(facing: &str) -> [i32; 3] {
    match facing {
        "north" => [0, 0, -1],
        "south" => [0, 0, 1],
        "west" => [-1, 0, 0],
        "east" => [1, 0, 0],
        "up" => [0, 1, 0],
        _ => [0, -1, 0],
    }
}
fn facing_of(v: &str) -> &'static str {
    match v {
        "north" => "north",
        "south" => "south",
        "west" => "west",
        "east" => "east",
        "up" => "up",
        _ => "down",
    }
}

impl Heads {
    /// The head models, and which block states are heads (on the floor or a wall).
    pub fn new(models: Vec<Part>, registry: &BlockRegistry) -> Self {
        let mut kinds = HashMap::new();
        for id in 0..registry.len() as u32 {
            let Some(s) = registry.state(BlockStateId(id)) else { continue };
            let name = s.name.as_str().strip_prefix("minecraft:").unwrap_or(s.name.as_str());
            if !(name.ends_with("_skull") || name.ends_with("_head")) {
                continue;
            }
            let prop = |k: &str| s.properties.get(k).map(|v| v.to_string());
            if let Some(model) = skull(name) {
                let segment = prop("rotation").and_then(|r| r.parse().ok()).unwrap_or(0);
                kinds.insert(id, Kind { model, wall: None, segment });
            } else if name.contains("_wall_")
                && let Some(model) = skull(&name.replace("_wall_", "_"))
            {
                let facing = facing_of(&prop("facing").unwrap_or_default());
                kinds.insert(id, Kind { model, wall: Some(facing), segment: 0 });
            }
        }
        let table_states = (0..registry.len() as u32).filter(|&id| registry.state(BlockStateId(id)).is_some_and(|s| s.name.as_str() == "minecraft:enchanting_table")).collect();
        let mut be_kinds = HashMap::new();
        for id in 0..registry.len() as u32 {
            let Some(s) = registry.state(BlockStateId(id)) else { continue };
            let prop = |k: &str| s.properties.get(k).map(|v| v.to_string());
            if let Some(k) = classify(s.name.as_str(), &prop) {
                be_kinds.insert(id, k);
            }
        }
        Self { models, kinds, be_models: Vec::new(), be_kinds, list: Vec::new(), book: None, table_states, tables: Vec::new(), random: horizon_core::random::LegacyRandom::new(0x5E1E_C7ED) }
    }

    /// `EnchantingTableBlockEntity.bookAnimationTick` for every table: the
    /// book opens and turns to a player within 3 blocks, and turns its pages.
    pub fn tick(&mut self, feet: [f64; 3]) {
        let players = [feet];
        for (pos, book) in &mut self.tables {
            book.tick(*pos, &players, &mut self.random);
        }
    }

    /// A chunk came in: its heads.
    pub fn chunk_loaded(&mut self, world: &World, cx: i32, cz: i32) {
        let Some(chunk) = world.chunks.get(&(cx, cz)) else { return };
        let (kinds, tables, be) = (&self.kinds, &self.table_states, &self.be_kinds);
        for (s, section) in chunk.sections.iter().enumerate() {
            if !section.blocks.maybe_has(|id| kinds.contains_key(&id) || tables.contains(&id) || be.contains_key(&id)) {
                continue;
            }
            let y0 = chunk.min_y() + s as i32 * 16;
            for i in 0..4096 {
                let state = section.blocks.get(i);
                let at = [cx * 16 + (i & 15) as i32, y0 + (i >> 8) as i32, cz * 16 + (i >> 4 & 15) as i32];
                if kinds.contains_key(&state) || be.contains_key(&state) {
                    self.list.push((at, state));
                } else if tables.contains(&state) {
                    self.tables.push((at, Default::default()));
                }
            }
        }
    }
    pub fn chunk_unloaded(&mut self, cx: i32, cz: i32) {
        self.list.retain(|(p, _)| p[0].div_euclid(16) != cx || p[2].div_euclid(16) != cz);
        self.tables.retain(|(p, _)| p[0].div_euclid(16) != cx || p[2].div_euclid(16) != cz);
    }
    /// Blocks that changed: heads placed or broken there.
    pub fn changed(&mut self, world: &World, positions: &[[i32; 3]]) {
        for &p in positions {
            self.list.retain(|(c, _)| *c != p);
            let state = world.block(p[0], p[1], p[2]).0;
            if self.kinds.contains_key(&state) || self.be_kinds.contains_key(&state) {
                self.list.push((p, state));
            }
            let is_table = self.table_states.contains(&state);
            let had = self.tables.iter().any(|(c, _)| *c == p);
            if is_table && !had {
                self.tables.push((p, Default::default()));
            } else if !is_table && had {
                self.tables.retain(|(c, _)| *c != p);
            }
        }
    }

    /// The heads in view into `r` (`BlockEntityRenderer.render`'s skull kind).
    pub fn draw(&self, r: &mut Raster, cam: &Camera, world: &World, textures: &mut MobTextures, quads: &mut Vec<Vertex>, partial: f32) {
        let camera = glam::DVec3::new(f64::from(cam.x) / 256.0, f64::from(cam.y) / 256.0, f64::from(cam.z) / 256.0);
        let view = f64::from(r.view);
        for &(pos, state) in &self.list {
            if let Some(be) = self.be_kinds.get(&state) {
                let centre = glam::DVec3::new(f64::from(pos[0]) + 0.5, f64::from(pos[1]) + 0.5, f64::from(pos[2]) + 0.5);
                if centre.distance_squared(camera) > view * view || !r.sphere_in_view(cam, centre.to_array(), 1.2) {
                    continue;
                }
                let origin = (glam::DVec3::new(f64::from(pos[0]), f64::from(pos[1]), f64::from(pos[2])) - camera).as_vec3();
                let packed = world.light(pos[0], pos[1], pos[2]);
                quads.clear();
                self.block_entity(be, Mat4::from_translation(origin), packed, textures, quads);
                if quads.is_empty() {
                    continue;
                }
                let mut ids = Vec::new();
                crate::mobs::texture_ids(quads, &mut ids);
                textures.load(&ids);
                r.mob_quads(cam, quads, textures, false);
                continue;
            }
            let Some(kind) = self.kinds.get(&state) else { continue };
            let centre = glam::DVec3::new(f64::from(pos[0]) + 0.5, f64::from(pos[1]) + 0.5, f64::from(pos[2]) + 0.5);
            if centre.distance_squared(camera) > view * view || !r.sphere_in_view(cam, centre.to_array(), 0.9) {
                continue;
            }
            let Some(model) = self.models.get(usize::from(kind.model)) else { continue };
            let Some(rect) = textures.rect(TEXTURES[usize::from(kind.model)]) else { continue };
            let origin = (glam::DVec3::new(f64::from(pos[0]), f64::from(pos[1]), f64::from(pos[2])) - camera).as_vec3();
            let base = Mat4::from_translation(origin);
            let m = match kind.wall {
                Some(facing) => {
                    let s = step(facing);
                    base * Mat4::from_translation(Vec3::new(0.5 - s[0] as f32 * 0.25, 0.25, 0.5 - s[2] as f32 * 0.25))
                        * Mat4::from_rotation_y((-y_rot(opposite(facing))).to_radians())
                        * Mat4::from_scale(Vec3::new(-1.0, -1.0, 1.0))
                }
                None => {
                    base * Mat4::from_translation(Vec3::new(0.5, 0.0, 0.5))
                        * Mat4::from_rotation_y((-(f32::from(kind.segment) * 22.5)).to_radians())
                        * Mat4::from_scale(Vec3::new(-1.0, -1.0, 1.0))
                }
            };
            // SkullBlockEntity.getAnimation at rest (no redstone power): the
            // dragon's jaw and the piglin's ears at the animation's start
            let t = 0.0f32;
            let anim = |name: &str, p: &mut [f32; 9]| match name {
                "jaw" => p[3] = (f64::from(t * std::f32::consts::PI * 0.2).sin() + 1.0) as f32 * 0.2,
                "left_ear" => p[5] = -((f64::from(t * std::f32::consts::PI * 0.2 * 1.2).cos() + 2.5) as f32) * 0.2,
                "right_ear" => p[5] = (f64::from(t * std::f32::consts::PI * 0.2).cos() + 2.5) as f32 * 0.2,
                _ => {}
            };
            let packed = world.light(pos[0], pos[1], pos[2]);
            let light = (u32::from(packed >> 4) * 16) | ((u32::from(packed & 15) * 16) << 8);
            quads.clear();
            draw_part(model, m, &anim, rect, light, quads);
            let mut ids = Vec::new();
            crate::mobs::texture_ids(quads, &mut ids);
            textures.load(&ids);
            r.mob_quads(cam, quads, textures, false);
        }
        // the enchanting tables' books (EnchantTableRenderer.submit)
        let (Some(book), Some(rect)) = (self.book.as_ref(), textures.rect(BOOK_TEXTURE)) else { return };
        for (pos, state) in &self.tables {
            let centre = glam::DVec3::new(f64::from(pos[0]) + 0.5, f64::from(pos[1]) + 1.0, f64::from(pos[2]) + 0.5);
            if centre.distance_squared(camera) > view * view || !r.sphere_in_view(cam, centre.to_array(), 0.9) {
                continue;
            }
            let b = state.render(partial);
            let origin = (glam::DVec3::new(f64::from(pos[0]), f64::from(pos[1]), f64::from(pos[2])) - camera).as_vec3();
            let m = Mat4::from_translation(origin)
                * Mat4::from_translation(Vec3::new(0.5, 0.75, 0.5))
                * Mat4::from_translation(Vec3::new(0.0, 0.1 + (b.time * 0.1).sin() * 0.01, 0.0))
                * Mat4::from_rotation_y(-b.y_rot)
                * Mat4::from_rotation_z(80f32.to_radians());
            let packed = world.light(pos[0], pos[1] + 1, pos[2]);
            let light = (u32::from(packed >> 4) * 16) | ((u32::from(packed & 15) * 16) << 8);
            quads.clear();
            draw_part(book, m, &book_pose(b.openness, b.page_flip1, b.page_flip2), rect, light, quads);
            cull_back(quads);
            let mut ids = Vec::new();
            crate::mobs::texture_ids(quads, &mut ids);
            textures.load(&ids);
            r.mob_quads(cam, quads, textures, false);
        }
    }
}

impl Heads {
    /// One block entity's quads under `base` (the block's corner): its
    /// `render_one` transform, closed and at rest (chest lids shut, shulker
    /// boxes closed, banners still, the conduit's shell, bells not ringing).
    fn block_entity(&self, be: &BlockEntity, base: Mat4, packed: u8, textures: &mut MobTextures, out: &mut Vec<Vertex>) {
        use std::f32::consts::PI;
        let light = (u32::from(packed >> 4) * 16) | ((u32::from(packed & 15) * 16) << 8);
        let none = |_: &str, _: &mut [f32; 9]| {};
        let model = |i: usize| self.be_models.get(i);
        match be {
            BlockEntity::Chest(texture, part, y) => {
                let (Some(m), Some(rect)) = (model(BE_CHEST + usize::from(*part)), textures.rect(texture)) else { return };
                let at = base * around(Mat4::from_rotation_y((-y).to_radians()), Vec3::new(0.5, 0.0, 0.5));
                // ChestLidController at rest: the lid shut (`chest_lid_x_rot(0)`)
                draw_part(m, at, &none, rect, light, out);
            }
            BlockEntity::Shulker(texture, facing) => {
                let (Some(m), Some(rect)) = (model(BE_SHULKER), textures.rect(texture)) else { return };
                let at = base
                    * Mat4::from_translation(Vec3::splat(0.5))
                    * Mat4::from_scale(Vec3::splat(0.9995))
                    * Mat4::from_quat(direction_rotation(facing))
                    * Mat4::from_scale(Vec3::new(1.0, -1.0, -1.0))
                    * Mat4::from_translation(Vec3::new(0.0, -1.0, 0.0));
                // ShulkerBoxModel.setupAnim(0): the lid down
                let lid = |name: &str, p: &mut [f32; 9]| {
                    if name == "lid" {
                        p[0] = 0.0;
                        p[1] = 24.0;
                        p[2] = 0.0;
                        p[4] = 0.0;
                    }
                };
                draw_part(m, at, &lid, rect, light, out);
            }
            BlockEntity::Banner(colour, wall, angle) => {
                let i = if *wall { BE_WALL_BANNER } else { BE_BANNER };
                let (Some(main), Some(flag)) = (model(i), model(i + 1)) else { return };
                let at = base * Mat4::from_translation(Vec3::new(0.5, 0.0, 0.5)) * Mat4::from_rotation_y((-angle).to_radians()) * Mat4::from_scale(Vec3::new(2.0 / 3.0, -2.0 / 3.0, -2.0 / 3.0));
                let still = |name: &str, p: &mut [f32; 9]| {
                    if name == "flag" {
                        p[3] = (-0.0125 + 0.01) * PI;
                    }
                };
                if let Some(rect) = textures.rect("entity/banner/banner_base") {
                    draw_part(main, at, &none, rect, light, out);
                    draw_part(flag, at, &still, rect, light, out);
                }
                // BannerRenderer.submitPatterns: the base layer in the dye colour
                if let Some(rect) = textures.rect("entity/banner/base") {
                    let from = out.len();
                    draw_part(flag, at, &still, rect, light, out);
                    tint(&mut out[from..], *colour);
                }
            }
            BlockEntity::Bell => {
                let (Some(m), Some(rect)) = (model(BE_BELL), textures.rect("entity/bell/bell_body")) else { return };
                draw_part(m, base, &none, rect, light, out);
            }
            BlockEntity::Pot(y) => {
                let (Some(pot), Some(sides)) = (model(BE_POT_BASE), model(BE_POT_SIDES)) else { return };
                let at = base * around(Mat4::from_rotation_y((180.0 - y).to_radians()), Vec3::splat(0.5));
                if let Some(rect) = textures.rect("entity/decorated_pot/decorated_pot_base") {
                    draw_part(pot, at, &none, rect, light, out);
                }
                // no sherds kept: the blank side on all four
                if let Some(rect) = textures.rect("entity/decorated_pot/decorated_pot_side") {
                    for side in ["back", "left", "right", "front"] {
                        if let Some(part) = child(sides, side) {
                            draw_part(part, at, &none, rect, light, out);
                        }
                    }
                }
            }
            BlockEntity::Conduit => {
                let (Some(m), Some(rect)) = (model(BE_CONDUIT), textures.rect("entity/conduit/base")) else { return };
                draw_part(m, base * Mat4::from_translation(Vec3::splat(0.5)), &none, rect, light, out);
            }
            BlockEntity::Lectern(y) => {
                let (Some(book), Some(rect)) = (self.book.as_ref(), textures.rect(BOOK_TEXTURE)) else { return };
                let at = base
                    * Mat4::from_translation(Vec3::new(0.5, 1.0625, 0.5))
                    * Mat4::from_rotation_y((-y).to_radians())
                    * Mat4::from_rotation_z(67.5f32.to_radians())
                    * Mat4::from_translation(Vec3::new(0.0, -0.125, 0.0));
                // LecternRenderer.BOOK_STATE = forAnimation(0, 0.1, 0.9, 1.2)
                draw_part(book, at, &book_pose(1.25 * 1.2, 0.1, 0.9), rect, light, out);
            }
            BlockEntity::EndPortal => {
                // TheEndPortalRenderer: the top and bottom of a 6/16..12/16 slab,
                // its starfield as the end portal texture, unlit
                let Some(rect) = textures.rect("entity/end_portal/end_portal") else { return };
                for (y, flip) in [(0.75f32, false), (0.375, true)] {
                    let corners = [[0.0, y, 0.0], [0.0, y, 1.0], [1.0, y, 1.0], [1.0, y, 0.0]];
                    let uv = [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]];
                    let order: [usize; 4] = if flip { [3, 2, 1, 0] } else { [0, 1, 2, 3] };
                    for i in order {
                        let p = base.transform_point3(Vec3::from(corners[i]));
                        out.push(Vertex {
                            normal: [0; 4],
                            pos: p.to_array(),
                            uv: [rect[0] + (rect[2] - rect[0]) * uv[i][0], rect[1] + (rect[3] - rect[1]) * uv[i][1]],
                            layer: 0,
                            color: 0xFFFF_FFFF,
                            light: 0xF0F0,
                            glint_uv: [0.0, 0.0],
                        });
                    }
                }
            }
        }
    }
}

/// block_entity_render.rs's `draw_part`: `ModelPart.render` (translate by
/// pose / 16, rotate ZYX, scale; children inherit) with the colour lit by the
/// face's own normal (`minecraft_mix_light`, the overworld's two lights).
fn draw_part(part: &Part, parent: Mat4, adjust: &dyn Fn(&str, &mut [f32; 9]), rect: [f32; 4], light: u32, out: &mut Vec<Vertex>) {
    let mut p = part.pose;
    adjust(&part.name, &mut p);
    let m = parent
        * Mat4::from_translation(Vec3::new(p[0], p[1], p[2]) / 16.0)
        * Mat4::from_quat(Quat::from_euler(glam::EulerRot::ZYX, p[5], p[4], p[3]))
        * Mat4::from_scale(Vec3::new(p[6], p[7], p[8]));
    let l0 = Vec3::new(0.2, 1.0, -0.7).normalize();
    let l1 = Vec3::new(-0.2, 1.0, 0.7).normalize();
    for poly in &part.polygons {
        let pos = poly.vertices.map(|v| m.transform_point3(Vec3::new(v[0], v[1], v[2]) / 16.0));
        let normal = (pos[1] - pos[0]).cross(pos[2] - pos[0]).normalize_or_zero();
        let normal = if normal == Vec3::ZERO { (pos[2] - pos[1]).cross(pos[3] - pos[1]).normalize_or(Vec3::Y) } else { normal };
        let brightness = ((l0.dot(normal).max(0.0) + l1.dot(normal).max(0.0)) * 0.6 + 0.4).min(1.0);
        let c = (255.0 * brightness) as u32;
        let color = 255 << 24 | c << 16 | c << 8 | c;
        for (v, position) in poly.vertices.iter().zip(pos) {
            out.push(Vertex {
                normal: [0; 4],
                pos: position.to_array(),
                uv: [rect[0] + (rect[2] - rect[0]) * v[3], rect[1] + (rect[3] - rect[1]) * v[4]],
                layer: 0,
                color,
                light,
                glint_uv: [0.0, 0.0],
            });
        }
    }
    for c in &part.children {
        draw_part(c, m, adjust, rect, light, out);
    }
}

/// BookModel's pose (`BookModel.setupAnim` for `BookModel.State`): the
/// covers opened by `openness`, the two turning pages at `flip1`, `flip2`.
pub fn book_pose(openness: f32, flip1: f32, flip2: f32) -> impl Fn(&str, &mut [f32; 9]) {
    use std::f32::consts::PI;
    move |name: &str, p: &mut [f32; 9]| match name {
        "left_lid" => p[4] = PI + openness,
        "right_lid" => p[4] = -openness,
        "left_pages" => {
            p[4] = openness;
            p[0] = openness.sin();
        }
        "right_pages" => {
            p[4] = -openness;
            p[0] = openness.sin();
        }
        "flip_page1" => {
            p[4] = openness - openness * 2.0 * flip1;
            p[0] = openness.sin();
        }
        "flip_page2" => {
            p[4] = openness - openness * 2.0 * flip2;
            p[0] = openness.sin();
        }
        _ => {}
    }
}

/// The book texture.
pub const BOOK_TEXTURE: &str = "entity/enchantment/enchanting_table_book";

/// `EnchantmentScreen.extractBook` (item_render/gui.rs `draw_enchanting_book`):
/// the book in the 38x31 box at (`x0`, `y0`) of the 320x240 `screen`, `open`
/// (0 to 1), its pages turned by `flip`, drawn straight into the pixels
/// (the GUI batch has no 3D models).
#[allow(clippy::too_many_arguments)]
pub fn draw_gui_book(model: &Part, textures: &mut MobTextures, screen: &mut [u16], x0: f32, y0: f32, open: f32, flip: f32) {
    use std::f32::consts::PI;
    let Some(rect) = textures.rect(BOOK_TEXTURE) else { return };
    // enchanting_book_pose
    let closed = 1.0 - open;
    let pose = Mat4::from_translation(Vec3::new(x0 + 19.0, y0 + 17.0, 0.0))
        * Mat4::from_scale(Vec3::new(40.0, 40.0, -40.0))
        * Mat4::from_rotation_y(PI)
        * Mat4::from_rotation_x(25f32.to_radians())
        * Mat4::from_translation(Vec3::new(closed * 0.2, closed * 0.1, closed * 0.25))
        * Mat4::from_rotation_y((-closed * 90.0 - 90.0).to_radians())
        * Mat4::from_rotation_x(PI);
    // enchanting_book_pages
    let page = |offset: f32| {
        let x = flip + offset;
        ((x - x.floor()) * 1.6 - 0.3).clamp(0.0, 1.0)
    };
    let mut quads = Vec::new();
    draw_part(model, pose, &book_pose(1.25 * open, page(0.25), page(0.75)), rect, 0xF0F0, &mut quads);
    let mut ids = Vec::new();
    crate::mobs::texture_ids(&quads, &mut ids);
    textures.load(&ids);
    // the box's pixels, nearest face first
    let (bx0, by0, bx1, by1) = (x0.floor().max(0.0) as i32, y0.floor().max(0.0) as i32, (x0 + 38.0).min(320.0) as i32, (y0 + 31.0).min(240.0) as i32);
    let (bw, bh) = ((bx1 - bx0).max(0) as usize, (by1 - by0).max(0) as usize);
    let mut depth = vec![f32::NEG_INFINITY; bw * bh];
    for q in quads.chunks_exact(4) {
        let id = (q[0].uv[1] / 2.0).floor();
        let Some(tex) = textures.get(id as u32) else { continue };
        let k = (q[0].color & 255) as u32;
        for tri in [[0, 1, 2], [0, 2, 3]] {
            let v = tri.map(|i| (q[i].pos, [q[i].uv[0], q[i].uv[1] - 2.0 * id]));
            let area = (v[1].0[0] - v[0].0[0]) * (v[2].0[1] - v[0].0[1]) - (v[2].0[0] - v[0].0[0]) * (v[1].0[1] - v[0].0[1]);
            // the book's render type culls back faces (its covers and pages
            // lie against each other: drawn both ways they fight)
            if area.abs() < 1e-6 || area * gui_cull_sign() < 0.0 {
                continue;
            }
            let minx = v.iter().map(|p| p.0[0]).fold(f32::MAX, f32::min).floor().max(bx0 as f32) as i32;
            let maxx = v.iter().map(|p| p.0[0]).fold(f32::MIN, f32::max).ceil().min(bx1 as f32 - 1.0) as i32;
            let miny = v.iter().map(|p| p.0[1]).fold(f32::MAX, f32::min).floor().max(by0 as f32) as i32;
            let maxy = v.iter().map(|p| p.0[1]).fold(f32::MIN, f32::max).ceil().min(by1 as f32 - 1.0) as i32;
            for py in miny..=maxy {
                for px in minx..=maxx {
                    let (sx, sy) = (px as f32 + 0.5, py as f32 + 0.5);
                    let w0 = ((v[1].0[0] - sx) * (v[2].0[1] - sy) - (v[2].0[0] - sx) * (v[1].0[1] - sy)) / area;
                    let w1 = ((v[2].0[0] - sx) * (v[0].0[1] - sy) - (v[0].0[0] - sx) * (v[2].0[1] - sy)) / area;
                    let w2 = 1.0 - w0 - w1;
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                        continue;
                    }
                    let z = w0 * v[0].0[2] + w1 * v[1].0[2] + w2 * v[2].0[2];
                    let d = (py - by0) as usize * bw + (px - bx0) as usize;
                    if z <= depth[d] {
                        continue;
                    }
                    let u = w0 * v[0].1[0] + w1 * v[1].1[0] + w2 * v[2].1[0];
                    let t = w0 * v[0].1[1] + w1 * v[1].1[1] + w2 * v[2].1[1];
                    let tx = ((u * tex.w as f32) as usize).min(tex.w - 1);
                    let ty = ((t * tex.h as f32) as usize).min(tex.h - 1);
                    let ti = ty * tex.w + tx;
                    if tex.alpha.is_some_and(|a| a[ti] < 128) {
                        continue;
                    }
                    depth[d] = z;
                    let c = u32::from(tex.rgb[ti]);
                    let (r, g, b) = ((c >> 11) * k / 255, (c >> 5 & 63) * k / 255, (c & 31) * k / 255);
                    screen[py as usize * 320 + px as usize] = (r << 11 | g << 5 | b) as u16;
                }
            }
        }
    }
}

/// Mob quads (`render::draw`'s, in screen pixels, z towards the viewer)
/// filled into `screen` within the box, depth-tested among themselves; each
/// vertex colour tints its texels (0xAABBGGRR).
pub fn fill_gui_quads(quads: &[Vertex], textures: &mut MobTextures, screen: &mut [u16], bx: [i32; 4]) {
    let mut ids = Vec::new();
    crate::mobs::texture_ids(quads, &mut ids);
    textures.load(&ids);
    let (bx0, by0, bx1, by1) = (bx[0].max(0), bx[1].max(0), bx[2].min(320), bx[3].min(240));
    let (bw, bh) = ((bx1 - bx0).max(0) as usize, (by1 - by0).max(0) as usize);
    if bw == 0 || bh == 0 {
        return;
    }
    let mut depth = vec![f32::NEG_INFINITY; bw * bh];
    for q in quads.chunks_exact(4) {
        let id = (q[0].uv[1] / 2.0).floor();
        let Some(tex) = textures.get(id as u32) else { continue };
        let c = q[0].color;
        // (the vertex colour is 0xAABBGGRR)
        let (kr, kg, kb) = (c & 255, c >> 8 & 255, c >> 16 & 255);
        for tri in [[0, 1, 2], [0, 2, 3]] {
            let v = tri.map(|i| (q[i].pos, [q[i].uv[0], q[i].uv[1] - 2.0 * id]));
            let area = (v[1].0[0] - v[0].0[0]) * (v[2].0[1] - v[0].0[1]) - (v[2].0[0] - v[0].0[0]) * (v[1].0[1] - v[0].0[1]);
            if area.abs() < 1e-6 {
                continue;
            }
            let minx = v.iter().map(|p| p.0[0]).fold(f32::MAX, f32::min).floor().max(bx0 as f32) as i32;
            let maxx = v.iter().map(|p| p.0[0]).fold(f32::MIN, f32::max).ceil().min(bx1 as f32 - 1.0) as i32;
            let miny = v.iter().map(|p| p.0[1]).fold(f32::MAX, f32::min).floor().max(by0 as f32) as i32;
            let maxy = v.iter().map(|p| p.0[1]).fold(f32::MIN, f32::max).ceil().min(by1 as f32 - 1.0) as i32;
            for py in miny..=maxy {
                for px in minx..=maxx {
                    let (sx, sy) = (px as f32 + 0.5, py as f32 + 0.5);
                    let w0 = ((v[1].0[0] - sx) * (v[2].0[1] - sy) - (v[2].0[0] - sx) * (v[1].0[1] - sy)) / area;
                    let w1 = ((v[2].0[0] - sx) * (v[0].0[1] - sy) - (v[0].0[0] - sx) * (v[2].0[1] - sy)) / area;
                    let w2 = 1.0 - w0 - w1;
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                        continue;
                    }
                    let z = w0 * v[0].0[2] + w1 * v[1].0[2] + w2 * v[2].0[2];
                    let d = (py - by0) as usize * bw + (px - bx0) as usize;
                    // the nearer wins (larger z); a later layer at the same
                    // depth too: armour over skin
                    if z < depth[d] {
                        continue;
                    }
                    let u = w0 * v[0].1[0] + w1 * v[1].1[0] + w2 * v[2].1[0];
                    let t = w0 * v[0].1[1] + w1 * v[1].1[1] + w2 * v[2].1[1];
                    let tx = ((u * tex.w as f32) as usize).min(tex.w - 1);
                    let ty = ((t * tex.h as f32) as usize).min(tex.h - 1);
                    let ti = ty * tex.w + tx;
                    if tex.alpha.is_some_and(|a| a[ti] < 128) {
                        continue;
                    }
                    depth[d] = z;
                    let c = u32::from(tex.rgb[ti]);
                    let (r, g, b) = ((c >> 11) * kr / 255, (c >> 5 & 63) * kg / 255, (c & 31) * kb / 255);
                    screen[py as usize * 320 + px as usize] = (r << 11 | g << 5 | b) as u16;
                }
            }
        }
    }
}

/// `InventoryScreen.renderEntityInInventoryFollowsMouse`: the player (the
/// default skin, Steve) standing in the box `[x0, y0, x1, y1]` at `scale`
/// pixels a block, turned towards `look` (the pointer) as there: body
/// `atan(dx / 40) * 20`, head twice that and pitched `atan(dy / 40) * 20`;
/// with the worn armour (`HumanoidArmorLayer`, the asset by the item's
/// material) and an elytra on the back (`WingsLayer`). `models`: the player,
/// its helmet, chestplate, leggings and boots layers, the elytra.
pub fn draw_gui_player(models: &[Part], textures: &mut MobTextures, screen: &mut [u16], bx: [f32; 4], scale: f32, look: (f32, f32), armor: &[Option<horizon_motion_core::items::ItemStack>; 4]) {
    use horizon_motion_core::mobs::{anim::Poses, render};
    let Some(model) = models.first() else { return };
    let Some(skin) = textures.rect("entity/player/wide/steve") else { return };
    // `renderEntityInInventoryFollowsMouse`: the box's centre, the feet
    // half the player's height (1.8) and 0.0625 below it
    let cx = (bx[0] + bx[2]) / 2.0;
    let centre_y = (bx[1] + bx[3]) / 2.0;
    let bottom = centre_y + (0.9 + 0.0625) * scale;
    let angle_x = ((cx - look.0) / 40.0).atan();
    let angle_y = ((centre_y - look.1) / 40.0).atan();
    let body = angle_x * 20.0;
    let head_yaw = angle_x * 40.0 - body;
    let head_pitch = -angle_y * 20.0;
    // screen pixels from model space: x right, y down the screen, z to the viewer
    let base = Mat4::from_translation(Vec3::new(cx, bottom, 0.0))
        * Mat4::from_scale(Vec3::new(scale, scale, scale))
        * Mat4::from_rotation_y((-body).to_radians())
        * Mat4::from_scale(Vec3::new(-1.0, 1.0, -1.0))
        // `PlayerRenderer.scale`: the player at 15/16
        * Mat4::from_scale(Vec3::splat(0.9375))
        * Mat4::from_translation(Vec3::new(0.0, -1.501, 0.0));
    let mut poses = Poses::new(model);
    if poses.has("head") {
        let h = poses.get("head");
        h[3] = head_pitch.to_radians();
        h[4] = head_yaw.to_radians();
    }
    let mut quads = Vec::new();
    render::draw(model, base, &poses, skin, 0xFFFF_FFFF, 0xF0F0, 0, &mut quads);
    for (k, layer) in ["helmet", "chestplate", "leggings", "boots"].into_iter().enumerate() {
        let Some(stack) = &armor[k] else { continue };
        let Some(part) = models.get(1 + k) else { continue };
        let Some(material) = stack.item.strip_prefix("minecraft:").and_then(|n| n.strip_suffix(&format!("_{layer}"))) else { continue };
        let asset = match material {
            "golden" => "gold",
            "turtle" => "turtle_scute",
            other => other,
        };
        let folder = if layer == "leggings" { "humanoid_leggings" } else { "humanoid" };
        // `HumanoidModel.copyPropertiesTo`: the armour's parts where the
        // player's are (its own defaults sit lower)
        let mut lp = Poses::new(part);
        for name in ["head", "hat", "body", "right_arm", "left_arm", "right_leg", "left_leg"] {
            if lp.has(name) && poses.has(name) {
                let from = *poses.get(name);
                let to = lp.get(name);
                to[..6].copy_from_slice(&from[..6]);
            }
        }
        let tint = if asset == "leather" { render::armor_tint(Some(0xA06540), Some(stack)) } else { 0xFFFF_FFFF };
        if let Some(uv) = textures.rect(&format!("entity/equipment/{folder}/{asset}")) {
            render::draw(part, base, &lp, uv, tint, 0xF0F0, 0, &mut quads);
        }
        if asset == "leather"
            && let Some(uv) = textures.rect(&format!("entity/equipment/{folder}/leather_overlay"))
        {
            render::draw(part, base, &lp, uv, 0xFFFF_FFFF, 0xF0F0, 0, &mut quads);
        }
    }
    // the elytra on the chest: `WingsLayer` (0.125 back)
    if armor[1].as_ref().is_some_and(|s| &*s.item == "minecraft:elytra")
        && let (Some(wings), Some(uv)) = (models.get(5), textures.rect("entity/equipment/wings/elytra"))
    {
        render::draw(wings, base * Mat4::from_translation(Vec3::new(0.0, 0.0, 0.125)), &Poses::new(wings), uv, 0xFFFF_FFFF, 0xF0F0, 0, &mut quads);
    }
    fill_gui_quads(&quads, textures, screen, [bx[0] as i32, bx[1] as i32, bx[2] as i32, bx[3] as i32]);
}

/// The 2D winding the screen's book keeps (its pose mirrors z: the front
/// faces wind this way on the screen).
fn gui_cull_sign() -> f32 {
    -1.0
}

/// The book's quads facing away from the camera (at the origin) dropped:
/// `RenderTypes.entitySolid` culls back faces, which keeps the covers and the
/// pages lying on them from fighting.
fn cull_back(quads: &mut Vec<Vertex>) {
    let sign = 1.0;
    let mut kept = 0;
    for q in 0..quads.len() / 4 {
        let v: Vec<Vec3> = (0..4).map(|i| Vec3::from_array(quads[q * 4 + i].pos)).collect();
        let n = (v[1] - v[0]).cross(v[2] - v[0]);
        let centre = (v[0] + v[1] + v[2] + v[3]) * 0.25;
        if n.dot(centre) * sign < 0.0 {
            for i in 0..4 {
                quads[kept * 4 + i] = quads[q * 4 + i];
            }
            kept += 1;
        }
    }
    quads.truncate(kept * 4);
}
