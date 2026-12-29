//! Particles: Horizon's `ParticleEngine` (horizon-client-render's
//! particles.rs: vanilla's ParticleEngine and its particle classes, their
//! movement, sizes, colours and sprites), fed where vanilla's client spawns
//! them here: a broken block's crumbs (`ClientLevel.addDestroyBlockEffect`),
//! the face being mined (`addBreakingBlockEffect`), explosions, an arrow's
//! crit, bubble and splash trail. Drawn the way Horizon renders them
//! (camera-facing quads), textured from the GUI pack: block crumbs from the
//! block's particle sprite, the rest from the `particle/` sprites.
//!
//! The Particles option: vanilla's All, Decreased, Minimal (the engine's own
//! `particle_level`), and Off.
use crate::blocks::BlockModels;
use crate::gui::Gui;
use crate::player::Player;
use horizon_render_core::hud::Rect;
use horizon_render_core::mesher::Vertex;
use horizon_render_core::particles::{Particle, ParticleEngine, ParticleLevel, ParticleOptions, ParticleType, breaking_position, destroy_positions};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// The Particles option's choices: All, Decreased, Minimal, Off.
pub const OFF: u8 = 3;

pub struct Particles {
    engine: ParticleEngine,
    verts: Vec<Vertex>,
    setting: u8,
}

impl Particles {
    /// The engine with the particle types' sprite lists
    /// (`assets/minecraft/particles/*.json` under `root`) over the GUI
    /// pack's sprites.
    pub fn new(root: &Path, sprites: &HashMap<String, Rect>, setting: u8) -> Self {
        // only the sprites particles can name (their own, blocks' and items'
        // crumbs): the engine keeps its own copy of what it is given, and the
        // GUI's ~6,300 (item icons, screens) were half a megabyte of it
        let wanted: HashMap<String, Rect> = sprites
            .iter()
            .filter(|(n, _)| n.starts_with("particle/") || n.starts_with("block/") || n.starts_with("item/"))
            .map(|(n, r)| (n.clone(), *r))
            .collect();
        let mut p = Self { engine: ParticleEngine::new(root, &wanted, &HashSet::new()), verts: Vec::new(), setting: 0 };
        p.set(setting);
        p
    }
    /// The Particles option (0 all, 1 decreased, 2 minimal, 3 off).
    pub fn set(&mut self, setting: u8) {
        self.setting = setting.min(OFF);
        self.engine.particle_level = self.setting.min(2);
        if self.setting == OFF {
            self.engine.clear();
        }
    }
    fn on(&self) -> bool {
        self.setting < OFF
    }
    /// The engine, unless particles are off (blocks' ambient effects feed it).
    pub fn engine(&mut self) -> Option<&mut ParticleEngine> {
        self.on().then_some(&mut self.engine)
    }
    pub fn len(&self) -> usize {
        self.engine.len()
    }
    pub fn is_empty(&self) -> bool {
        self.engine.is_empty()
    }

    /// `ParticleEngine.tick` over the blocks around (`facts`: the dropped items').
    pub fn tick(&mut self, player: &Player, facts: &horizon_render_core::blocks::BlockFacts) {
        if !self.on() {
            return;
        }
        self.engine.camera = player.eye();
        let m = &player.motion;
        let level = ParticleLevel { world: &player.world, facts, collision: player.collisions(), player: Some(([m.position.x, m.position.y, m.position.z], m.velocity.y)) };
        self.engine.tick(&level);
    }

    /// `ServerLevel.sendParticles` of a simple particle type: `count` spread
    /// around `at` (none: one moving `spread` at `speed`).
    pub fn send(&mut self, ty: ParticleType, at: [f64; 3], spread: [f64; 3], speed: f64, count: u32) {
        if self.on() {
            self.engine.send_particles(&ParticleOptions::simple(ty), at, spread, speed, count);
        }
    }

    /// `Level.addParticle` of a simple particle type.
    pub fn add(&mut self, ty: ParticleType, p: [f64; 3], v: [f64; 3]) {
        if self.on() {
            self.engine.add(&ParticleOptions::simple(ty), p, v);
        }
    }

    /// A state's crumbs: its particle sprite, tinted like the block at `pos`
    /// (a grass block's never are).
    fn sprite(models: &mut BlockModels, player: &Player, pos: [i32; 3], state: u32) -> Option<(String, u32)> {
        let sprite = models.particle_sprite(state)?.to_string();
        let tint = if player.state_name(state) == "minecraft:grass_block" {
            0xFF_FFFF
        } else {
            let kind = models.particle_tint(state);
            models.tint_at(&player.world, pos, kind)
        };
        Some((sprite, tint))
    }

    /// `ClientLevel.addDestroyBlockEffect`: a burst of crumbs over each box
    /// of the block's outline shape.
    pub fn destroy(&mut self, models: &mut BlockModels, player: &Player, pos: [i32; 3], state: u32) {
        if !self.on() || state == 0 {
            return;
        }
        let Some((sprite, tint)) = Self::sprite(models, player, pos, state) else { return };
        let boxes = models.shape(state).boxes.clone();
        let engine = &mut self.engine;
        destroy_positions(pos, &boxes, |p, v| {
            let particle = Particle::terrain(engine.random(), p, v, sprite.clone(), tint);
            engine.push(particle);
        });
    }

    /// `ClientLevel.addBreakingBlockEffect`: a crumb on the face being mined.
    pub fn crack(&mut self, models: &mut BlockModels, player: &Player, pos: [i32; 3], face: [i32; 3], state: u32) {
        if !self.on() || state == 0 {
            return;
        }
        let Some((sprite, tint)) = Self::sprite(models, player, pos, state) else { return };
        let boxes = models.shape(state).boxes.clone();
        let r = self.engine.random();
        let Some(p) = breaking_position(r, pos, face, &boxes) else { return };
        let mut particle = Particle::terrain(r, p, [0.0; 3], sprite, tint);
        particle.set_power(0.2);
        particle.scale(0.6);
        self.engine.push(particle);
    }

    /// `ServerExplosion`'s `explosion` / `explosion_emitter` particles.
    pub fn explosion(&mut self, player: &Player, centre: [f64; 3], small: bool, blocks: usize, radius: f32) {
        if self.on() {
            let world = &player.world;
            self.engine.explosion(centre, small, blocks, radius, &|b| world.block(b[0], b[1], b[2]).0 == 0);
        }
    }

    /// The particles into the image, seen from `eye` (`ParticleEngine.render`).
    pub fn draw(&mut self, r: &mut crate::raster::Raster, cam: &crate::raster::Camera, gui: &mut Gui, player: &Player, eye: [f64; 3], partial: f32) {
        if !self.on() || self.engine.is_empty() {
            return;
        }
        self.verts.clear();
        // the world's light, relit after every edit (`lighting.rs`)
        let light_at = |b: [i32; 3]| player.world.light(b[0], b[1], b[2]);
        let (yaw, pitch) = (player.motion.yaw, player.motion.pitch);
        self.engine.render(glam::DVec3::new(eye[0], eye[1], eye[2]), yaw, pitch, partial, &light_at, &mut self.verts);
        let (aw, ah) = gui.atlas_size();
        for q in self.verts.chunks_exact(4) {
            let mid = [q.iter().map(|v| v.uv[0]).sum::<f32>() / 4.0, q.iter().map(|v| v.uv[1]).sum::<f32>() / 4.0];
            let Some((w, h, px, rect)) = gui.texture_at(mid[0], mid[1]) else { continue };
            let st = [0, 1, 2, 3].map(|i| [(q[i].uv[0] * aw as f32 - rect[0]) * w as f32 / rect[2], (q[i].uv[1] * ah as f32 - rect[1]) * h as f32 / rect[3]]);
            let corners = [0, 1, 2, 3].map(|i| [eye[0] + f64::from(q[i].pos[0]), eye[1] + f64::from(q[i].pos[1]), eye[2] + f64::from(q[i].pos[2])]);
            // smooth light, 16x: sky in the low byte, block above it
            let level = ((q[0].light & 255).max(q[0].light >> 8 & 255) / 16).min(15) as f32 / 15.0;
            let bright = 0.1 + 0.9 * level / (4.0 - 3.0 * level);
            let k = |shift: u32| ((q[0].color >> shift & 255) as f32 * bright) as u32;
            r.model_quad(cam, corners, st, &px, w, h, [k(0), k(8), k(16)]);
        }
    }
}
