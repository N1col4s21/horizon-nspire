//! horizon-nspire: the CPU half of Horizon's client renderer, for the
//! calculator: horizon-client-render's own source files (no copies) compiled
//! without its window, GPU, audio and network modules. horizon-client-render
//! still compiles them itself too, so the two crates' types are separate; a
//! build uses one or the other.
#![forbid(unsafe_code)]

#[path = "../../horizon-client-render/src"]
mod upstream {
    pub mod assets;
    pub mod atlas_sources;
    pub mod biome;
    pub mod block_entities;
    pub mod block_entity_anim;
    /// Only the block-entity state the level ticks; the renderer itself is GPU code.
    #[path = "../../horizon-render-core/src/block_entity_render.rs"]
    pub mod block_entity_render;
    pub mod breaking;
    pub mod camera;
    pub mod chunk;
    pub mod chunk_map;
    pub mod collisions;
    pub mod effects;
    pub mod fast_hash;
    pub mod jigsaw_block;
    pub mod light;
    pub mod mesher;
    pub mod mipmap;
    pub mod model_library;
    pub mod models;
    pub mod native_emissive;
    pub mod par;
    pub mod particles;
    pub mod poi_sections;
    pub mod potent_sulfur;
    /// The one name particles.rs takes from the GPU renderer: the layer bit
    /// its translucent quads carry (gfx/entity_batch.rs's, as it is there).
    pub mod gfx {
        pub const TRANSLUCENT_PARTICLE_OVERLAY: u32 = 15;
        // gfx/entity_batch.rs's layer bits the mob renderer marks, as they are there.
        pub const OIT_ENTITY: u32 = 1 << 24;
        pub const ENERGY_SWIRL_OVERLAY: u32 = 34;
    }
    pub mod containers;
    pub mod command_block;
    pub mod brewing;
    pub mod vault;
    pub mod providers;
    pub mod overlay;
    pub mod sculk;
    pub mod section_mask;
    pub mod signs;
    pub mod spans;
    pub mod sprite_cache;
    pub mod sprites;
    pub mod structure_block;
    pub mod test_block;
    pub mod test_instance_block;
    pub mod world;
    pub mod hud;
    pub mod hud_layout;
    pub mod hud_overlays;
    pub mod font;
    pub mod ui;
    pub mod widgets;
    pub mod bidi;
    pub mod minimap;
    pub mod title_edition;
    pub mod trims;
    pub mod zip;
    pub mod preedit;
    /// gfx.rs's section key, for the occlusion graph below.
    pub type SectionKey = (i32, i32, i32);
    /// Vanilla's `SectionOcclusionGraph` (cave culling): GPU-free.
    #[path = "gfx/occlusion.rs"]
    pub mod occlusion;
}
/// Text-field editing (horizon-client-input), without the window and the system clipboard.
#[path = "../../horizon-client-input/src/clipboard.rs"]
pub mod clipboard;

pub use upstream::{
    assets, atlas_sources, bidi, biome, block_entities, block_entity_anim, block_entity_render,
    breaking, camera, chunk, chunk_map, collisions, effects, fast_hash, font, hud, hud_layout, hud_overlays,
    jigsaw_block, light, mesher, minimap, mipmap, model_library, models, native_emissive, occlusion, par, particles, potent_sulfur, gfx,
    poi_sections, preedit, section_mask, containers, overlay, sculk, command_block, brewing, vault, providers, signs, spans, sprite_cache, sprites, structure_block,
    test_block, test_instance_block, title_edition, trims, ui, widgets, world, zip,
};

pub use horizon_client_core::{
    Result, block_entity_nbt, bossbar, component, fastutil_order, gamerules, lang, nbt_path,
    scoreboard, snbt, text,
};
pub use horizon_items::{blocks, enchant, items};
