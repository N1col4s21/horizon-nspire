//! Blocks' ambient effects: Horizon's `animate_tick` (horizon-client's
//! animate_tick.rs, vanilla's `ClientLevel.animateTick`: 667 random blocks
//! within 16 and 32 of the player a tick each calling `Block.animateTick` /
//! `FluidState.animateTick` — torch flames and smoke, furnaces, fire, lava
//! pops, drips, falling leaves, portals, candles, biome ambient particles)
//! and the lit campfires' smoke (`CampfireBlockEntity.particleTick`).
//!
//! The tables (block tags, ignite odds, biome ambient particles) are read on
//! the PC (`make`, into `nspire-animate.pack`). No weather or day cycle here:
//! no rain, noon.
use crate::blocks::BlockModels;
use crate::player::Player;
use horizon_motion_core::animate_tick::{AnimateContext, AnimateTables, animate_tick, campfire_particles, marker_particle_target};
use horizon_motion_core::biome::Biomes;
use horizon_motion_core::command::args::GameMode;
use horizon_render_core::particles::{ParticleEngine, ParticleOptions, ParticleType};
use horizon_render_core::world::World;
use horizon_world::registry::{BlockRegistry, BlockStateId};
use std::collections::HashMap;
use std::path::Path;

pub const ANIMATE_PACK: &str = "nspire-animate.pack";
/// Horizon's biome table (`Biomes::nspire_pack`): spawns, temperatures, colours.
pub const BIOMES_PACK: &str = "nspire-biomes.pack";

pub struct Ambient {
    tables: AnimateTables,
    /// Horizon's biomes (the mobs read them too), each foliage colour the
    /// world's tints' (falling leaves)
    pub biomes: Biomes,
    /// the lit campfires in the held chunks (`Level.blockEntityTickers`' campfires)
    campfires: Vec<([i32; 3], u32)>,
    /// the creative marker block held and each of its states' particle
    /// (`BlockMarker` with the state's particle sprite)
    marker: Option<(&'static str, HashMap<u32, ParticleOptions>)>,
}

/// PC side: Horizon's tables (`AnimateTables::load`) into `out`.
pub fn make(root: &Path, out: &Path) -> Result<usize, crate::scene::Error> {
    let assets = horizon_render_core::assets::Assets::load(root)?;
    let biomes = horizon_render_core::biome::Biomes::load(root)?;
    let tables = AnimateTables::load(root, assets.registry, &biomes)?;
    let mut w = horizon_core::pack::Writer::new();
    tables.nspire_pack(&mut w);
    std::fs::write(out, &w.bytes)?;
    // the biome table, next to it
    let mut b = horizon_core::pack::Writer::new();
    biomes.nspire_pack(&mut b);
    std::fs::write(out.with_file_name(BIOMES_PACK), &b.bytes)?;
    Ok(w.bytes.len())
}

/// Horizon's biome table from `nspire-biomes.pack`.
pub fn load_biomes(root: &Path) -> Result<Biomes, crate::scene::Error> {
    let file = horizon_core::nspire_fs::open(&root.join(BIOMES_PACK))?;
    let mut r = horizon_core::pack::Reader::from_read(std::io::BufReader::with_capacity(16 << 10, file));
    Ok(Biomes::nspire_unpack(&mut r).map_err(|e| format!("{BIOMES_PACK}: {e:?}"))?)
}

impl Ambient {
    pub fn load(root: &Path, registry: &BlockRegistry) -> Result<Self, crate::scene::Error> {
        let file = horizon_core::nspire_fs::open(&root.join(ANIMATE_PACK))?;
        let mut r = horizon_core::pack::Reader::from_read(std::io::BufReader::with_capacity(16 << 10, file));
        let tables = AnimateTables::nspire_unpack(&mut r, registry).map_err(|e| format!("{ANIMATE_PACK}: {e:?}"))?;
        Ok(Self { tables, biomes: load_biomes(root)?, campfires: Vec::new(), marker: None })
    }

    /// The world's biomes' foliage colours (scene.rs `Scene::tints`).
    pub fn set_biomes(&mut self, tints: &crate::blocks::Tints) {
        for (&id, c) in &tints.of {
            if let Some(b) = self.biomes.list.get_mut(usize::from(id)) {
                b.foliage = c.foliage;
            }
        }
    }

    /// The lit campfires of a chunk that came in (sections whose palette
    /// has one looked through).
    pub fn chunk_loaded(&mut self, world: &World, cx: i32, cz: i32) {
        let Some(chunk) = world.chunks.get(&(cx, cz)) else { return };
        let tables = &self.tables;
        for (s, section) in chunk.sections.iter().enumerate() {
            if !section.blocks.maybe_has(|id| tables.is_lit_campfire(id)) {
                continue;
            }
            let y0 = chunk.min_y() + s as i32 * 16;
            for i in 0..4096 {
                let state = section.blocks.get(i);
                if tables.is_lit_campfire(state) {
                    self.campfires.push(([cx * 16 + (i & 15) as i32, y0 + (i >> 8) as i32, cz * 16 + (i >> 4 & 15) as i32], state));
                }
            }
        }
    }
    /// A chunk that went: its campfires go too.
    pub fn chunk_unloaded(&mut self, cx: i32, cz: i32) {
        self.campfires.retain(|(p, _)| p[0].div_euclid(16) != cx || p[2].div_euclid(16) != cz);
    }
    /// Blocks that changed: campfires lit, put out, placed or broken there.
    pub fn changed(&mut self, world: &World, positions: &[[i32; 3]]) {
        for &p in positions {
            self.campfires.retain(|(c, _)| *c != p);
            let state = world.block(p[0], p[1], p[2]).0;
            if self.tables.is_lit_campfire(state) {
                self.campfires.push((p, state));
            }
        }
    }

    /// `ClientLevel.animateTick` around the eyes and the campfires' smoke,
    /// into `engine` (before its tick, as `Minecraft.tick` has them).
    #[allow(clippy::too_many_arguments)]
    pub fn tick(&mut self, engine: &mut ParticleEngine, player: &Player, facts: &horizon_motion_core::blocks::BlockFacts, models: &mut BlockModels, registry: &BlockRegistry, creative: bool, held: Option<&str>) {
        // the marker block in a creative hand (`getMarkerParticleTarget`)
        let mode = if creative { GameMode::Creative } else { GameMode::Survival };
        let stack = held.map(|item| horizon_motion_core::items::ItemStack { item: item.into(), count: 1, damage: 0, extra: None });
        let target = marker_particle_target(mode, stack.as_ref());
        if target != self.marker.as_ref().map(|m| m.0) {
            self.marker = target.map(|name| {
                let mut options = HashMap::new();
                for id in 0..registry.len() as u32 {
                    if registry.state(BlockStateId(id)).is_some_and(|s| s.name.as_str() == name)
                        && let Some(sprite) = models.particle_sprite(id)
                    {
                        options.insert(id, ParticleOptions::block(ParticleType::BlockMarker, sprite.to_string(), 0xFF_FFFF));
                    }
                }
                (name, options)
            });
        }
        let marker_options = |state: BlockStateId| self.marker.as_ref().and_then(|m| m.1.get(&state.0).cloned());
        let world = &player.world;
        let no_rain = |_: [i32; 3]| false;
        let height_no_leaves = |p: [i32; 3]| world.world_surface(p[0], p[2], |s| facts.is_air(s));
        let lighting = &models.lighting;
        let model_offset = |state: BlockStateId, x: i32, z: i32| lighting.info(state.0).offset(x, z);
        let gateway = |_: BlockStateId, _: [i32; 3]| 0;
        let ctx = AnimateContext {
            world,
            facts,
            collision: player.collisions(),
            biomes: &self.biomes,
            registry,
            raining_at: &no_rain,
            height_no_leaves: &height_no_leaves,
            // the day timeline at noon: no fireflies, no creaking
            firefly_bush_sounds: false,
            creaking_active: false,
            sky_darken: 0,
            marker: self.marker.as_ref().map(|m| (m.0, &marker_options as &dyn Fn(BlockStateId) -> Option<ParticleOptions>)),
            model_offset: &model_offset,
            gateway_particles: &gateway,
            thundering: false,
            ultrawarm: false,
        };
        let eye = player.eye();
        animate_tick(&self.tables, engine, &ctx, eye.map(|v| v.floor() as i32));
        campfire_particles(&self.tables, engine, &ctx, self.campfires.iter(), &|_| [false; 4]);
        // sounds the effects ask for: there is no sound here (Horizon's game
        // plays and clears them every tick)
        engine.sounds.clear();
    }
}
