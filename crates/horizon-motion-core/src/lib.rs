//! horizon-nspire: the player's movement, horizon-client's own source files (no
//! copies) compiled over horizon-render-core's World and collisions. The few
//! places in them that reach saving, mobs or the window are behind
//! `#[cfg(not(feature = "nspire-slice"))]`, which only this crate turns on.

#[path = "../../horizon-client/src"]
mod upstream {
    pub mod animate_tick;
    pub mod arrows;
    pub mod attribute_updates;
    pub mod auto_jump;
    pub mod block_contact;
    pub mod entities;
    pub mod first_person;
    pub mod health;
    pub mod hunger;
    pub mod landing;
    pub mod motion;
    pub mod pose;
    pub mod projectiles;
    pub mod spear;
    pub mod sprint;
    pub mod mobs;
    pub mod gossip;
    pub mod merchant;
    pub mod beehive;
    pub mod data_cmd;
    pub mod entity_nbt;
    pub mod falling_block;
    pub mod attack_strength;
    pub mod block_transform;
    pub mod block_pattern;
    pub mod end_crystal;
    pub mod nether_portal;
    pub mod advancements;
}
#[path = "../../horizon-client-input/src/input.rs"]
pub mod input;

pub use upstream::{advancements, end_crystal, nether_portal, animate_tick, arrows, attack_strength, auto_jump, block_pattern, block_transform, beehive, block_contact, data_cmd, entities, entity_nbt, falling_block, first_person, gossip, health, landing, merchant, mobs, motion, pose, projectiles, spear, sprint};
/// Horizon's particles (render-core's particles.rs).
pub mod particles {
    pub use horizon_render_core::particles::*;
}
/// What the mob code takes of horizon-client's save.rs: its re-exports and
/// the few NBT helpers, as they are there.
pub mod save {
    use horizon_world::nbt::Tag;
    pub use horizon_client_core::nbt_value::{float, number, text};
    pub use horizon_client_core::uuid::{uuid_from_text, uuid_text};
    pub use horizon_items::item_nbt::{decode_items, encode_item, encode_items, item_from_nbt, item_to_nbt};
    /// Insert or replace a key of a compound tag.
    pub(crate) fn put(tag: &mut Tag, key: &str, value: Tag) {
        if let Tag::Compound(map) = tag {
            map.insert(key.into(), value);
        }
    }
    pub(crate) fn doubles(values: &[f64]) -> Tag {
        Tag::List(values.iter().map(|v| Tag::Double(v.to_bits())).collect())
    }
    pub(crate) fn floats(values: &[f32]) -> Tag {
        Tag::List(values.iter().map(|v| Tag::Float(v.to_bits())).collect())
    }
    pub(crate) fn read_doubles<const N: usize>(tag: Option<&Tag>) -> Option<[f64; N]> {
        match tag? {
            Tag::List(l) if l.len() == N => {
                let mut out = [0.0; N];
                for (o, v) in out.iter_mut().zip(l) {
                    *o = float(Some(v))?;
                }
                Some(out)
            }
            _ => None,
        }
    }
    pub(crate) fn uuid_from_tag(tag: Option<&Tag>) -> Option<[i32; 4]> {
        match tag? {
            Tag::IntArray(v) if v.len() == 4 => Some([v[0], v[1], v[2], v[3]]),
            Tag::String(s) => uuid_from_text(&s.to_string_lossy()),
            _ => None,
        }
    }
}
/// What the mob code takes of crafting.rs: `DyedItemColor.applyDyes`, as it is there.
pub mod crafting {
    /// `DyedItemColor.applyDyes` over dye indexes.
    pub(crate) fn apply_dyes(current: Option<i32>, dyes: &[usize]) -> i32 {
        let (mut r, mut g, mut b, mut intensity, mut n) = (0i32, 0i32, 0i32, 0i32, 0i32);
        let mut add = |rgb: u32| {
            let (red, green, blue) = (
                (rgb >> 16 & 255) as i32,
                (rgb >> 8 & 255) as i32,
                (rgb & 255) as i32,
            );
            intensity += red.max(green.max(blue));
            r += red;
            g += green;
            b += blue;
            n += 1;
        };
        if let Some(c) = current {
            add(c as u32);
        }
        for d in dyes {
            add(crate::block_entity_render::DYES[*d].1);
        }
        let (red, green, blue) = (r / n, g / n, b / n);
        let average = intensity as f32 / n as f32;
        let result = red.max(green.max(blue)) as f32;
        let scale = |c: i32| (c as f32 * average / result) as i32;
        scale(red) << 16 | scale(green) << 8 | scale(blue)
    }
}
/// What the mob code takes of sound_engine.rs (no audio on the calculator):
/// `RandomSource.create()`, as it is there.
pub mod sound_engine {
    use horizon_core::random::LegacyRandom;
    pub struct SoundEngine;
    impl SoundEngine {
        /// A fresh unseeded random (`RandomSource.create()`).
        pub fn unseeded() -> LegacyRandom {
            LegacyRandom::new(unique_seed())
        }
    }
    /// `RandomSupport.generateUniqueSeed`.
    pub fn unique_seed() -> i64 {
        use std::sync::atomic::{AtomicI64, Ordering};
        static UNIQUIFIER: AtomicI64 = AtomicI64::new(8_682_522_807_148_012);
        let mut current = UNIQUIFIER.load(Ordering::Relaxed);
        let next = loop {
            let next = current.wrapping_mul(1_181_783_497_276_652_981);
            match UNIQUIFIER.compare_exchange(current, next, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => break next,
                Err(v) => current = v,
            }
        };
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as i64);
        next ^ nanos
    }
}

pub use horizon_client_core::{Result, nbt_path, scoreboard, snbt};
pub use horizon_command as command;
pub use horizon_items::{blocks, enchant, item_data, items, random_sequences};
pub use horizon_render_core::{
    assets, biome, block_entity_render, breaking, brewing, camera, chunk, collisions, containers, effects, fast_hash, gfx,
    mesher, overlay, poi_sections, sculk, text, world,
};
