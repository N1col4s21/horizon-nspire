//! Horizon on the TI-Nspire: Horizon's generator, light engine and mesher
//! (through horizon-render-core and a pack of tables built on the PC), drawn
//! by a software rasterizer in place of the GPU.
// the drawing loops are compiled for speed (`#[optimize(speed)]`), the
// rest for size: the program's code comes out of the same heap as the world
#![feature(optimize_attribute)]
pub mod ambient;
pub mod atlas;
pub mod blocks;
pub mod bundle;
pub mod commands;
pub mod cushions;
pub mod container;
pub mod gui;
pub mod hud;
pub mod drops;
pub mod endless;
pub mod net;
pub mod fishing;
pub mod hand;
pub mod heads;
pub mod import;
pub mod interact;
pub mod level;
pub mod lighting;
pub mod items;
pub mod lang_files;
pub mod menu;
pub mod mobs;
pub mod mob_driver;
pub mod mob_use;
pub mod enchanting;
pub mod ender;
pub mod falling;
pub mod tooltip;
pub mod xp;
pub mod station;
pub mod storage;
pub mod structures;
pub mod trading;
pub mod rules;
pub mod stats;
pub mod advance;
pub mod end;
pub mod dragon;
pub mod credits;
pub mod armor_stands;
pub mod block_loot;
pub mod carts;
pub mod nether;
pub mod panorama;
pub mod paintings;
pub mod particles;
pub mod player;
pub mod potions;
pub mod rockets;
pub mod worlds;
pub mod raster;
pub mod scene;
pub mod store;
pub mod tnt;

/// Input bits (the calculator reads them from the keypad, see rt/ndless_screen.c).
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
    pub const SELECT: u32 = 1 << 11;
    pub const TAB: u32 = 1 << 12;
    pub const BREAK: u32 = 1 << 13;
    pub const PLACE: u32 = 1 << 14;
    pub const SLOT_LEFT: u32 = 1 << 15;
    pub const SLOT_RIGHT: u32 = 1 << 16;
    /// ctrl: sprint (vanilla's key)
    pub const SPRINT: u32 = 1 << 17;

    /// Menu navigation from this frame's keys and the last frame's (presses only).
    pub fn nav(now: u32, before: u32) -> crate::menu::Nav {
        let hit = |mask: u32| now & mask != 0 && before & mask == 0;
        crate::menu::Nav {
            up: hit(FORWARD | LOOK_UP),
            down: hit(BACK | LOOK_DOWN),
            left: hit(LEFT | TURN_LEFT),
            right: hit(RIGHT | TURN_RIGHT),
            select: hit(SELECT | RISE),
            enter: hit(SELECT),
            back: hit(QUIT),
            tab: hit(TAB),
            ..Default::default()
        }
    }
}

/// One step of a free-flying camera.
pub fn fly(cam: &mut raster::Camera, r: &raster::Raster, input: u32) {
    use keys::*;
    // yaw grows to the left: forward is (sin, cos) and right is (-cos, sin)
    if input & TURN_LEFT != 0 {
        cam.yaw += 16;
    }
    if input & TURN_RIGHT != 0 {
        cam.yaw -= 16;
    }
    if input & LOOK_UP != 0 {
        cam.pitch = (cam.pitch + 12).min(250);
    }
    if input & LOOK_DOWN != 0 {
        cam.pitch = (cam.pitch - 12).max(-250);
    }
    cam.yaw &= 1023;
    let speed = 128; // half a block, 1/256 block
    let (s, c) = (r.sin(cam.yaw), r.cos(cam.yaw));
    let mv = |v: i32| ((v as i64 * speed) >> 16) as i32;
    if input & FORWARD != 0 {
        cam.x += mv(s);
        cam.z += mv(c);
    }
    if input & BACK != 0 {
        cam.x -= mv(s);
        cam.z -= mv(c);
    }
    if input & RIGHT != 0 {
        cam.x -= mv(c);
        cam.z += mv(s);
    }
    if input & LEFT != 0 {
        cam.x += mv(c);
        cam.z -= mv(s);
    }
    if input & RISE != 0 {
        cam.y += speed as i32;
    }
    if input & SINK != 0 {
        cam.y -= speed as i32;
    }
}

#[cfg(target_os = "horizon")]
mod calc;

/// What the program is doing, for the calculator's out-of-memory report
/// (`ndless_rt::set_phase`); nothing on the PC.
pub fn phase(n: usize) {
    #[cfg(target_os = "horizon")]
    ndless_rt::set_phase(n);
    #[cfg(not(target_os = "horizon"))]
    let _ = n;
}
