//! Loading Horizon's generator, generating the world around spawn, and a
//! free-flying camera. Shared by the calculator and PC builds.
use crate::blockinfo::BlockInfo;
use crate::render::{Camera, FIX, Renderer};
use crate::world::World;
use horizon_world::registry::BlockRegistry;
use horizon_world::worldgen::generator::{GeneratorData, OverworldGenerator};
use std::path::Path;

pub struct Game {
    pub info: BlockInfo,
    pub world: World,
    pub cam: Camera,
    pub renderer: Renderer,
}

/// Input bits (the calculator build reads them from the keypad).
pub mod keys {
    pub const FORWARD: u32 = 1 << 0;
    pub const BACK: u32 = 1 << 1;
    pub const LEFT: u32 = 1 << 2;
    pub const RIGHT: u32 = 1 << 3;
    pub const LOOK_UP: u32 = 1 << 4;
    pub const LOOK_DOWN: u32 = 1 << 5;
    pub const TURN_LEFT: u32 = 1 << 6;
    pub const TURN_RIGHT: u32 = 1 << 7;
    pub const RISE: u32 = 1 << 8;
    pub const SINK: u32 = 1 << 9;
    pub const QUIT: u32 = 1 << 10;
}

pub struct Settings {
    pub seed: i64,
    pub radius: i32,
    pub view: i32,
    pub width: usize,
    pub height: usize,
}

impl Game {
    /// `resources` holds facts.json, blockinfo.bin and worldgen/ (see
    /// worldprobe's --pack and tools/pack_blockinfo.py). `log` gets progress
    /// lines, `progress(done, total)` is called per generated chunk.
    pub fn load(
        resources: &Path,
        s: &Settings,
        log: &mut dyn FnMut(&str),
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<Game, String> {
        let err = |e: &dyn std::fmt::Display| e.to_string();
        let info = BlockInfo::parse(&std::fs::read(resources.join("blockinfo.bin")).map_err(|e| err(&e))?)?;
        log("block info");
        let file = std::fs::File::open(resources.join("facts.json")).map_err(|e| err(&e))?;
        let registry: &'static BlockRegistry =
            Box::leak(Box::new(BlockRegistry::from_facts_json(file).map_err(|e| err(&e))?));
        if registry.len() != info.states.len() {
            return Err("blockinfo.bin doesn't match facts.json".into());
        }
        log("block registry");
        let data = GeneratorData::load_terrain(&resources.join("worldgen"), registry).map_err(|e| err(&e))?;
        log("worldgen data");
        let generator = OverworldGenerator::without_structures(data, s.seed).map_err(|e| err(&e))?;
        log("seeded generator");
        let mut world = World::new(0, 0, s.radius);
        {
            let mut worker = generator.worker();
            world.generate(&mut worker, &info, progress)?;
        }
        drop(generator);
        log("world generated");
        let (sx, sz) = (8, 8);
        let ground = world.surface(sx, sz);
        let cam = Camera {
            x: sx * FIX + FIX / 2,
            y: (ground + 12) * FIX,
            z: sz * FIX + FIX / 2,
            yaw: 0,
            pitch: -90,
        };
        let renderer = Renderer::new(s.width, s.height, s.view);
        Ok(Game { info, world, cam, renderer })
    }

    /// One step of the free-flying camera.
    pub fn update(&mut self, input: u32) {
        use keys::*;
        let c = &mut self.cam;
        let turn = 16;
        if input & TURN_LEFT != 0 { c.yaw -= turn; }
        if input & TURN_RIGHT != 0 { c.yaw += turn; }
        if input & LOOK_UP != 0 { c.pitch = (c.pitch + 12).min(250); }
        if input & LOOK_DOWN != 0 { c.pitch = (c.pitch - 12).max(-250); }
        c.yaw &= 1023;
        let speed = FIX / 2;
        let yaw = c.yaw;
        let (s, co) = (self.renderer.sin(yaw), self.renderer.cos(yaw));
        let c = &mut self.cam;
        let mv = |v: i32| ((v as i64 * speed as i64) >> 16) as i32;
        if input & FORWARD != 0 { c.x += mv(s); c.z += mv(co); }
        if input & BACK != 0 { c.x -= mv(s); c.z -= mv(co); }
        if input & RIGHT != 0 { c.x += mv(co); c.z -= mv(s); }
        if input & LEFT != 0 { c.x -= mv(co); c.z += mv(s); }
        if input & RISE != 0 { c.y += speed; }
        if input & SINK != 0 { c.y -= speed; }
    }

    pub fn frame(&mut self, screen: &mut [u16], sw: usize, sh: usize) {
        self.renderer.render(&self.world, &self.info, &self.cam);
        self.renderer.present(screen, sw, sh);
    }
}
