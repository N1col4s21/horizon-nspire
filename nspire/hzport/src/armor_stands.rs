//! Armor stands: game/armor_stands.rs for what the port has. The stand is
//! Horizon's `entities::ArmorStand` (its physics, fire and box); placed by
//! the armor stand item (`armor_stand_spawn`), given and stripped of items
//! by the use key (`interact_armor_stand`: an item goes to its equipment
//! slot, an empty hand takes what is at the height clicked), punched over
//! (`punch_armor_stand`: two hits within five ticks, at once in creative),
//! drawn as `ArmorStandRenderer` with its armour layers
//! (`HumanoidArmorLayer` on `armor_stand#<slot>`), and kept in the save.
use crate::mobs::MobTextures;
use crate::raster::{Camera, Raster};
use horizon_core::geometry::{Aabb, Vec3};
use horizon_motion_core::entities::ArmorStand;
use horizon_motion_core::items::ItemStack;
use horizon_motion_core::mesher::Vertex;
use horizon_motion_core::mobs::{Part, anim::Poses, render};
use horizon_render_core::world::World;

pub const FILE: &str = "armorstands.tns";

#[derive(Default)]
pub struct ArmorStands {
    pub list: Vec<ArmorStand>,
    next_id: u32,
    /// the stand, then its helmet, chestplate, leggings and boots models
    models: Vec<Part>,
    /// ticks, for the hit wobble and the second-hit window
    pub time: i64,
}

/// `apply_pose`: the `Pose` rotations on the parts (the body turns the sticks too).
fn apply_pose(poses: &mut Poses, pose: &[[f32; 3]; 6]) {
    let parts: [&[&str]; 6] = [&["head"], &["body", "right_body_stick", "left_body_stick", "shoulder_stick"], &["left_arm"], &["right_arm"], &["left_leg"], &["right_leg"]];
    for (names, rotation) in parts.into_iter().zip(pose) {
        for name in names {
            if poses.has(name) {
                let part = poses.get(name);
                part[3] = rotation[0].to_radians();
                part[4] = rotation[1].to_radians();
                part[5] = rotation[2].to_radians();
            }
        }
    }
}

/// `equipment_slot`: mainhand 0, offhand 1, feet 2, legs 3, chest 4, head 5.
pub fn equipment_slot(slot: Option<&str>) -> usize {
    match slot {
        Some("feet") => 2,
        Some("legs") => 3,
        Some("chest") => 4,
        Some("head") => 5,
        Some("offhand") => 1,
        _ => 0,
    }
}

impl ArmorStands {
    pub fn new(models: Vec<Part>) -> Self {
        Self { models, ..Default::default() }
    }

    /// `armor_stand_spawn` then `place_armor_stand`: on the clicked block's
    /// face (or in it when replaceable), turned to the nearest 45 degrees of
    /// the player's facing, where nothing is in the way. True when placed.
    pub fn place(&mut self, at: [i32; 3], player_yaw: f32, scene: &mut horizon_render_core::collisions::SceneCollisions) -> bool {
        let foot = Vec3::new(f64::from(at[0]) + 0.5, f64::from(at[1]), f64::from(at[2]) + 0.5);
        let yaw = (((player_yaw - 180.0 + 180.0).rem_euclid(360.0) - 180.0 + 22.5) / 45.0).floor() * 45.0;
        self.next_id += 1;
        let stand = ArmorStand::new(self.next_id, foot, yaw);
        let b = stand.bounds();
        let (lo, hi) = (b.min_position(), b.max_position());
        let e = 1.0e-7;
        let bounds = Aabb::new(Vec3::new(lo.x + e, lo.y + e, lo.z + e), Vec3::new(hi.x - e, hi.y - e, hi.z - e));
        if !scene.unobstructed(bounds).unwrap_or(false) || self.list.iter().any(|o| o.bounds().intersects(bounds)) {
            return false;
        }
        self.list.push(stand);
        true
    }

    /// `armor_stand_hit`: the stand along the look within `reach`, its
    /// distance and the hit point.
    pub fn picked(&self, eye: [f64; 3], dir: [f64; 3], reach: f64) -> Option<(usize, f64, [f64; 3])> {
        let mut best: Option<(usize, f64, [f64; 3])> = None;
        for (i, a) in self.list.iter().enumerate() {
            if a.marker {
                continue;
            }
            let b = a.bounds();
            let (lo, hi) = (b.min_position(), b.max_position());
            let (lo, hi) = ([lo.x, lo.y, lo.z], [hi.x, hi.y, hi.z]);
            let (mut t0, mut t1) = (0.0f64, reach);
            let mut hit = true;
            for k in 0..3 {
                if dir[k].abs() < 1e-9 {
                    hit &= eye[k] >= lo[k] && eye[k] <= hi[k];
                    continue;
                }
                let (mut ta, mut tb) = ((lo[k] - eye[k]) / dir[k], (hi[k] - eye[k]) / dir[k]);
                if ta > tb {
                    std::mem::swap(&mut ta, &mut tb);
                }
                t0 = t0.max(ta);
                t1 = t1.min(tb);
            }
            if hit && t0 <= t1 && best.is_none_or(|b| t0 < b.1) {
                best = Some((i, t0, std::array::from_fn(|k| eye[k] + dir[k] * t0)));
            }
        }
        best
    }

    /// `interact_armor_stand`'s `swapItem`: `held` (with its equipment slot)
    /// onto the stand, or with an empty hand what is at the clicked height
    /// taken. Returns what the hand holds after, or None when nothing
    /// happened (the click passes).
    pub fn interact(&mut self, i: usize, point: [f64; 3], held: Option<ItemStack>, held_slot: Option<&str>, creative: bool) -> Option<Option<ItemStack>> {
        let a = &self.list[i];
        let slot = match &held {
            Some(_) => {
                let slot = equipment_slot(held_slot);
                if a.is_disabled(slot) {
                    return Some(held);
                }
                slot
            }
            None => {
                // getClickedSlot by the height of the click
                let y = (point[1] - a.position.y) / if a.small { 0.5 } else { 1.0 };
                let has = |s: usize| a.equipment[s].is_some();
                let small = a.small;
                if y >= 0.1 && y < 0.1 + if small { 0.8 } else { 0.45 } && has(2) {
                    2
                } else if y >= 0.9 + if small { 0.3 } else { 0.0 } && y < 0.9 + if small { 1.0 } else { 0.7 } && has(4) {
                    4
                } else if y >= 0.4 && y < 0.4 + if small { 1.0 } else { 0.8 } && has(3) {
                    3
                } else if y >= 1.6 && has(5) {
                    5
                } else if !has(0) && has(1) {
                    1
                } else {
                    0
                }
            }
        };
        let slot = if held.is_none() && a.is_disabled(slot) { 0 } else { slot };
        if a.swap_locked(slot) {
            return None;
        }
        let current = self.list[i].equipment[slot].clone();
        if held.is_none() && current.is_none() {
            return None;
        }
        match held {
            // creative puts a copy of one on an empty slot and keeps the stack
            Some(h) if creative && current.is_none() => {
                self.list[i].equipment[slot] = Some(ItemStack { count: 1, ..h.clone() });
                Some(Some(h))
            }
            Some(h) if h.count > 1 => {
                if current.is_some() {
                    return Some(Some(h));
                }
                self.list[i].equipment[slot] = Some(ItemStack { count: 1, ..h.clone() });
                Some(Some(ItemStack { count: h.count - 1, ..h }))
            }
            h => {
                self.list[i].equipment[slot] = h;
                Some(current)
            }
        }
    }

    /// `punch_armor_stand`: creative breaks it at once; otherwise the first
    /// hit wobbles it and a second within five ticks breaks it. Returns the
    /// drops when it broke (the stand item but in creative, its equipment)
    /// and where, or None (Some(empty) for a wobble).
    pub fn punch(&mut self, i: usize, creative: bool) -> Option<(Vec<ItemStack>, [f64; 3])> {
        if creative {
            let a = self.list.remove(i);
            return Some((a.equipment.into_iter().flatten().collect(), [a.position.x, a.position.y, a.position.z]));
        }
        if self.time - self.list[i].last_hit > 5 {
            self.list[i].last_hit = self.time;
            return None;
        }
        let a = self.list.remove(i);
        let center = [a.position.x, a.position.y + if a.small { 0.4875 } else { 0.9875 }, a.position.z];
        let mut drops = vec![ItemStack::new("minecraft:armor_stand", 1)];
        drops.extend(a.equipment.into_iter().flatten());
        Some((drops, center))
    }

    /// `tick_armor_stands`: each stand falls, slides and burns as Horizon's
    /// entity does; one burnt up drops its equipment (`brokenByAnything`).
    pub fn tick(&mut self, world: &World, facts: &horizon_motion_core::blocks::BlockFacts, registry: &horizon_world::registry::BlockRegistry, collisions: &horizon_world::block_collision::BlockCollisionRegistry<'static>, fluids: &horizon_motion_core::motion::FluidResources) -> Vec<(Vec<ItemStack>, [f64; 3])> {
        self.time += 1;
        let mut broken = Vec::new();
        let mut scene = horizon_render_core::collisions::SceneCollisions { world, binding: collisions, subject: None };
        let mut keep = Vec::with_capacity(self.list.len());
        for mut a in std::mem::take(&mut self.list) {
            a.previous = a.position;
            a.previous_yaw = a.yaw;
            if !world.loaded(a.position.x.floor() as i32, a.position.z.floor() as i32) {
                keep.push(a);
                continue;
            }
            let in_water = a.update_fluids(world, fluids);
            a.tick(&mut scene, facts, in_water, &mut |_, _| {});
            if a.environment_tick(world, facts, registry) {
                keep.push(a);
            } else {
                broken.push((a.equipment.into_iter().flatten().collect(), [a.position.x, a.position.y + 0.5, a.position.z]));
            }
        }
        self.list = keep;
        broken
    }

    /// `armor_stand_geometry`: each stand in view, its body and armour.
    pub fn draw(&self, r: &mut Raster, cam: &Camera, world: &World, textures: &mut MobTextures, quads: &mut Vec<Vertex>, partial: f32) {
        let camera = glam::DVec3::new(f64::from(cam.x) / 256.0, f64::from(cam.y) / 256.0, f64::from(cam.z) / 256.0);
        let Some(model) = self.models.first() else { return };
        let Some(wood) = textures.rect("entity/armorstand/armorstand") else { return };
        for a in &self.list {
            if a.invisible {
                continue;
            }
            let at = a.render_position(f64::from(partial));
            let p = glam::DVec3::new(at.x, at.y, at.z) - camera;
            if p.length_squared() > f64::from(r.view).powi(2) || !r.sphere_in_view(cam, [at.x, at.y + 1.0, at.z], 1.5) {
                continue;
            }
            // setupRotations: 180 - body yaw, the wobble for 5 ticks after a hit
            let wiggle = (self.time - a.last_hit) as f32 + partial;
            let wobble = if wiggle < 5.0 { (wiggle / 1.5 * std::f32::consts::PI).sin() * 3.0 } else { 0.0 };
            let base = glam::Mat4::from_translation(p.as_vec3())
                * glam::Mat4::from_rotation_y((180.0 - a.render_yaw(partial) + wobble).to_radians())
                * glam::Mat4::from_scale(glam::Vec3::new(-1.0, -1.0, 1.0))
                * glam::Mat4::from_translation(glam::Vec3::new(0.0, -1.501, 0.0));
            let light = world.light(at.x.floor() as i32, (at.y + 0.5).floor() as i32, at.z.floor() as i32);
            let packed = (u32::from(light >> 4) * 16) | ((u32::from(light & 15) * 16) << 8);
            quads.clear();
            let mut poses = Poses::new(model);
            apply_pose(&mut poses, &a.pose);
            let mut hide = |name: &str| {
                if poses.has(name) {
                    let pose = poses.get(name);
                    pose[6] = 0.0;
                    pose[7] = 0.0;
                    pose[8] = 0.0;
                }
            };
            if !a.show_arms {
                hide("left_arm");
                hide("right_arm");
            }
            if a.no_base_plate {
                hide("base_plate");
            }
            render::draw(model, base, &poses, wood, 0xFFFF_FFFF, packed, 0, quads);
            // HumanoidArmorLayer: head, chest, legs, feet (the asset by the
            // item's material, as mobs::render's `humanoid_armor`)
            for (k, (slot, layer)) in [(5usize, "helmet"), (4, "chestplate"), (3, "leggings"), (2, "boots")].into_iter().enumerate() {
                let Some(stack) = &a.equipment[slot] else { continue };
                let Some(part) = self.models.get(1 + k) else { continue };
                let Some(material) = stack.item.strip_prefix("minecraft:").and_then(|n| n.strip_suffix(&format!("_{layer}"))) else { continue };
                let asset = match material {
                    "golden" => "gold",
                    "turtle" => "turtle_scute",
                    other => other,
                };
                let folder = if layer == "leggings" { "humanoid_leggings" } else { "humanoid" };
                let mut layer_poses = Poses::new(part);
                apply_pose(&mut layer_poses, &a.pose);
                let tint = if asset == "leather" { render::armor_tint(Some(0xA06540), Some(stack)) } else { 0xFFFF_FFFF };
                if let Some(uv) = textures.rect(&format!("entity/equipment/{folder}/{asset}")) {
                    render::draw(part, base, &layer_poses, uv, tint, packed, 0, quads);
                }
                if asset == "leather"
                    && let Some(uv) = textures.rect(&format!("entity/equipment/{folder}/leather_overlay"))
                {
                    render::draw(part, base, &layer_poses, uv, 0xFFFF_FFFF, packed, 0, quads);
                }
            }
            // WingsLayer: an elytra in the chest slot, on the back (0.125 back)
            if a.equipment[4].as_ref().is_some_and(|s| &*s.item == "minecraft:elytra")
                && let (Some(wings), Some(uv)) = (self.models.get(5), textures.rect("entity/equipment/wings/elytra"))
            {
                let mut wing_poses = Poses::new(wings);
                apply_pose(&mut wing_poses, &a.pose);
                render::draw(wings, base * glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, 0.125)), &wing_poses, uv, 0xFFFF_FFFF, packed, 0, quads);
            }
            let mut ids = Vec::new();
            crate::mobs::texture_ids(quads, &mut ids);
            textures.load(&ids);
            r.mob_quads(cam, quads, textures, false);
        }
    }

    /// The stands for the save: position, yaw, flags, each slot's item
    /// (id, count, data components as network NBT).
    pub fn save(&self, path: &std::path::Path, encode: &dyn Fn(&ItemStack) -> Option<horizon_world::nbt::Tag>) {
        let mut b = Vec::new();
        b.extend((self.list.len() as u32).to_le_bytes());
        for a in &self.list {
            for v in [a.position.x, a.position.y, a.position.z] {
                b.extend(v.to_le_bytes());
            }
            b.extend(a.yaw.to_le_bytes());
            b.push(u8::from(a.small) | u8::from(a.show_arms) << 1 | u8::from(a.no_base_plate) << 2 | u8::from(a.invisible) << 3);
            for e in &a.equipment {
                match e {
                    None => b.push(0),
                    Some(s) => {
                        b.push(1);
                        b.extend((s.item.len() as u16).to_le_bytes());
                        b.extend(s.item.as_bytes());
                        b.extend(s.count.to_le_bytes());
                        let nbt = encode(s).and_then(|t| horizon_world::nbt::write_network(&t, horizon_world::nbt::Limits::default()).ok()).unwrap_or_default();
                        b.extend((nbt.len() as u32).to_le_bytes());
                        b.extend(nbt);
                    }
                }
            }
        }
        let _ = std::fs::write(path, b);
    }
    pub fn load(&mut self, path: &std::path::Path, decode: &dyn Fn(&str, u32, Option<&horizon_world::nbt::Tag>) -> ItemStack) {
        let Ok(b) = std::fs::read(path) else { return };
        let mut at = 0usize;
        let mut take = |n: usize| -> Option<&[u8]> {
            let s = b.get(at..at + n)?;
            at += n;
            Some(s)
        };
        let Some(n) = take(4).map(|s| u32::from_le_bytes(s.try_into().unwrap())) else { return };
        for _ in 0..n {
            let mut f = [0.0f64; 3];
            for v in &mut f {
                let Some(s) = take(8) else { return };
                *v = f64::from_le_bytes(s.try_into().unwrap());
            }
            let Some(yaw) = take(4).map(|s| f32::from_le_bytes(s.try_into().unwrap())) else { return };
            let Some(&[flags]) = take(1) else { return };
            self.next_id += 1;
            let mut a = ArmorStand::new(self.next_id, Vec3::new(f[0], f[1], f[2]), yaw);
            a.small = flags & 1 != 0;
            a.show_arms = flags & 2 != 0;
            a.no_base_plate = flags & 4 != 0;
            a.invisible = flags & 8 != 0;
            for slot in 0..6 {
                let Some(&[present]) = take(1) else { return };
                if present == 0 {
                    continue;
                }
                let Some(len) = take(2).map(|s| u16::from_le_bytes(s.try_into().unwrap()) as usize) else { return };
                let Some(id) = take(len).map(|s| String::from_utf8_lossy(s).into_owned()) else { return };
                let Some(count) = take(4).map(|s| u32::from_le_bytes(s.try_into().unwrap())) else { return };
                let Some(nlen) = take(4).map(|s| u32::from_le_bytes(s.try_into().unwrap()) as usize) else { return };
                let Some(nbt) = take(nlen) else { return };
                let tag = (!nbt.is_empty()).then(|| horizon_world::nbt::read_network(nbt, horizon_world::nbt::Limits::default()).ok().map(|t| t.0)).flatten();
                a.equipment[slot] = Some(decode(&id, count, tag.as_ref()));
            }
            self.list.push(a);
        }
    }
}
