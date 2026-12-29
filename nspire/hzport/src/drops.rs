//! Dropped items: Horizon's `ItemEntity` (horizon-client's entities.rs,
//! compiled in horizon-motion-core) with its tick (gravity, drag, block
//! friction, bounces, water, despawn), `Block.popResource` for a broken
//! block's loot and `ItemEntity.playerTouch` picking them up.
//!
//! The item tick reads four facts of a block (its name, friction, fluid and
//! full collision); the calculator gets a `BlockFacts` with only those, every
//! other field the same, so its distinct rows are few (`make`, on the PC).
use crate::items::{Inventory, ItemDb, Stack};
use crate::player::Player;
use horizon_core::{geometry::Vec3, random::LegacyRandom, random::RandomSource};
use horizon_motion_core::{blocks::BlockFacts, entities::ItemEntity, items::ItemStack};
use std::path::Path;

pub const ITEM_FACTS: &str = "nspire-itemfacts.pack";
/// `ItemEntity.LIFETIME`.
const LIFETIME: u32 = 6000;

pub struct Drops {
    pub facts: BlockFacts,
    pub items: Vec<ItemEntity>,
    next: u32,
    random: LegacyRandom,
    /// item icons by item id (the hotbar's, from the GUI pack)
    icons: std::collections::HashMap<std::sync::Arc<str>, Option<(usize, usize, Vec<u32>)>>,
}

/// PC side: the block facts the item tick reads, into `out`.
pub fn make(root: &Path, out: &Path) -> Result<usize, crate::scene::Error> {
    use horizon_render_core::assets::Assets;
    use horizon_world::registry::BlockStateId;
    let assets = Assets::load(root)?;
    let facts = BlockFacts::load(root, assets.registry)?;
    let template = facts.get(facts.air).clone();
    let all: Vec<_> = (0..assets.registry.len())
        .map(|i| {
            let f = facts.get(BlockStateId(i as u32));
            let mut row = template.clone();
            row.name = f.name.clone();
            row.friction = f.friction;
            row.fluid = f.fluid;
            row.fluid_level = f.fluid_level;
            row.fluid_falling = f.fluid_falling;
            row.waterlogged = f.waterlogged;
            row.full_collision = f.full_collision;
            // and what blocks' ambient effects read (animate_tick.rs)
            row.solid_render = f.solid_render;
            row.can_occlude = f.can_occlude;
            row.replaceable = f.replaceable;
            // (only its top face is read: a fire's `isValidFireLocation`; the
            // other five split stairs and slabs into a row per facing)
            row.sturdy_full = f.sturdy_full & (1 << 1);
            // and the fishing hook's open-water check
            row.legacy_solid = f.legacy_solid;
            row
        })
        .collect();
    let small = BlockFacts { states: all.into(), air: facts.air };
    println!("item facts: {} distinct rows", small.states.rows());
    let mut w = horizon_core::pack::Writer::new();
    small.nspire_pack(&mut w);
    std::fs::write(out, &w.bytes)?;
    Ok(w.bytes.len())
}

impl Drops {
    pub fn load(root: &Path, seed: i64) -> Result<Self, crate::scene::Error> {
        let mut r = horizon_core::pack::Reader::from_read(std::io::BufReader::new(horizon_core::nspire_fs::open(&root.join(ITEM_FACTS))?));
        let facts = BlockFacts::nspire_unpack(&mut r)?;
        Ok(Self { facts, items: Vec::new(), next: 0, random: LegacyRandom::new(seed ^ 0x5DEECE66D), icons: Default::default() })
    }

    /// The items into the 3D view: each item's icon facing the camera, bobbing
    /// as `ItemEntityRenderer` bobs it (sin(age / 10 + offset) * 0.1 + 0.1).
    pub fn draw(&mut self, r: &mut crate::raster::Raster, cam: &crate::raster::Camera, gui: &mut crate::gui::Gui, partial: f32) {
        for item in &self.items {
            // by icon: a potion's look is its own
            let Some(name) = crate::hud::stack_icon(gui, &item.stack) else { continue };
            let icon = self.icons.entry(name.as_str().into()).or_insert_with(|| gui.sprite_pixels(&name));
            let Some((w, h, px)) = icon else { continue };
            let t = item.age as f32 + partial;
            let bob = f64::from((t / 10.0 + item.bob_offset).sin() * 0.1 + 0.1);
            let p = item.previous.lerp(item.position, f64::from(partial));
            r.billboard(cam, [p.x, p.y + bob + 0.15, p.z], 0.4, px, *w, *h);
        }
    }

    /// `Block.popResource`: `stack` at a random spot in the middle of `pos`,
    /// thrown up a little (`new ItemEntity`'s 0.2 up, +-0.1 sideways), 10
    /// ticks before it can be picked up.
    pub fn pop(&mut self, pos: [i32; 3], item: &str, count: u32) {
        let r = &mut self.random;
        let mut offset = || -0.25 + r.next_double() * 0.5;
        let half = f64::from(0.25f32) / 2.0;
        let p = Vec3::new(
            f64::from(pos[0]) + 0.5 + offset(),
            f64::from(pos[1]) + 0.5 + offset() - half,
            f64::from(pos[2]) + 0.5 + offset(),
        );
        let velocity = Vec3::new(r.next_double() * 0.2 - 0.1, 0.2, r.next_double() * 0.2 - 0.1);
        let bob = r.next_float() * std::f32::consts::PI * 2.0;
        self.next += 1;
        self.items.push(ItemEntity {
            health: 5,
            fire_ticks: 0,
            thrower: None,
            target: None,
            id: self.next,
            stack: ItemStack { item: item.into(), count, damage: 0, extra: None },
            position: p,
            previous: p,
            velocity,
            on_ground: false,
            age: 0,
            pickup_delay: 10,
            bob_offset: bob,
            ticks: 0,
            needs_sync: false,
        });
    }

    /// `Player.drop(stack, false, true)` (the Q key): `count` of `item` thrown
    /// from 0.3 below the eyes along the look (yaw, pitch in degrees), not
    /// to be picked up again for 40 ticks.
    pub fn throw(&mut self, eye: [f64; 3], yaw: f32, pitch: f32, stack: ItemStack) {
        let r = &mut self.random;
        let p = Vec3::new(eye[0], eye[1] - f64::from(0.3f32), eye[2]);
        let (g, h) = (pitch.to_radians().sin(), pitch.to_radians().cos());
        let (i, j) = (yaw.to_radians().sin(), yaw.to_radians().cos());
        let k = r.next_float() * std::f32::consts::TAU;
        let l = 0.02 * r.next_float();
        let up = (r.next_float() - r.next_float()) * 0.1;
        let velocity = Vec3::new(
            f64::from(-i * h * 0.3 + k.cos() * l),
            f64::from(-g * 0.3 + 0.1 + up),
            f64::from(j * h * 0.3 + k.sin() * l),
        );
        let bob = r.next_float() * std::f32::consts::PI * 2.0;
        self.next += 1;
        self.items.push(ItemEntity {
            health: 5,
            fire_ticks: 0,
            thrower: None,
            target: None,
            id: self.next,
            stack,
            position: p,
            previous: p,
            velocity,
            on_ground: false,
            age: 0,
            pickup_delay: 40,
            bob_offset: bob,
            ticks: 0,
            needs_sync: false,
        });
    }

    /// `Player.drop(stack, true, false)` as `Inventory.dropAll` does on
    /// death: from `at` (the player's eyes less 0.3), thrown a random way at
    /// up to 0.5, picked up after 40 ticks.
    pub fn drop_on_death(&mut self, stack: ItemStack, at: [f64; 3]) {
        let r = &mut self.random;
        let strength = f64::from(r.next_float()) * 0.5;
        let angle = f64::from(r.next_float()) * std::f64::consts::TAU;
        let v = [-angle.sin() * strength, 0.2, angle.cos() * strength];
        self.spawn(stack, at, v);
        if let Some(e) = self.items.last_mut() {
            e.pickup_delay = 40;
        }
    }

    /// `new ItemEntity(level, x, y, z, stack)` moving at `velocity` (a
    /// fishing catch, `FishingHook.retrieve`): no pickup delay.
    pub fn spawn(&mut self, stack: ItemStack, at: [f64; 3], velocity: [f64; 3]) {
        let bob = self.random.next_float() * std::f32::consts::PI * 2.0;
        let p = Vec3::new(at[0], at[1], at[2]);
        self.next += 1;
        self.items.push(ItemEntity {
            health: 5,
            fire_ticks: 0,
            thrower: None,
            target: None,
            id: self.next,
            stack,
            position: p,
            previous: p,
            velocity: Vec3::new(velocity[0], velocity[1], velocity[2]),
            on_ground: false,
            age: 0,
            pickup_delay: 0,
            bob_offset: bob,
            ticks: 0,
            needs_sync: false,
        });
    }

    /// One game tick of every item, then the player picking up those they
    /// touch (`ItemEntity.playerTouch`: the player's box grown by 1 sideways
    /// and 0.5 up and down, no pickup delay left).
    /// Returns what the player picked up (item, count).
    pub fn tick(&mut self, player: &Player, inv: &mut Inventory, db: &ItemDb) -> Vec<(u16, u32)> {
        let mut picked = Vec::new();
        let facts = &self.facts;
        self.items.retain_mut(|item| player.tick_item(item, facts) && item.age < LIFETIME);
        let (lo, hi) = player.pickup_box();
        self.items.retain_mut(|item| {
            let b = item.bounds();
            let (min, max) = (b.min_position(), b.max_position());
            let touching = min.x < hi[0] && max.x > lo[0] && min.y < hi[1] && max.y > lo[1] && min.z < hi[2] && max.z > lo[2];
            // `Player.touch`: a spectator touches nothing
            if !touching || item.pickup_delay != 0 || player.motion.spectator {
                return true;
            }
            // the stack with its data (enchantments, a potion)
            let Some(stack) = db.from_stack(&item.stack) else { return true };
            match inv.add(db, stack) {
                None => {
                    picked.push((stack.item, u32::from(stack.count)));
                    false
                }
                Some(rest) => {
                    if rest.count < stack.count {
                        picked.push((stack.item, u32::from(stack.count - rest.count)));
                    }
                    item.stack.count = u32::from(rest.count);
                    true
                }
            }
        });
        picked
    }
}
