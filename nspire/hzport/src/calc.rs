//! The calculator program, Horizon's flow: the title screen (Horizon's menus
//! over its panorama), Singleplayer builds the world with Horizon, then the
//! game with Horizon's player and HUD; Esc opens the pause menu, whose Save
//! and Quit returns to the title. On the first start the data copied next
//! to the program is unpacked. Anything that goes wrong is shown in a dialog
//! (and written to hzport_log.tns next to the program).
use crate::gui::Gui;
use crate::hud::{Hud, Slot};
use crate::container::{Container, Kind as ContainerKind};
use crate::interact::Interact;
use crate::menu::{self, Action, Menu, Nav, Screen, Settings};
use crate::panorama::Panorama;
use crate::worlds::{self, GameMode, Level};
use crate::player::{Player, keys_from, look_from};
use crate::raster::{Raster, progress_screen};
use crate::scene::{Paths, build};
use crate::{bundle, keys};
use horizon_core::geometry::Vec3;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[global_allocator]
static ALLOC: ndless_rt::NdlessAlloc = ndless_rt::NdlessAlloc;

unsafe extern "C" {
    fn hn_lcd_init() -> i32;
    fn hn_lcd_blit(buf: *const u16);
    fn hn_keys() -> u32;
    fn hn_text_keys(out: *mut u8, max: i32) -> i32;
    fn hn_touchpad(out: *mut i32) -> i32;
}

fn blit(screen: &[u16]) {
    unsafe { hn_lcd_blit(screen.as_ptr()) }
}

struct Log(Option<std::fs::File>);
impl Log {
    /// A line, with the heap in use now and at most since the last line.
    fn line(&mut self, s: &str) {
        let (now, peak) = ndless_rt::heap_use();
        let mib = |b: usize| b as f64 / (1 << 20) as f64;
        let s = &format!("{s}  [heap {:.2} MiB, peak {:.2}]", mib(now), mib(peak));
        ndless_rt::serial_line(s);
        if let Some(f) = self.0.as_mut() {
            let _ = writeln!(f, "{s}");
            let _ = f.flush();
        }
    }
}

/// What the program has to work with.
struct App {
    dir: PathBuf,
    data: PathBuf,
    log: Log,
    screen: Vec<u16>,
    /// None while a world is built (it needs the memory)
    gui: Option<Gui>,
    settings: Settings,
    keys: u32,
    /// the typing keys held last frame
    typed: Vec<u8>,
    /// Horizon's assets, loaded by the first world and kept
    assets: Option<std::sync::Arc<horizon_render_core::assets::Assets>>,
    /// Touchpad Cursor's pointer, screen pixels
    pointer: (f32, f32),
    /// where the finger was on the touchpad last frame (None: not on it)
    pad_at: Option<(i32, i32)>,
    /// the touchpad was pressed in last frame
    pad_pressed: bool,
    /// Touchpad Look: this frame's turn, degrees (yaw, pitch)
    pub look: (f32, f32),
    /// multiplayer: the link to hzbridge, handed to the next `play`
    net: Option<crate::net::Net>,
}

impl App {
    /// This frame's keys, and the menu presses (and typed characters) since
    /// the last frame. `screen`: a menu or inventory is open (the touchpad is
    /// its pointer with Touchpad Cursor; otherwise it turns the head with
    /// Touchpad Look).
    fn poll(&mut self, screen: bool) -> (u32, menu::Nav) {
        let mut now = unsafe { hn_keys() };
        // the touchpad: the finger's travel since last frame (y grows upwards on the pad)
        let mut t = [0i32; 6];
        let pad = unsafe { hn_touchpad(t.as_mut_ptr()) } != 0;
        let (contact, pressed) = (pad && t[0] != 0, pad && t[1] != 0);
        let (dx, dy) = match self.pad_at {
            Some((x, y)) if contact => ((t[2] - x) as f32, (t[3] - y) as f32),
            _ => (0.0, 0.0),
        };
        self.pad_at = contact.then_some((t[2], t[3]));
        let was_pressed = std::mem::replace(&mut self.pad_pressed, pressed);
        let cursor = screen && self.settings.touch_menus;
        if cursor && pressed {
            // the press is the mouse button, not the arrows or Enter it also is
            now &= !(keys::FORWARD | keys::BACK | keys::LEFT | keys::RIGHT | keys::SELECT);
        }
        // Touchpad Look: a slide (not pressed in: that walks) turns the head
        // as far as the finger went, as a mouse does (0.12 degrees a pad unit)
        self.look = (0.0, 0.0);
        if !screen && self.settings.touch_look && contact && !pressed {
            let k = 0.12 * self.settings.sensitivity as f32 / 100.0;
            self.look = (dx * k, -dy * k);
        }
        let mut nav = keys::nav(now, self.keys);
        if cursor {
            // a mouse's travel: the pad's width crosses the screen about 1.5 times
            let scale = 1.5 * 320.0 / t[4].max(1) as f32;
            let before = self.pointer;
            self.pointer = ((self.pointer.0 + dx * scale).clamp(0.0, 319.0), (self.pointer.1 - dy * scale).clamp(0.0, 239.0));
            nav.pointer = Some(self.pointer);
            nav.moved = self.pointer != before;
            nav.click = pressed && !was_pressed;
            nav.drag = pressed;
        }
        self.keys = now;
        let mut held = [0u8; 16];
        let n = unsafe { hn_text_keys(held.as_mut_ptr(), held.len() as i32) }.max(0) as usize;
        let held = held[..n].to_vec();
        nav.text = held
            .iter()
            .filter(|c| !self.typed.contains(&c.to_ascii_lowercase()) && !self.typed.contains(&c.to_ascii_uppercase()))
            .map(|&c| if c == 8 { '\u{8}' } else { c as char })
            .collect();
        self.typed = held;
        (now, nav)
    }
    fn options_file(&self) -> PathBuf {
        self.dir.join("hzport_options.tns")
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_entry() -> i32 {
    ndless_rt::install_panic_hook();
    // the rasterizer's reciprocal table, while the heap is still in one piece
    crate::raster::init();
    // everything lives next to the program
    let program = ndless_rt::program_path();
    let dir = Path::new(&program)
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("/documents"), Path::to_path_buf);
    let data = dir.join("hzr");
    let bundle_file = dir.join("hzport_data.tns");
    let mut log = Log(std::fs::File::create(dir.join("hzport_log.tns")).ok());
    // where the code was loaded: a profile's addresses (fbharness `profile`) map to the ELF's symbols from it
    log.line(&format!("program {program}, data {}, rust_entry at {:#x}", data.display(), rust_entry as usize));
    log.line(&ndless_rt::ramboost_status());
    log.line(&ndless_rt::ramboost_pools());
    // Horizon's own load marks (horizon_world::nspire::trace) on the serial line
    horizon_world::nspire::set_trace(|s| {
        let (now, peak) = ndless_rt::heap_use();
        let mib = |b: usize| b as f64 / (1 << 20) as f64;
        ndless_rt::serial_line(&format!("  {s}  [heap {:.2} MiB, peak {:.2}]", mib(now), mib(peak)));
    });

    if unsafe { hn_lcd_init() } == 0 {
        ndless_rt::msgbox("Horizon", "Could not set up the screen (lcd_init failed).");
        return 1;
    }
    let mut screen = vec![0u16; 320 * 240];
    progress_screen(&mut screen, 320, 240, 0, 1);
    blit(&screen);

    // 1. a freshly copied data file: unpack it, then remove it
    if bundle_file.exists() {
        log.line("unpacking hzport_data.tns");
        let result = bundle::unpack(&bundle_file, &data, &mut |done, total| {
            progress_screen(&mut screen, 320, 240, done as usize >> 10, total as usize >> 10);
            blit(&screen);
        });
        match result {
            Ok(n) => {
                log.line(&format!("unpacked {n} files"));
                let _ = std::fs::remove_file(&bundle_file);
            }
            Err(e) => {
                log.line(&format!("unpack failed: {e}"));
                ndless_rt::msgbox(
                    "Horizon",
                    &format!("Could not unpack hzport_data.tns: {e}\n\nIs there enough free space? The data needs about 30 MB."),
                );
                return 1;
            }
        }
    }
    if !horizon_core::nspire_fs::exists(&data.join("nspire.pack")) || !data.join(crate::gui::GUI_PACK).exists() {
        log.line("no data");
        ndless_rt::msgbox(
            "Horizon",
            &format!(
                "Horizon's data is missing or out of date.\n\nCopy the new hzport_data.tns into the same folder as hzport ({}) and start hzport again. It unpacks itself on the first start.",
                dir.display()
            ),
        );
        return 1;
    }
    // game ticks are timed: measure the timer against the clock once
    ndless_rt::calibrate_clock();
    // tests in an emulator: hzport_clock.tns beside the program names the
    // timer's rate (Firebird's calibration measures its own speed instead)
    if let Some(hz) = std::fs::read_to_string(dir.join("hzport_clock.tns")).ok().and_then(|s| s.trim().parse::<u32>().ok()) {
        ndless_rt::clock_hz(hz);
    }
    // a hidden benchmark: Horizon's exact Nether and overworld terrain, a few
    // chunks each, timed on the serial line (genbench.tns beside the program)
    if dir.join("genbench.tns").exists() {
        gen_bench(&data);
        return 0;
    }

    // 2. Horizon's GUI: atlas map, fonts
    let gui = match Gui::load(&data) {
        Ok(g) => g,
        Err(e) => {
            log.line(&format!("gui error: {e}"));
            ndless_rt::msgbox("Horizon", &format!("Could not load the menus:\n{e}"));
            return 1;
        }
    };
    log.line("gui");
    crate::lang_files::load(&data);
    let mut app = App { settings: Settings::default(), dir, data, log, screen, gui: Some(gui), keys: 0, typed: Vec::new(), assets: None, pointer: (160.0, 120.0), pad_at: None, pad_pressed: false, look: (0.0, 0.0), net: None };
    app.settings = Settings::load(&app.options_file());
    let code = title(&mut app);
    // everything back to the OS: memory the program keeps at its end is lost
    // to the calculator until it is reset
    release_assets(&mut app);
    crate::lang_files::unload();
    let kept = app.assets.is_some();
    drop(app);
    // last, the block names Horizon interns for the program's life; nothing
    // that could use one runs after this (only if the assets went, which
    // hold them)
    if !kept {
        let (strings, lists) = horizon_world::intern::nspire_take_all();
        for s in strings {
            // SAFETY: Box::leak'ed by Sym::new; the world, the assets and the
            // menus that named them are gone, and the program ends
            drop(unsafe { Box::from_raw(s as *const str as *mut str) });
        }
        for l in lists {
            // SAFETY: Box::leak'ed by intern_list; as above
            drop(unsafe { Box::from_raw(l as *const [_] as *mut [(horizon_world::intern::Sym, horizon_world::intern::Sym)]) });
        }
    }
    // what the program still holds as it ends (given back to the OS by nobody)
    let (left, _) = ndless_rt::heap_use();
    ndless_rt::serial_line(&format!("exit: {} bytes still allocated", left));
    code
}

/// Horizon's assets freed, with the registry they leak (`scene::release_assets`),
/// unless something still uses them; then they stay and the log says so.
/// The generators' time a chunk on this machine (see `genbench.tns`).
fn gen_bench(data: &Path) {
    use horizon_world::worldgen::generator::{GeneratorData, OverworldGenerator};
    let line = |s: String| {
        let (now, peak) = ndless_rt::heap_use();
        ndless_rt::serial_line(&format!("genbench: {s} [heap {:.2} MiB, peak {:.2}]", now as f64 / 1048576.0, peak as f64 / 1048576.0));
    };
    let assets = match horizon_render_core::assets::Assets::load(data) {
        Ok(a) => a,
        Err(e) => return line(format!("assets: {e}")),
    };
    line("assets".into());
    for dim in ["minecraft:the_nether", "minecraft:overworld"] {
        let gen_data = match GeneratorData::load_terrain(&data.join("worldgen"), assets.registry) {
            Ok(d) => d,
            Err(e) => return line(format!("data: {e}")),
        };
        let g = match OverworldGenerator::for_world(gen_data, 42, "minecraft:normal", dim, false) {
            Ok(g) => g,
            Err(e) => return line(format!("{dim}: {e}")),
        };
        line(format!("{dim} generator"));
        let mut w = g.worker();
        for i in 0..3 {
            let t = Instant::now();
            let r = w.generate_proto(horizon_core::position::ChunkPos::new(i, 0));
            line(format!("{dim} chunk {i}: {} ms {}", t.elapsed().as_millis(), if r.is_ok() { "ok" } else { "error" }));
        }
    }
}

fn release_assets(app: &mut App) {
    if let Some(assets) = app.assets.take()
        && let Err(kept) = crate::scene::release_assets(assets)
    {
        app.log.line("assets still in use: kept");
        app.assets = Some(kept);
    }
    crate::scene::release_scratch();
}

/// The title screen and its Options, until Quit Game.
fn title(app: &mut App) -> i32 {
    let mut menu = Menu::new(&app.data);
    let mut panorama = Panorama::load(&app.data).ok();
    let mut last = Instant::now();
    loop {
        let (_, nav) = app.poll(true);
        let now = Instant::now();
        let dt = (now - last).as_secs_f32().min(0.2);
        last = now;
        let open = match menu.input(&nav, &mut app.settings) {
            Some(Action::Play(folder)) => Some(folder),
            Some(Action::Create(new)) => {
                // CreateWorldScreen.createNewWorld: a folder, its level.dat, then the world
                let folder = worlds::new_folder(&app.data, &new.name);
                let dir = worlds::saves(&app.data).join(&folder);
                let level = Level {
                    name: new.name,
                    seed: new.seed,
                    mode: new.mode,
                    hardcore: new.hardcore,
                    difficulty: new.difficulty,
                    commands: new.commands,
                    last_played: worlds::now_ms(),
                    player: None,
                    // every new world is endless (its land made as the player goes)
                    area: 0,
                    bonus_chest: new.bonus_chest,
                    structures: new.structures,
                };
                // the rules chosen under More (`WorldCreationGameRulesScreen`)
                let rules_dir = dir.clone();
                let new_rules = new.rules.clone();
                let made = std::fs::create_dir_all(&dir).and_then(|_| level.save(&dir));
                if let Err(e) = made {
                    app.log.line(&format!("create world: {e}"));
                    ndless_rt::msgbox("Horizon", &format!("Could not create the world:\n{e}"));
                    None
                } else {
                    app.log.line(&format!("created {folder}, seed {}", level.seed));
                    if let Err(e) = new_rules.save(&rules_dir) {
                        app.log.line(&format!("game rules not saved: {e}"));
                    }
                    Some(folder)
                }
            }
            Some(Action::Options) => {
                menu.open(Screen::Options(false));
                None
            }
            Some(Action::Multiplayer) => {
                let joined = multiplayer(app);
                if joined.is_none() {
                    menu.open(Screen::Title);
                }
                joined
            }
            Some(Action::Done) => {
                app.settings.save(&app.options_file());
                menu.open(Screen::Title);
                None
            }
            Some(Action::Quit) => {
                app.log.line("quit");
                return 0;
            }
            _ => None,
        };
        if let Some(folder) = open {
            // the world needs the memory: the panorama goes, the GUI is freed while it builds
            panorama = None;
            let mut quit = play(app, &folder);
            // through a portal: the other dimension opened (a fresh heap for it)
            while quit == Ok(true) && app.gui.is_some() {
                release_assets(app);
                quit = play(app, &folder);
            }
            if quit.is_err() || app.gui.is_none() {
                return 1;
            }
            // the world's memory, all of it: its assets went with the world
            release_assets(app);
            app.log.line("back at the title");
            panorama = Panorama::load(&app.data).ok();
            menu.open(Screen::Title);
            last = Instant::now();
            continue;
        }
        match panorama.as_mut() {
            Some(p) => {
                p.turn(dt);
                p.draw(&mut app.screen);
            }
            None => app.screen.fill(0),
        }
        let Some(gui) = app.gui.as_mut() else { return 1 };
        gui.cache_limit = menu::MENU_IMAGE_KB[app.settings.menu_images as usize] << 10;
        let mut batch = gui.batch();
        menu.draw(gui, &mut batch, &app.settings);
        if app.settings.touch_menus {
            menu::pointer(gui, &mut batch, app.pointer.0, app.pointer.1);
        }
        gui.draw(&batch, &mut app.screen);
        blit(&app.screen);
    }
}

/// The folder (under saves, hidden from Select World) a server's world is played in.
pub const MULTIPLAYER_FOLDER: &str = "_multiplayer";

/// Multiplayer: waits for hzbridge on the laptop, until the server has said
/// who we are, where we are and sent the first chunks; then the folder to
/// `play` (the link in `app.net`). None: cancelled or refused (shown).
fn multiplayer(app: &mut App) -> Option<String> {
    let Some(mut net) = crate::net::Net::open() else {
        ndless_rt::msgbox("Horizon", "Multiplayer needs a TI-Nspire CX II and its USB cable to a computer running hzbridge.");
        return None;
    };
    app.log.line("multiplayer: waiting for the laptop");
    let started = Instant::now();
    let mut status = String::from("Connecting to the laptop...");
    let mut spawn: Option<([f64; 3], f32, f32)> = None;
    loop {
        let (_, nav) = app.poll(true);
        if nav.back {
            app.log.line(&format!("multiplayer: cancelled ({} packets, {} dropped, {} answers, {} bad, {} KB, join {})", net.packets, net.dropped, net.answers, net.bad, net.bytes_in >> 10, net.join.is_some()));
            net.close();
            return None;
        }
        let me = crate::net::Me { radius: 2, ..Default::default() };
        net.pump(&me, 30);
        for d in net.diag.drain(..) {
            app.log.line(&format!("net: {d}"));
        }
        // what came while joining is kept for the game (entities, blocks), but
        // where the server put the player is wanted now
        let mut refused = None;
        for r in &net.records {
            match r {
                crate::net::Record::Teleport { pos, yaw, pitch, n } => {
                    spawn = Some((*pos, *yaw, *pitch));
                    net.teleports = *n;
                }
                crate::net::Record::Disconnect(why) => refused = Some(why.clone()),
                _ => {}
            }
        }
        if let Some(why) = refused {
            net.close();
            app.log.line(&format!("multiplayer: refused: {why} ({} answers, {} bad, {} KB)", net.answers, net.bad, net.bytes_in >> 10));
            ndless_rt::msgbox("Horizon", &format!("Could not join the server:\n{why}"));
            return None;
        }
        if net.seen {
            status = match (&net.join, spawn) {
                (None, _) => "Joining the server...".into(),
                (Some(_), None) => "Logging in...".into(),
                (Some(_), Some(_)) => format!("Loading terrain... ({} chunks)", net.chunks.len()),
            };
        } else if started.elapsed().as_secs() > 4 {
            status = "Start hzbridge on the computer".into();
        }
        if let (Some(join), Some((pos, _, _))) = (net.join.clone(), spawn) {
            // the chunks around the player are there: in
            let (cx, cz) = ((pos[0].floor() as i32).div_euclid(16), (pos[2].floor() as i32).div_euclid(16));
            if net.chunks.contains_key(&(cx, cz)) {
                let dir = worlds::saves(&app.data).join(MULTIPLAYER_FOLDER);
                let _ = std::fs::remove_dir_all(&dir);
                let mode = match join.gamemode {
                    1 => GameMode::Creative,
                    3 => GameMode::Spectator,
                    _ => GameMode::Survival,
                };
                let level = Level { name: "Multiplayer".into(), seed: 0, mode, hardcore: false, difficulty: 2, commands: false, last_played: worlds::now_ms(), player: None, area: 0, bonus_chest: false, structures: false };
                if let Err(e) = std::fs::create_dir_all(&dir).and_then(|_| level.save(&dir)) {
                    net.close();
                    ndless_rt::msgbox("Horizon", &format!("Could not make the multiplayer folder:\n{e}"));
                    return None;
                }
                app.log.line(&format!("multiplayer: joined {} as entity {}, at {:.1} {:.1} {:.1}", join.dimension, join.entity_id, pos[0], pos[1], pos[2]));
                app.net = Some(net);
                return Some(MULTIPLAYER_FOLDER.into());
            }
            // and asked for while waiting
            net.want(cx, cz);
        }
        let Some(gui) = app.gui.as_mut() else { return None };
        let mut batch = gui.batch();
        menu::message(gui, &mut batch, &status);
        batch.text(&gui.atlas, "Esc: cancel", 4.0, 228.0, 0xFFAA_AAAA, true);
        gui.draw(&batch, &mut app.screen);
        blit(&app.screen);
    }
}

/// Opens the save in `folder`: build its world (the dimension the player is
/// in), then play until Save and Quit (Ok(false)), through a portal
/// (Ok(true): saved, the other dimension to open), or an error, already
/// shown (Err).
fn play(app: &mut App, folder: &str) -> Result<bool, ()> {
    // multiplayer: the server's world (net.rs), the link from `multiplayer`
    let mut net = app.net.take();
    let net_spawn = net.as_ref().and_then(|n| n.records.iter().rev().find_map(|r| match r {
        crate::net::Record::Teleport { pos, yaw, pitch, .. } => Some((*pos, *yaw, *pitch)),
        _ => None,
    }));
    let dir = worlds::saves(&app.data).join(folder);
    let Some(mut level) = Level::load(&dir) else {
        app.log.line(&format!("no level.dat in {folder}"));
        ndless_rt::msgbox("Horizon", &format!("Could not read the world \"{folder}\"."));
        return Ok(false);
    };
    // the dimension: the Nether's blocks, edits and entities in DIM-1
    let nether = level.player.as_ref().is_some_and(|p| p.nether);
    let end = !nether && level.player.as_ref().is_some_and(|p| p.end);
    let ddir = if nether { dir.join(crate::nether::DIR) } else if end { dir.join(crate::end::DIR) } else { dir.clone() };
    let _ = std::fs::create_dir_all(&ddir);
    let paths = Paths {
        worldgen: app.data.join("worldgen"),
        pack: app.data.join("nspire.pack"),
        atlas: app.data.join("nspire.atlas"),
        world: dir.join(worlds::CHUNKS_FILE),
        root: app.data.clone(),
    };
    let mut creative = level.mode == GameMode::Creative;
    let edits = if net.is_some() { crate::blocks::Edits::default() } else { crate::blocks::Edits::load(&ddir) };
    // assets, the world, collisions, motion (a world being made reports
    // its own steps, "making the world k/n")
    let total = 4;
    let mut step = 0;
    // The loading screen is drawn once with Horizon's GUI, which is then
    // freed while the world is built (both don't fit); only its bar moves.
    let mut background = vec![0u16; 320 * 240];
    {
        let gui = app.gui.as_mut().ok_or(())?;
        let mut batch = gui.batch();
        menu::loading(gui, &mut batch, &horizon_render_core::lang::get_or("multiplayer.downloadingTerrain", "Loading terrain..."), 0, 1);
        gui.draw(&batch, &mut background);
    }
    app.gui = None;
    crate::lang_files::unload();
    app.screen.copy_from_slice(&background);
    blit(&app.screen);
    // Horizon's assets, held by the app from here: they are freed with the
    // registry they leak (`release_assets`) however the world ends, errors too
    let assets = match app.assets.clone() {
        Some(a) => a,
        None => match horizon_render_core::assets::Assets::load(&paths.root) {
            Ok(a) => std::sync::Arc::new(a),
            Err(e) => {
                app.log.line(&format!("assets error: {e}"));
                ndless_rt::msgbox("Horizon", &format!("Could not load the assets:\n{e}"));
                return Err(());
            }
        },
    };
    app.assets = Some(assets.clone());
    let assets = Some(assets);
    let App { log, screen, .. } = app;
    let mut progress = |what: &str, log: &mut Log, screen: &mut [u16]| {
        log.line(what);
        let made = what.strip_prefix("making the world ").and_then(|f| f.split_once('/')).and_then(|(k, n)| Some((k.parse().ok()?, n.parse().ok()?)));
        let (k, n) = match made {
            Some(f) => f,
            // the steps around it, only once it is made
            None if what.starts_with("generator") || what.ends_with("tables") || what == "render assets" || what == "decorated" || what == "meshed" => return,
            None => {
                step += 1;
                (step, total)
            }
        };
        screen.copy_from_slice(&background);
        menu::loading_bar(screen, k, n);
        blit(screen);
    };
    // the chunks around where the player was (the spawn's in a new world)
    // back from dying in the Nether (`arriving` 3): at the world spawn
    let respawning = level.player.as_ref().is_some_and(|p| p.arriving == 3);
    let centre = level.player.as_ref().filter(|_| !respawning).map(|p| [(p.pos[0].floor() as i32).div_euclid(16), (p.pos[2].floor() as i32).div_euclid(16)]);
    // an endless world: the 3x3 chunks around the player shown (5x5 at the
    // larger Render Distances is untested for memory yet)
    let radius = 1;
    crate::structures::ENABLED.store(level.structures, std::sync::atomic::Ordering::Relaxed);
    let scene = if let Some(n) = net.as_ref() {
        let (pos, _, _) = net_spawn.unwrap_or(([0.0, 80.0, 0.0], 0.0, 0.0));
        let biomes = n.join.as_ref().map_or(Vec::new(), |j| j.biomes.clone());
        crate::scene::build_net(&paths, &biomes, [pos[0].floor() as i32, pos[1].floor() as i32, pos[2].floor() as i32], radius, assets.clone(), &mut |what| progress(what, log, screen))
    } else if end {
        crate::scene::build_end(&paths, level.seed, &ddir, centre.unwrap_or([crate::end::SPAWN[0] >> 4, crate::end::SPAWN[2] >> 4]), radius, assets.clone(), &mut |what| progress(what, log, screen))
    } else if nether {
        crate::scene::build_nether(&paths, level.seed, &ddir, centre.unwrap_or([0, 0]), radius, assets.clone(), &mut |what| progress(what, log, screen))
    } else if level.area == 0 {
        crate::scene::build_endless(&paths, level.seed, centre, radius, assets.clone(), &mut |what| progress(what, log, screen))
    } else {
        build(&paths, level.area, level.seed, centre, assets.clone(), &mut |what| progress(what, log, screen))
    };
    let mut scene = match scene {
        Ok(s) => s,
        Err(e) => {
            log.line(&format!("error: {e}"));
            ndless_rt::msgbox("Horizon", &format!("Could not build the world:\n{e}"));
            return Err(());
        }
    };
    let quads: usize = scene.meshes.iter().map(|m| (m.solid.len() + m.translucent.len()) / 4).sum();
    log.line(&format!("world: {} sections, {quads} quads", scene.meshes.len()));
    app.assets = Some(scene.assets.clone());
    let chunks = std::mem::take(&mut scene.chunks);
    let player = Player::new(&paths.root, scene.assets.clone(), chunks, scene.spawn, &mut |what| {
        progress(what, log, screen)
    });
    let mut player = match player {
        Ok(p) => p,
        Err(e) => {
            log.line(&format!("player error: {e}"));
            ndless_rt::msgbox("Horizon", &format!("Could not load the player:\n{e}"));
            return Err(());
        }
    };
    player.set_creative(creative);
    // a hardcore world's player after dying watches (`GameType.SPECTATOR`)
    let mut spectator = level.mode == GameMode::Spectator;
    if spectator {
        player.set_spectator();
    }
    if let Some(saved) = level.player.as_ref()
        && let Err(e) = player.restore(saved)
    {
        log.line(&format!("restore player: {e}"));
    }
    if respawning {
        if let Err(e) = player.respawn(scene.spawn) {
            log.line(&format!("respawn: {e}"));
        }
        player.set_creative(creative);
        if spectator {
            player.set_spectator();
        }
    }
    // a world from before its area was made walked out of it: back to the spawn
    let p = player.motion.position;
    if let Some(stream) = scene.stream.as_ref()
        && !stream.area.contains((p.x.floor() as i32).div_euclid(16), (p.z.floor() as i32).div_euclid(16))
    {
        log.line(&format!("{:.0} {:.0} is outside the world's area: at the spawn", p.x, p.z));
        player.motion.position = Vec3::new(f64::from(scene.spawn[0]) + 0.5, f64::from(scene.spawn[1]), f64::from(scene.spawn[2]) + 0.5);
    }
    // Horizon's block simulation: placing, using, neighbour updates, ticks
    // (without its tables, blocks are only set and cleared). Before the GUI,
    // while the heap is in few pieces.
    let sim = if net.is_some() { Err("multiplayer: the server's".into()) } else { crate::level::Level::load(&app.data, scene.assets.registry, &player.world, level.seed) };
    let sim = match sim {
        Ok(s) => {
            log.line("block simulation");
            Some(s)
        }
        Err(e) => {
            log.line(&format!("block simulation error: {e}"));
            None
        }
    };
    crate::lang_files::load(&app.data);
    log.line("mem: lang files");
    // Horizon's GUI again, for the HUD and the pause menu
    match Gui::load(&app.data) {
        Ok(g) => app.gui = Some(g),
        Err(e) => {
            log.line(&format!("gui error: {e}"));
            ndless_rt::msgbox("Horizon", &format!("Could not load the menus:\n{e}"));
            return Err(());
        }
    }
    log.line("mem: gui");
    // breaking and placing: the lone-block meshes, the world's edits
    let models = match crate::blocks::BlockModels::load(&app.data) {
        Ok(m) => m,
        Err(e) => {
            log.line(&format!("blocks error: {e}"));
            ndless_rt::msgbox("Horizon", &format!("Could not load the block models:\n{e}"));
            return Err(());
        }
    };
    let mut models = models;
    models.tints = scene.tints.clone();
    log.line("mem: block models");
    // Horizon's items: recipes, drops, tools, creative tabs
    let db = match crate::items::ItemDb::load(&app.data) {
        Ok(d) => d,
        Err(e) => {
            log.line(&format!("items error: {e}"));
            ndless_rt::msgbox("Horizon", &format!("Could not load the items:\n{e}"));
            return Err(());
        }
    };
    log.line("mem: items");
    // dropped items (Horizon's ItemEntity)
    let drops = if net.is_some() { Err("multiplayer: the server's".into()) } else { crate::drops::Drops::load(&app.data, level.seed) };
    let drops = match drops {
        Ok(d) => Some(d),
        Err(e) => {
            log.line(&format!("dropped items error: {e}"));
            None
        }
    };
    log.line("mem: dropped items");
    let mut inter = Interact::new(models, edits, db, sim, drops, &player);
    if net.is_some() {
        inter.net_out = Some(Vec::new());
    }
    log.line("mem: interact");
    // particles over the GUI pack's sprites
    if let Some(gui) = app.gui.as_ref() {
        inter.particles = Some(crate::particles::Particles::new(&app.data, &gui.atlas.sprites, app.settings.particles));
    }
    log.line("mem: particles");
    // the player's changes to the chunks held
    let held: Vec<(i32, i32)> = player.world.chunks.keys().copied().collect();
    for (x, z) in held {
        inter.restore_edits(&mut player.world, &mut scene.meshes, x, z);
    }
    // blocks' ambient effects (torch flames, smoke, drips, falling leaves)
    match crate::ambient::Ambient::load(&app.data, player.registry()) {
        Ok(a) => inter.set_ambient(a, &player.world),
        Err(e) => log.line(&format!("ambient effects error: {e}")),
    }
    log.line("ambient effects");
    // the mobs (Horizon's mob code): types, textures and loot read as needed;
    // the chunks already in get their mobs (or, never seen, their animals)
    // Performance's Mobs: None leaves the mob code out (their saves stay as they are)
    let mobs = if app.settings.mobs >= 3 { Err("off in Performance".into()) } else { crate::mobs::Mobs::load(&app.data, level.seed, Some(player.registry())) };
    match mobs {
        Ok(mut m) if net.is_some() => {
            // multiplayer: only the server's entities (puppets), none made here
            apply_mob_settings(&mut m, &app.settings);
            m.spawning = false;
            inter.db.equip = m.uses.equip.clone();
            inter.db.worn = m.uses.worn.clone();
            inter.mobs = Some(m);
        }
        Ok(mut m) => {
            m.difficulty = level.difficulty;
            apply_mob_settings(&mut m, &app.settings);
            let db = &inter.db;
            m.stands.load(&ddir.join(crate::armor_stands::FILE), &|id, count, components| {
                db.saved(id, count.min(255) as u8, components).map_or_else(|| horizon_motion_core::items::ItemStack::new(id, count), |s| db.stack(s))
            });
            m.carts.load(&ddir.join(crate::carts::FILE), &|id, count, components| {
                db.saved(id, count.min(255) as u8, components).map_or_else(|| horizon_motion_core::items::ItemStack::new(id, count), |s| db.stack(s))
            });
            m.nether = nether;
            // what the inventory screens and wearing read of the items
            inter.db.equip = m.uses.equip.clone();
            inter.db.worn = m.uses.worn.clone();
            m.open_store(&ddir);
            inter.mobs = Some(m);
            let held: Vec<(i32, i32)> = player.world.chunks.keys().copied().collect();
            for (x, z) in held {
                inter.with_mobs(&mut player, |m, env| m.chunk_loaded(env, x, z));
            }
        }
        Err(e) => log.line(&format!("mobs error: {e}")),
    }
    log.line("mem: mobs");
    // the fishing rod's hook (its loot read on the first cast)
    inter.fishing = crate::fishing::Fishing::new(&app.data);
    inter.fishing.biome_names = scene.biome_names();
    inter.block_loot = crate::block_loot::BlockLoot::open(&app.data, level.seed).ok();
    // the Nether: no sky light, its block rules (`Dimension::Nether`)
    inter.models.lighting.sky = !nether;
    inter.models.outside = if nether { player.default_state("minecraft:netherrack") } else { None };
    crate::scene::set_nether_light(nether);
    // the End: no sky light, always bright
    crate::scene::set_end_light(end);
    if end {
        inter.models.lighting.sky = false;
        // the dragon fight (dragon.rs), its state in the End's folder
        if let Some(g) = scene.endless.as_mut().and_then(|e| e.end.as_mut()) {
            inter.dragon = Some(crate::dragon::Fight::open(&ddir, level.seed, g.podium_y(), g.spikes().to_vec()));
        }
    }
    if let Some(l) = inter.level.as_mut() {
        l.nether = nether;
    }
    inter.portal.cooldown = level.player.as_ref().map_or(0, |p| p.portal_cooldown);
    // the strongholds an Eye of Ender flies to
    inter.seed = level.seed;
    // the paintings: the variants, then this dimension's
    inter.paintings = crate::paintings::Paintings::load(&app.data);
    inter.paintings.load_saved(&ddir.join(crate::paintings::FILE));
    inter.cushions.load(&ddir.join(crate::cushions::FILE));
    inter.root = app.data.clone();
    inter.load_trades(&ddir.join("trades.tns"));
    // the player's statistics and advancements
    inter.stats = crate::stats::Stats::load(&dir.join(crate::stats::FILE));
    inter.adv = crate::advance::Advancements::load(&app.data, &dir);
    // the world's game rules (`data/minecraft/game_rules.dat`)
    inter.set_rules(crate::rules::GameRules::load(&dir), &mut player);
    inter.storage.cooking = crate::storage::Cooking::load(&app.data);
    inter.storage.load(&ddir.join(crate::storage::FILE), &inter.db);
    inter.simulation = i32::from(app.settings.simulation);
    inter.ambient_effects = app.settings.ambient;
    // Performance's Block Textures 8x8: the atlas halved in memory
    if app.settings.block_textures == 1 {
        scene.atlas.halve_in_place();
        log.line("block textures at 8x8");
    }
    // the first-person hand (Horizon's arm and held items)
    let mut hand = match crate::hand::FirstPerson::load(&app.data) {
        Ok(h) => Some(h),
        Err(e) => {
            log.line(&format!("hand error: {e}"));
            None
        }
    };
    // an endless world: the land around the player made and meshed before the first frame
    if scene.endless.is_some() {
        let p = player.motion.position;
        if level.player.is_none() || p.y < -64.0 {
            player.motion.position = Vec3::new(f64::from(scene.spawn[0]) + 0.5, f64::from(scene.spawn[1]), f64::from(scene.spawn[2]) + 0.5);
        }
        if let Some((pos, yaw, pitch)) = net_spawn {
            player.motion.position = Vec3::new(pos[0], pos[1], pos[2]);
            player.motion.yaw = yaw;
            player.motion.head_yaw = yaw;
            player.motion.pitch = pitch;
        }
        if let Err(e) = crate::interact::stream_endless(&mut scene, &mut player, &mut inter, true) {
            log.line(&format!("endless world error: {e}"));
        }
        // a new world with Bonus Chest: the chest by the spawn (`ServerLevel`'s
        // `setInitialSpawn`, `BonusChestFeature`), once, in the Overworld
        if level.bonus_chest && level.player.is_none() && !nether {
            let at = inter.place_bonus_chest(&mut player, &mut scene.meshes, scene.spawn, level.seed);
            log.line(&format!("bonus chest: {at:?}"));
        }
        // through a portal: its other end found or built here
        // into the End (`arriving` 4): `ServerLevel.makeObsidianPlatform`, the
        // 5x5 of obsidian under the spawn and the air over it, each time
        if end && level.player.as_ref().is_some_and(|p| p.arriving == 4) {
            let [sx, sy, sz] = crate::end::SPAWN;
            if let (Some(obsidian), Some(air)) = (player.default_state("minecraft:obsidian"), player.default_state("minecraft:air")) {
                let mut list = Vec::new();
                for x in sx - 2..=sx + 2 {
                    for z in sz - 2..=sz + 2 {
                        for dy in -1..=2 {
                            list.push(([x, sy + dy, z], if dy == -1 { obsidian } else { air }));
                        }
                    }
                }
                inter.set_blocks(&mut player, &mut scene.meshes, &list);
            }
            player.motion.position = Vec3::new(f64::from(sx) + 0.5, f64::from(sy), f64::from(sz) + 0.5);
            // `ChangeDimensionTrigger` into the End
            inter.adv_with(&player, |a, w, _| a.changed_dimension("minecraft:overworld", "minecraft:the_end", w));
            log.line("arrived in the End");
        }
        if let Some(axis) = level.player.as_ref().map(|p| p.arriving).filter(|&a| a == 1 || a == 2) {
            inter.arrive(&mut player, &mut scene.meshes, nether, axis == 1);
            // `ChangeDimensionTrigger`
            let (from, to) = if nether { ("minecraft:overworld", "minecraft:the_nether") } else { ("minecraft:the_nether", "minecraft:overworld") };
            inter.adv_with(&player, |a, w, _| a.changed_dimension(from, to, w));
            let p = player.motion.position;
            log.line(&format!("arrived through a portal at {:.1} {:.1} {:.1}", p.x, p.y, p.z));
            if let Err(e) = crate::interact::stream_endless(&mut scene, &mut player, &mut inter, true) {
                log.line(&format!("endless world error: {e}"));
            }
        }
    }
    log.line("ready");

    // 20 game ticks a second, a frame whenever there's time; paused, no ticks
    let (rw, rh) = menu::RESOLUTIONS[app.settings.resolution as usize];
    let mut r = Raster::new(rw, rh, app.settings.view_blocks());
    apply_raster_settings(&mut r, &app.settings);
    // Frame Generation (raster.rs `Warp`): the frame being drawn in slices,
    // the last whole one shown moved to the camera; the last whole frame's
    // drawing time, the last loop's length and its slice (ms)
    let mut warp: Option<crate::raster::Warp> = None;
    let mut job: Option<crate::raster::RenderJob> = None;
    let (mut render_ms, mut job_ms, mut slice_ms) = (60.0f32, 0.0f32, 0.0f32);
    let mut loop_at = Instant::now();
    let mut loop_ms = 60.0f32;
    // where a shown frame's time went, summed over the 32 frames between log
    // lines (ms): the world (slice), warp + present, overlays + HUD, blit, all
    let mut prof = [0f32; 5];
    let mut overlay_at = Instant::now();
    // the Nether's fog: its biome's colour where the player is
    let biome_names = scene.biome_names();
    let nether_fog = |player: &Player| {
        let p = player.motion.position;
        let id = player.world.chunks.get(&((p.x.floor() as i32) >> 4, (p.z.floor() as i32) >> 4)).map_or(0, |c| c.biome(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32));
        crate::nether::fog_colour(biome_names.get(&id).map_or("", String::as_str))
    };
    let mut fog_now = 0u32;
    // the End's fog: `EndEffects`' 0xA080A0 at its darkness (0.15)
    if end {
        r.set_foggy(0x0018_1318);
        apply_raster_settings(&mut r, &app.settings);
    }
    if nether {
        fog_now = nether_fog(&player);
        r.set_foggy(fog_now);
        apply_raster_settings(&mut r, &app.settings);
    }
    // the animated textures (fire, water, lava...): their frames from flash
    let mut animations = if app.settings.animated { crate::atlas::Animations::open(&app.data.join(crate::atlas::ANIMATIONS)) } else { None };
    inter.stream_budget_ms = menu::LOADING_MS[app.settings.loading as usize];
    let (mut fps, mut fps_frames, mut fps_since) = (0u32, 0u32, Instant::now());
    let mut hud = Hud::default();
    hud.creative = creative;
    hud.hardcore = level.hardcore;
    hud.spectator = spectator;
    inter.inv.selected = level.player.as_ref().map_or(0, |p| p.selected.clamp(0, 8) as usize);
    // the inventory as saved, or creative's blocks in a new world
    match level.player.as_ref() {
        Some(p) if !p.inventory.is_empty() => {
            for (slot, id, count, components) in &p.inventory {
                if let Some(stack) = inter.db.saved(id, *count, components.as_ref())
                    && let Some(s) = inter.inv.place(*slot)
                {
                    *s = Some(stack);
                }
            }
        }
        _ if creative => inter.creative_hotbar(),
        _ => {}
    }
    // the effects the player had (`active_effects`)
    if let Some(p) = level.player.as_ref() {
        inter.potions.load(&mut player, &p.effects);
        inter.xp.experience = horizon_motion_core::entities::Experience { level: p.xp_level, progress: p.xp_progress, total: p.xp_total };
        inter.xp.seed = p.xp_seed;
    }
    // an open container screen (inventory, crafting table, creative)
    let mut container: Option<Container> = None;
    // the world's last frame while a screen is open
    // under a screen the world stands still: its image stays in the
    // rasterizer and is shown again (no copy of the screen kept: 150 KB)
    let mut frozen = false;
    // presses since the last tick (a tap shorter than a tick still counts)
    let mut pressed = 0u32;
    let mut held_before = 0u32;
    // Toggle Sneak / Sprint: the keys last frame, and the toggled states
    let (mut toggle_before, mut toggled_sneak, mut toggled_sprint) = (0u32, false, false);
    let mut menu = Menu::new(&app.data);
    let mut paused = false;
    // the chat and commands (T, or / for a command)
    let mut chat = crate::commands::Chat::default();
    // multiplayer: the chat is the server's; its entities by the server's id
    // (the mob ids of their puppets); its health and food for the player
    if net.is_some() {
        chat.to_server = Some(Vec::new());
    }
    let mut puppet_ids: std::collections::HashMap<i32, u32> = std::collections::HashMap::new();
    let mut net_health: Option<(f32, u8, f32)> = None;
    let mut net_gone: Option<String> = None;
    // dead: the death screen is up (`Screen::Dead`); the world stands still
    // behind it while the view tilts over (`deathTime`)
    let mut dead = false;
    // immediate_respawn: the death screen skipped
    let mut respawn_now = false;
    // Respawn in the Nether: the overworld opens at its spawn
    let mut respawn_home = false;
    // the dimension's floor, under which the player dies (`Entity.checkBelowWorld`)
    let bottom_y = if nether { 0 } else { -64 };
    let tick = Duration::from_millis(50);
    let mut last = Instant::now();
    let started = Instant::now();
    let mut behind = Duration::ZERO;
    let mut previous = player.motion.position;
    let (mut frames, mut ticks) = (0u32, 0u32);
    // the game ticks' time (blocks, mobs, items), logged with the heap
    let (mut tick_time, mut tick_worst) = (Duration::ZERO, Duration::ZERO);
    // an endless world has no edge (Minecraft's border: 30 million blocks)
    let bounds = scene.stream.as_ref().map_or([-3.0e7, -3.0e7, 3.0e7, 3.0e7], |s| s.area.bounds());
    loop {
        // through a portal: saved, and the other dimension opened
        if inter.travel.is_some() || inter.end_travel {
            break;
        }
        // multiplayer: what the player did to the server, what the server did back
        if let Some(n) = net.as_mut() {
            if let Some(out) = inter.net_out.as_mut() {
                for (k, d) in out.drain(..) {
                    n.event(k, &d);
                }
            }
            if let Some(lines) = chat.to_server.as_mut() {
                for l in lines.drain(..) {
                    n.event(crate::net::EV_CHAT, l.as_bytes());
                }
            }
            if let Some(nw) = scene.endless.as_mut().and_then(|e| e.net.as_mut()) {
                for (x, z) in nw.want.drain(..) {
                    n.want(x, z);
                }
            }
            let m = &player.motion;
            let me = crate::net::Me {
                in_game: true,
                pos: [m.position.x, m.position.y, m.position.z],
                yaw: m.yaw,
                pitch: m.pitch,
                on_ground: m.ground.on_ground,
                collided: m.collision.horizontal,
                input: 0,
                slot: inter.inv.selected as u8,
                radius: 2,
            };
            let alive = n.pump(&me, 4);
            for d in n.diag.drain(..) {
                app.log.line(&format!("net: {d}"));
            }
            if !alive {
                chat.say("Lost the link to the laptop: waiting for it...".into(), crate::commands::RED);
            }
            if let Some(nw) = scene.endless.as_mut().and_then(|e| e.net.as_mut()) {
                for (k, v) in n.chunks.drain() {
                    nw.chunks.insert(k, v);
                }
            }
            while let Some(rec) = n.records.pop_front() {
                use crate::net::Record as R;
                match rec {
                    R::Join(j) => {
                        app.log.line(&format!("multiplayer: (re)joined {} as {}", j.dimension, j.entity_id));
                    }
                    R::Forget(x, z) => crate::interact::net_forget(&mut scene, &mut player, &mut inter, x, z),
                    R::Block(p, state) => inter.net_block(&mut player, &mut scene.meshes, p, state),
                    R::Teleport { pos, yaw, pitch, n: count } => {
                        player.motion.position = Vec3::new(pos[0], pos[1], pos[2]);
                        player.motion.velocity = Vec3::ZERO;
                        player.motion.yaw = yaw;
                        player.motion.head_yaw = yaw;
                        player.motion.pitch = pitch;
                        previous = player.motion.position;
                        n.teleports = count;
                    }
                    R::EntAdd { id, kind, name, pos, yaw, pitch: _, head } => {
                        if let Some(m) = inter.mobs.as_mut() {
                            // sent again after a resync: the old one goes
                            if let Some(old) = puppet_ids.remove(&id) {
                                m.puppet_remove(old);
                            }
                            if kind == "minecraft:player" {
                                m.add_player(id, &name, pos, yaw, head);
                            } else if let Some(mid) = m.add_puppet(&kind, pos, yaw, head) {
                                puppet_ids.insert(id, mid);
                            }
                        }
                    }
                    R::EntMove { id, pos, yaw, pitch, head, .. } => {
                        if let Some(m) = inter.mobs.as_mut()
                            && !m.player_move(id, pos, yaw, pitch, head)
                            && let Some(&mid) = puppet_ids.get(&id)
                        {
                            m.puppet_move(mid, pos, yaw, pitch, head);
                        }
                    }
                    R::EntRemove(id) => {
                        if let Some(m) = inter.mobs.as_mut()
                            && !m.player_remove(id)
                            && let Some(mid) = puppet_ids.remove(&id)
                        {
                            m.puppet_remove(mid);
                        }
                    }
                    R::Chat(t) => chat.say(t, crate::commands::WHITE),
                    R::Health { health, food, saturation } => net_health = Some((health, food, saturation)),
                    R::GameMode(g) => {
                        creative = g == 1;
                        spectator = g == 3;
                        player.set_creative(creative);
                        player.motion.spectator = spectator;
                        if spectator {
                            player.set_spectator();
                        }
                        hud.creative = creative;
                        hud.spectator = spectator;
                    }
                    R::Time(_) => {}
                    R::Disconnect(why) => net_gone = Some(why),
                }
            }
            // the server's health and food over what was worked out here
            if let Some((h, f, s)) = net_health {
                let _ = player.motion.set_health(h, false);
                player.motion.health.food.food = i32::from(f);
                player.motion.health.food.saturation = s;
            }
            // portals and the End are the server's to take the player through
            inter.travel = None;
            inter.end_travel = false;
            if let Some(why) = net_gone.take() {
                app.log.line(&format!("multiplayer: {why}"));
                ndless_rt::msgbox("Horizon", &format!("Disconnected:\n{why}"));
                break;
            }
        }
        // `LivingEntity.die`: no health left (or fell out of the world)
        player.read_events();
        if !dead && !creative && !spectator && (player.motion.health.health() <= 0.0 || player.motion.position.y < f64::from(bottom_y - 64)) {
            // a still-open screen's grid and carried stack go back first
            if let Some(mut c) = container.take() {
                let close = Nav { back: true, ..Nav::default() };
                c.input(&close, &mut inter.inv, &inter.db);
            }
            paused = false;
            let message = player.death_message(bottom_y);
            let _ = player.motion.set_health(0.0, false);
            let score = inter.died(&player);
            // the reward is in the orbs: none kept (a reopened save can't drop it
            // twice); with keep_inventory the levels stay
            if !inter.rules.bool("keep_inventory") {
                inter.xp.experience = Default::default();
            }
            respawn_now = inter.rules.bool("immediate_respawn") && !level.hardcore;
            player.death_time = Some(0);
            menu.died(message.clone(), score, level.hardcore);
            dead = true;
            app.log.line(&format!("died: {message} (score {score})"));
            // `ServerPlayer.die`: the death message in the chat too (show_death_messages)
            chat.close();
            if inter.rules.bool("show_death_messages") {
                chat.say(message, crate::commands::WHITE);
            }
        }
        let (input, nav) = app.poll(paused || container.is_some() || dead || chat.open);
        let now = Instant::now();
        let dt = now - last;
        last = now;
        if dead {
            let action = if std::mem::take(&mut respawn_now) { Some(Action::Respawn) } else { menu.input(&nav, &mut app.settings) };
            match action {
                Some(Action::Respawn) => {
                    // ServerGamePacketListenerImpl.handleClientCommand: a hardcore
                    // world's respawned player only watches
                    if level.hardcore {
                        spectator = true;
                        level.mode = GameMode::Spectator;
                    }
                    if nether {
                        // PlayerList.respawn: no bed or anchor, so the overworld's spawn
                        respawn_home = true;
                        break;
                    }
                    // LocalPlayer.respawn: KeyMapping.resetToggleKeys
                    (toggled_sneak, toggled_sprint) = (false, false);
                    // multiplayer: the server respawns the player (and says where)
                    if let Some(out) = inter.net_out.as_mut() {
                        out.push((crate::net::EV_RESPAWN, Vec::new()));
                        net_health = None;
                    }
                    if let Err(e) = player.respawn(scene.spawn) {
                        app.log.line(&format!("respawn error: {e}"));
                        return Err(());
                    }
                    player.set_creative(creative);
                    if spectator {
                        player.set_spectator();
                    }
                    hud.spectator = spectator;
                    inter.respawned(&mut player);
                    if scene.endless.is_some()
                        && let Err(e) = crate::interact::stream_endless(&mut scene, &mut player, &mut inter, true)
                    {
                        app.log.line(&format!("endless world error: {e}"));
                    }
                    previous = player.motion.position;
                    dead = false;
                    frozen = false;
                    behind = Duration::ZERO;
                    app.log.line(if spectator { "respawned as a spectator" } else { "respawned" });
                }
                Some(Action::QuitToTitle) => break,
                _ => {}
            }
            // `LivingEntity.tickDeath`: the tilt over 20 ticks
            behind += dt;
            while behind >= tick {
                behind -= tick;
                if let Some(t) = player.death_time.as_mut() {
                    *t = (*t + 1).min(20);
                }
            }
            held_before = input;
            pressed = 0;
        } else if paused {
            let action = menu.input(&nav, &mut app.settings);
            // World Options' Allow Commands (as Open to LAN's "Allow Cheats")
            // the Game Rules screen's changes (InWorldGameRulesScreen's Done)
            if menu.rules != inter.rules {
                inter.set_rules(menu.rules.clone(), &mut player);
                app.log.line("game rules changed");
            }
            if menu.commands != level.commands {
                level.commands = menu.commands;
                app.log.line(&format!("commands {}", level.commands));
            }
            // World Options' difficulty: the world's and the mobs'
            if menu.difficulty != level.difficulty && !level.hardcore {
                level.difficulty = menu.difficulty;
                if let Some(m) = inter.mobs.as_mut() {
                    m.difficulty = level.difficulty;
                }
                app.log.line(&format!("difficulty {}", level.difficulty));
            }
            match action {
                Some(Action::Resume) => paused = false,
                Some(Action::Options) => menu.open(Screen::Options(true)),
                Some(Action::Done) => {
                    app.settings.save(&app.options_file());
                    let (rw, rh) = menu::RESOLUTIONS[app.settings.resolution as usize];
                    r = Raster::new(rw, rh, app.settings.view_blocks());
                    warp = None;
                    job = None;
                    if nether {
                        r.set_foggy(fog_now);
                    }
                    apply_raster_settings(&mut r, &app.settings);
                    inter.stream_budget_ms = menu::LOADING_MS[app.settings.loading as usize];
                    if let Some(p) = inter.particles.as_mut() {
                        p.set(app.settings.particles);
                    }
                    // Performance: what can change while playing
                    inter.ambient_effects = app.settings.ambient;
                    if let Some(m) = inter.mobs.as_mut() {
                        apply_mob_settings(m, &app.settings);
                    }
                    if !app.settings.animated {
                        animations = None;
                    } else if animations.is_none() {
                        animations = crate::atlas::Animations::open(&app.data.join(crate::atlas::ANIMATIONS));
                    }
                    menu.open(Screen::Pause);
                }
                Some(Action::QuitToTitle) => break,
                _ => {}
            }
        } else if chat.open {
            // ChatScreen: the keys type; the world goes on, the player stands still
            let mut ctx = crate::commands::Ctx { player: &mut player, inter: &mut inter, meshes: &mut scene.meshes, level: &mut level, nether };
            let done = chat.input(&nav, &mut ctx);
            if done.mode {
                // `ServerPlayer.setGameMode`: the abilities follow
                creative = level.mode == GameMode::Creative;
                spectator = level.mode == GameMode::Spectator;
                player.set_creative(creative);
                player.motion.spectator = spectator;
                if spectator {
                    player.set_spectator();
                }
                hud.creative = creative;
                hud.spectator = spectator;
                app.log.line(&format!("game mode {:?}", level.mode));
            }
            if done.moved {
                previous = player.motion.position;
                if scene.endless.is_some()
                    && let Err(e) = crate::interact::stream_endless(&mut scene, &mut player, &mut inter, true)
                {
                    app.log.line(&format!("endless world error: {e}"));
                }
            }
            behind += dt;
            let mut n = 0;
            while behind >= tick && n < 3 {
                previous = player.motion.position;
                if let Err(e) = player.tick(keys_from(0)) {
                    app.log.line(&format!("tick error: {e}"));
                    return Err(());
                }
                if let Err(e) = inter.tick(&mut player, &mut scene.meshes, 0, 0, creative || spectator) {
                    app.log.line(&format!("edit error: {e}"));
                }
                chat.tick();
                behind -= tick;
                n += 1;
                ticks += 1;
            }
            if n == 3 {
                behind = Duration::ZERO;
            }
            held_before = input;
            pressed = 0;
        } else if let Some(c) = container.as_mut() {
            // a container screen takes the keys; the world goes on (singleplayer
            // pauses only for the pause menu), the player stands still
            c.levels = inter.xp.experience.level;
            c.creative = creative;
            // a block's screen: its slots as the block has them, then back
            let stores = c.kind.stores();
            if stores {
                inter.holder_refresh(c);
            }
            let result_before = c.block_items().get(2).copied().flatten().map_or(0, |s| s.count);
            let open = c.input(&nav, &mut inter.inv, &inter.db);
            for (item, n) in std::mem::take(&mut c.crafted) {
                inter.stats.add("crafted", &inter.db.items[item as usize].id, i32::from(n));
            }
            if stores {
                inter.holder_store(c, &player, result_before);
            }
            // the trading screen: what its trades did, and the villager's when it closes
            if c.kind == crate::container::Kind::Merchant {
                if open {
                    inter.merchant_events(c, Some(&player));
                } else {
                    inter.merchant_closed(c, Some(&player));
                }
            }
            // what the enchanting table or anvil took: levels, a new seed, wear
            if c.spent != 0 && c.kind == crate::container::Kind::Enchanting {
                inter.stats.custom("enchant_item", 1);
                // `EnchantedItemTrigger`: the item and the levels spent
                if let Some(s) = c.grid().first().copied().flatten() {
                    let it = crate::advance::item_view(&inter.db.stack(s));
                    let levels = c.spent;
                    inter.adv_with(&player, |a, w, me| a.enchanted(me, &it, levels, w));
                }
            }
            if c.spent != 0 {
                inter.xp.take_levels(c.spent);
                c.spent = 0;
            }
            inter.xp.seed = c.seed;
            if let Some(pos) = c.anvil_used.take() {
                inter.anvil_used(&mut player, &mut scene.meshes, pos, creative);
            }
            if !open {
                container = None;
                if let Some(g) = app.gui.as_mut() {
                    g.drop_large();
                }
                app.log.line("inventory closed");
            }
            behind += dt;
            let mut n = 0;
            while behind >= tick && n < 3 {
                previous = player.motion.position;
                if let Err(e) = player.tick(keys_from(0)) {
                    app.log.line(&format!("tick error: {e}"));
                    return Err(());
                }
                if let Some(c) = container.as_mut() {
                    c.tick();
                }
                // the furnaces cook on behind the screen
                inter.tick_storage(&mut player, &mut scene.meshes);
                behind -= tick;
                n += 1;
                ticks += 1;
            }
            if n == 3 {
                behind = Duration::ZERO;
            }
            held_before = input;
            pressed = 0;
        } else if nav.back {
            paused = true;
            menu.open(Screen::Pause);
            // the pause menu's World Options and Statistics
            menu.difficulty = level.difficulty;
            menu.rules = inter.rules.clone();
            menu.stat_values = inter.stats.clone();
            menu.adv_data = inter.adv.screen();
            menu.hardcore = level.hardcore;
            menu.commands = level.commands;
            let p = player.motion.position;
            let secs = ticks / 20;
            menu.stats = vec![
                format!("Time Played: {}:{:02} (this session)", secs / 60, secs % 60),
                format!("Experience Level: {} ({} points)", inter.xp.experience.level, inter.xp.experience.total),
                format!("Position: {:.0} {:.0} {:.0}", p.x, p.y, p.z),
                format!("Dimension: {}", if nether { "The Nether" } else { "Overworld" }),
                format!("Game Mode: {}{}", match level.mode { GameMode::Creative => "Creative", GameMode::Spectator => "Spectator", GameMode::Survival => "Survival" }, if level.hardcore { " (Hardcore)" } else { "" }),
                format!("Blocks Changed: {}", inter.edits.0.len()),
                format!("Mobs Around: {}", inter.mobs.as_ref().map_or(0, |m| m.list.len())),
            ];
        } else if let Some(&c) = nav.text.iter().find(|&&c| c == 't' || c == 'T' || c == '/') {
            // T: the chat, / the chat with a slash (`KeyMapping` chat / command)
            // the parser needs the room (~1.4 MB): the mobs' textures go meanwhile
            if let Some(m) = inter.mobs.as_mut() {
                m.textures.clear();
            }
            chat.open(if c == '/' { "/" } else { "" }, &inter, &player, level.commands);
            app.log.line("chat opened");
        } else if !spectator && nav.text.iter().any(|&c| c == 'e' || c == 'E') {
            // E: the inventory (creative's, in creative)
            let kind = if creative { ContainerKind::Creative } else { ContainerKind::Inventory };
            container = Some(Container::open(kind, &inter.db));
            // the screen's pictures need the room: the mobs' textures go
            // while it is open (the world behind it stands still)
            if let Some(m) = inter.mobs.as_mut() {
                m.textures.clear();
            }
            app.log.line("inventory opened");
        } else {
            behind += dt;
            pressed |= input & !held_before;
            held_before = input;
            // a spectator uses nothing: no breaking, placing or hotbar
            if spectator {
                pressed &= !(keys::BREAK | keys::PLACE | keys::SLOT_LEFT | keys::SLOT_RIGHT);
            }
            let input = if spectator { input & !(keys::BREAK | keys::PLACE) } else { input };
            // Toggle Sneak / Toggle Sprint (`ToggleKeyMapping`): a press flips
            // the key's state, held until pressed again; Hold leaves the key as it is
            let input = {
                let hit = input & !toggle_before;
                toggle_before = input;
                let mut out = input;
                for (on, bit, state) in [(app.settings.toggle_sneak, keys::SINK, &mut toggled_sneak), (app.settings.toggle_sprint, keys::SPRINT, &mut toggled_sprint)] {
                    if !on {
                        *state = false;
                        continue;
                    }
                    if hit & bit != 0 {
                        *state = !*state;
                    }
                    out = if *state { out | bit } else { out & !bit };
                }
                out
            };
            // Auto-Jump (`LocalPlayer.updateAutoJump` behind `canAutoJump`)
            player.motion.auto_jump_enabled = app.settings.auto_jump;
            // hotbar slots (vanilla's scroll wheel / number keys)
            if pressed & keys::SLOT_LEFT != 0 {
                inter.inv.selected = (inter.inv.selected + 8) % 9;
            }
            if pressed & keys::SLOT_RIGHT != 0 {
                inter.inv.selected = (inter.inv.selected + 1) % 9;
            }
            pressed &= !(keys::SLOT_LEFT | keys::SLOT_RIGHT);
            // Q: drop one of the held item, shift+Q (or caps) the whole stack
            // (`Player.drop`: thrown along the look; the arm swings)
            if !spectator
                && let Some(&c) = nav.text.iter().find(|c| **c == 'q' || **c == 'Q')
                && let Some(stack) = inter.inv.selected()
                && let Some(d) = inter.drops.as_mut()
            {
                let n = if c == 'Q' { stack.count } else { 1 };
                d.throw(player.eye(), player.motion.yaw, player.motion.pitch, inter.db.stack(crate::items::Stack { count: n, ..stack }));
                // `Player.drop`: the drop statistic and the item's dropped one
                inter.stats.custom("drop", 1);
                inter.stats.add("dropped", &inter.db.items[stack.item as usize].id, i32::from(n));
                inter.inv.use_selected(n);
                if let Some(h) = hand.as_mut() {
                    h.swing();
                }
            }
            // a chest, barrel, shulker box, hopper, dispenser, furnace... opens
            // its screen (not while sneaking with an item: that places it)
            if pressed & keys::PLACE != 0
                && let Some((b, _)) = inter.target
                && !(input & keys::SINK != 0 && inter.inv.selected().is_some())
                && !spectator
                && let Some(c) = inter.open_holder(&player, b)
            {
                container = Some(c);
                if let Some(m) = inter.mobs.as_mut() {
                    m.textures.clear();
                }
                pressed &= !keys::PLACE;
                held_before |= keys::PLACE;
                app.log.line("container opened");
                continue;
            }
            // a villager or wandering trader used (in the last tick): its trading screen
            if let Some(id) = inter.trade_request.take()
                && !spectator
            {
                if let Some(c) = inter.open_merchant(&mut player, id) {
                    container = Some(c);
                    if let Some(m) = inter.mobs.as_mut() {
                        m.textures.clear();
                    }
                    app.log.line("trading opened");
                    continue;
                }
            }
            // using a crafting table opens it (`CraftingTableBlock.useWithoutItem`)
            if pressed & keys::PLACE != 0
                && let Some((b, _)) = inter.target
                && player.state_name(player.world.block(b[0], b[1], b[2]).0) == "minecraft:crafting_table"
            {
                container = Some(Container::open(ContainerKind::Crafting, &inter.db));
                inter.stats.custom("interact_with_crafting_table", 1);
                pressed &= !keys::PLACE;
                held_before |= keys::PLACE;
                continue;
            }
            // an enchanting table or an anvil opens its menu (`open_station`)
            if pressed & keys::PLACE != 0
                && let Some((b, _)) = inter.target
                && let name = player.state_name(player.world.block(b[0], b[1], b[2]).0)
                && let Some(which) = match name.as_str() {
                    "minecraft:enchanting_table" => Some(crate::station::Which::Enchanting),
                    "minecraft:anvil" | "minecraft:chipped_anvil" | "minecraft:damaged_anvil" => Some(crate::station::Which::Anvil),
                    _ => None,
                }
            {
                let shelves = if which == crate::station::Which::Enchanting { crate::station::count_bookshelves(&player.world, &inter.db.enchant_names, &|id| player.state_name(id), b) } else { 0 };
                if inter.xp.seed == 0 {
                    inter.xp.new_seed();
                }
                container = Some(Container::open_station(which, &inter.db, b, &app.data, shelves, inter.xp.seed, inter.xp.experience.level, creative));
                if which == crate::station::Which::Anvil {
                    inter.stats.custom("interact_with_anvil", 1);
                }
                if let Some(m) = inter.mobs.as_mut() {
                    m.textures.clear();
                }
                app.log.line(&format!("{name} opened, {shelves} bookshelves"));
                pressed &= !keys::PLACE;
                held_before |= keys::PLACE;
                continue;
            }
            // the head turns every frame, smoothly
            let speed = app.settings.sensitivity as f32 / 100.0;
            let (yaw, pitch) = look_from(input, dt.as_secs_f32().min(0.2) * speed);
            // and Touchpad Look's slide
            player.turn(yaw + app.look.0, pitch + app.look.1);
            // at most 3 ticks per frame: past that the game slows down instead
            let mut n = 0;
            while behind >= tick && n < 3 {
                previous = player.motion.position;
                ndless_rt::set_phase(1);
                let riding = inter.riding();
                if riding {
                    // in a minecart: the cart moves the player (Interact::tick)
                    player.motion.velocity = horizon_core::geometry::Vec3::ZERO;
                } else if let Err(e) = player.tick(keys_from(input)) {
                    app.log.line(&format!("tick error: {e}"));
                    ndless_rt::msgbox("Horizon", &format!("The game stopped:\n{e}"));
                    return Err(());
                }
                // the area's edge holds the player in, as vanilla's world border
                let m = &mut player.motion;
                let (x, z) = (m.position.x.clamp(bounds[0] + 0.3, bounds[2] - 0.3), m.position.z.clamp(bounds[1] + 0.3, bounds[3] - 0.3));
                if x != m.position.x {
                    m.position.x = x;
                    m.velocity.x = 0.0;
                }
                if z != m.position.z {
                    m.position.z = z;
                    m.velocity.z = 0.0;
                }
                // breaking and placing, at the block under the crosshair
                ndless_rt::set_phase(2);
                inter.aim(&player, player.eye(), creative);
                let swing = inter.wants_swing(&player, input, pressed);
                let tick_start = Instant::now();
                if let Err(e) = inter.tick(&mut player, &mut scene.meshes, input, pressed, creative || spectator) {
                    app.log.line(&format!("edit error: {e}"));
                }
                if inter.travel.is_some() || inter.end_travel {
                    break;
                }
                let spent = tick_start.elapsed();
                tick_time += spent;
                tick_worst = tick_worst.max(spent);
                // the hand: it swings while breaking and on a right click, and
                // dips and comes back up when the held item changes
                if let Some(h) = hand.as_mut() {
                    if swing {
                        h.swing();
                    }
                    h.tick(inter.inv.selected().map(|s| inter.db.items[s.item as usize].id.as_str()), player.motion.pitch, player.motion.yaw);
                }
                pressed = 0;
                // the animated textures drawn lately, a tick on
                if let Some(a) = animations.as_mut() {
                    a.tick(&mut scene.atlas, &r.layers_drawn);
                    r.layers_drawn.fill(0);
                }
                hud.tick += 1;
                chat.tick();
                // the Nether's fog colour follows the biome (a second at a time)
                if nether && hud.tick % 20 == 0 {
                    let f = nether_fog(&player);
                    if f != fog_now {
                        fog_now = f;
                        r.set_foggy(f);
                        apply_raster_settings(&mut r, &app.settings);
                    }
                }
                behind -= tick;
                n += 1;
                ticks += 1;
                // the heap in the log every 30 s of play, so a long game shows what it uses
                if ticks % 600 == 0 {
                    let drops = inter.drops.as_ref().map_or(0, |d| d.items.len());
                    let mobs = inter.mobs.as_ref().map_or(String::new(), |m| format!(", {} mobs ({} types read, {} KB textures)", m.list.len(), m.types.resident(), m.textures.resident_bytes() >> 10));
                    app.log.line(&format!(
                        "playing, {} min, {drops} dropped items, {} edits{mobs}; game tick {:.1} ms, at most {} ms",
                        ticks / 1200,
                        inter.edits.0.len(),
                        tick_time.as_secs_f64() * 1000.0 / 600.0,
                        tick_worst.as_millis()
                    ));
                    tick_time = Duration::ZERO;
                    tick_worst = Duration::ZERO;
                }
            }
            if n == 3 {
                behind = Duration::ZERO;
            }
            // the chunks around the player as they walk
            ndless_rt::set_phase(3);
            match crate::interact::stream(&mut scene, &mut player, &mut inter) {
                Err(e) => {
                    app.log.line(&format!("chunk error: {e}"));
                    ndless_rt::msgbox("Horizon", &format!("Could not read the world:\n{e}"));
                    return Err(());
                }
                Ok(s) => {
                    // the serial port only (the emulator's log): a line a
                    // chunk in the log file would write flash while walking
                    let heap = || {
                        let (now, peak) = ndless_rt::heap_use();
                        format!("[heap {:.2} MiB, peak {:.2}]", now as f64 / 1048576.0, peak as f64 / 1048576.0)
                    };
                    for ((x, z), ms) in &s.done {
                        ndless_rt::serial_line(&format!("stream {x} {z}: blocks {} light {} meshes {} (inflate {}) edits {} ms, in {} ms; frame {} ms, {} let go  {}", ms[0], ms[1], ms[2], ms[3], ms[4], ms[5], s.ms, s.dropped, heap()));
                    }
                    if s.done.is_empty() && s.ms > 30 {
                        ndless_rt::serial_line(&format!("stream step {} ms  {}", s.ms, heap()));
                    }
                }
            }
        }
        // the body between the last two ticks (vanilla's partial tick)
        let partial = if paused { 1.0 } else { (behind.as_secs_f64() / tick.as_secs_f64()).min(1.0) };
        let now_at = player.motion.position;
        let lerp = |a: f64, b: f64| a + (b - a) * partial;
        let at = Vec3::new(lerp(previous.x, now_at.x), lerp(previous.y, now_at.y), lerp(previous.z, now_at.z));
        // the view bobbing and hurt tilt (GameRenderer.bobHurt, bobView), on the world and the hand
        // (View Bobbing off: the hurt tilt only, as vanilla)
        let bob = if app.settings.bobbing { player.bob(partial as f32) } else { player.hurt_tilt(partial as f32) };
        let cam = player.camera_bobbed(at, bob);
        // under a screen the world stands still: draw it once, keep the frame
        let screen_open = paused || container.is_some() || dead || chat.open;
        {
            {
                let eye_now = [at.x, at.y + f64::from(player.motion.dimensions.eye_height), at.z];
                if !screen_open {
                    inter.aim(&player, eye_now, creative);
                }
                // Frame Generation: on while playing (a screen open draws whole frames)
                let fg = app.settings.framegen > 0 && !screen_open && !dead;
                if !fg {
                    warp = None;
                    job = None;
                }
                let now = Instant::now();
                loop_ms = (now - loop_at).as_secs_f32() * 1000.0;
                loop_at = now;
                if !(frozen && screen_open && !dead) {
                ndless_rt::set_phase(4);
                // the frame drawn now: whole, or the next slice of one being drawn
                let mut finished = true;
                let mut dcam = cam;
                match warp.as_mut() {
                    Some(w) if fg && w.src_cam.is_some() => {
                        if job.as_ref().is_some_and(|j| j.meshes != scene.meshes.len()) {
                            job = None;
                        }
                        let j = job.get_or_insert_with(|| {
                            scene.look_from(eye_now, app.settings.view_blocks());
                            job_ms = 0.0;
                            r.begin(&scene, &cam)
                        });
                        dcam = j.cam;
                        // Normal: as much drawing a loop as leaves ~18 shown
                        // frames a second (the world's things move more often);
                        // Max: ~25 (the camera smoothest)
                        let other = (loop_ms - slice_ms).max(0.0);
                        let period = if app.settings.framegen >= 2 { 40.0 } else { 55.0 };
                        let budget = (period - other).max(4.0).min(render_ms.max(4.0));
                        let t0 = Instant::now();
                        finished = r.step(&scene, j, &mut || t0.elapsed().as_secs_f32() * 1000.0 < budget);
                        slice_ms = t0.elapsed().as_secs_f32() * 1000.0;
                        job_ms += slice_ms;
                    }
                    _ => {
                        let t0 = Instant::now();
                        scene.look_from(eye_now, app.settings.view_blocks());
                        r.render(&scene, &cam);
                        slice_ms = t0.elapsed().as_secs_f32() * 1000.0;
                        job_ms = slice_ms;
                    }
                }
                if finished {
                if let (Some(drops), Some(gui)) = (inter.drops.as_mut(), app.gui.as_mut()) {
                    drops.draw(&mut r, &dcam, gui, partial as f32);
                }
                if let Some(gui) = app.gui.as_mut() {
                    inter.xp.draw(&mut r, &dcam, gui, partial as f32);
                }
                if let Some(m) = inter.mobs.as_mut() {
                    m.draw(&mut r, &dcam, &player.world, partial as f32, false);
                    // multiplayer: the other players
                    m.draw_players(&mut r, &dcam, &player.world, partial as f32);
                    m.draw(&mut r, &dcam, &player.world, partial as f32, true);
                }
                ndless_rt::set_phase(5);
                inter.draw_tnt(&player, &mut r, &scene.atlas, &dcam, partial);
                inter.draw_paintings(&player, &mut r, &dcam);
                inter.draw_cushions(&player, &mut r, &dcam);
                inter.draw_mob_blocks(&player, &mut r, &scene.atlas, &dcam, partial);
                inter.draw_pistons(&player, &mut r, &scene.atlas, &dcam, partial);
                if let (Some(h), Some(gui)) = (hand.as_mut(), app.gui.as_mut()) {
                    inter.draw_arrows(&player, h, &mut r, &dcam, gui, partial);
                    inter.draw_thrown(&mut r, &dcam, gui, partial);
                }
                ndless_rt::set_phase(6);
                if let Some(gui) = app.gui.as_mut() {
                    let eye = [at.x, at.y + f64::from(player.motion.dimensions.eye_height), at.z];
                    inter.draw_particles(&player, &mut r, &dcam, gui, eye, partial as f32);
                    inter.draw_fishing(&mut r, &dcam, gui, partial as f32);
                    inter.draw_potions(&mut r, &dcam, gui, partial as f32);
                }
                // LevelRenderer: the crack on the block being broken, then the
                // selection outline, both in the world under the hand
                if !screen_open {
                    inter.draw_crack(&player, &mut r, &scene.atlas, &dcam);
                }
                    if fg {
                        let w = warp.get_or_insert_with(|| crate::raster::Warp::new(&r));
                        r.keep_frame(w, dcam);
                        job = None;
                        render_ms = job_ms;
                    }
                }
                }
                ndless_rt::set_phase(7);
                let t0 = Instant::now();
                match warp.as_mut() {
                    Some(w) if fg && w.src_cam.is_some() => {
                        r.warp(w, &cam);
                        r.present_from(&w.out, &mut app.screen, 320, 240);
                    }
                    _ => r.present(&mut app.screen, 320, 240),
                }
                prof[0] += slice_ms;
                prof[1] += t0.elapsed().as_secs_f32() * 1000.0;
                overlay_at = Instant::now();
                if !screen_open && app.settings.outline && let Some((block, edges)) = inter.outline(&player) {
                    r.outline(&cam, block, &edges.edges, &mut app.screen);
                }
                // Chunk Borders (`ChunkBorderRenderer`, F3+G): red at the corners of
                // the chunks around, yellow every 2 blocks on the player's chunk's
                // walls, blue at the sections' bottoms; 16 blocks above and below
                if !screen_open && app.settings.chunk_borders {
                    let p = player.motion.position;
                    let (cx, cz) = ((p.x.floor() as i32).div_euclid(16) * 16, (p.z.floor() as i32).div_euclid(16) * 16);
                    let (y0, y1) = ((p.y - 16.0).floor(), (p.y + 16.0).floor());
                    let mut red = Vec::new();
                    for dx in [-16, 0, 16, 32] {
                        for dz in [-16, 0, 16, 32] {
                            if (dx == -16 || dx == 32) || (dz == -16 || dz == 32) {
                                let (x, z) = (f64::from(cx + dx), f64::from(cz + dz));
                                red.push([x, y0, z, x, y1, z]);
                            }
                        }
                    }
                    r.lines_coloured(&cam, &red, &mut app.screen, 0xF800);
                    let (x0, z0, x1, z1) = (f64::from(cx), f64::from(cz), f64::from(cx + 16), f64::from(cz + 16));
                    let mut yellow = Vec::new();
                    let mut blue = Vec::new();
                    for k in (0..=16).step_by(2) {
                        let k = f64::from(k);
                        for (x, z) in [(x0 + k, z0), (x0 + k, z1), (x0, z0 + k), (x1, z0 + k)] {
                            yellow.push([x, y0, z, x, y1, z]);
                        }
                    }
                    let mut y = y0;
                    while y <= y1 {
                        let ring = [[x0, y, z0, x1, y, z0], [x1, y, z0, x1, y, z1], [x1, y, z1, x0, y, z1], [x0, y, z1, x0, y, z0]];
                        if (y as i32).rem_euclid(16) == 0 { blue.extend(ring) } else if (y as i32) % 2 == 0 { yellow.extend(ring) }
                        y += 1.0;
                    }
                    r.lines_coloured(&cam, &yellow, &mut app.screen, 0xFFE0);
                    r.lines_coloured(&cam, &blue, &mut app.screen, 0x3D9F);
                }
                // the fishing line, to the rod in the hand (`FishingHookRenderer`:
                // the near plane of the 70 degree view, 4:3)
                if inter.fishing.hook.is_some() {
                    let attack = hand.as_ref().map_or(0.0, |h| h.attack(partial as f32));
                    let eye = [at.x, at.y + f64::from(player.motion.dimensions.eye_height), at.z];
                    let rod = crate::fishing::Fishing::rod_hand_position(eye, player.motion.yaw, player.motion.pitch, 70.0, 320.0 / 240.0, attack);
                    r.lines(&cam, &inter.fishing.line(partial as f32, rod), &mut app.screen);
                }
                // the hand at the screen's full resolution, over the world
                if let (true, false, Some(h), Some(gui)) = (app.settings.hand, spectator, hand.as_mut(), app.gui.as_mut()) {
                    let eye = player.eye();
                    let light = player.world.light(eye[0].floor() as i32, eye[1].floor() as i32, eye[2].floor() as i32);
                    // a rod whose line is out is drawn cast
                    let held = inter.hand_item();
                    let item = held.as_deref();
                    h.draw(&mut app.screen, 320, 240, gui, item, light, partial as f32, bob, player.motion.pitch, player.motion.yaw, inter.use_pose(partial as f32));
                }
                frozen = screen_open;
            }
        }
        if !screen_open {
            frozen = false;
        }
        let gui = app.gui.as_mut().ok_or(())?;
        gui.cache_limit = menu::MENU_IMAGE_KB[app.settings.menu_images as usize] << 10;
        // the hotbar shows the inventory's first row
        hud.selected = inter.inv.selected as i32;
        for (shown, s) in hud.slots.iter_mut().zip(&inter.inv.slots) {
            *shown = s.map(|s| Slot { state: u32::from(s.item), count: s.count, icon: crate::hud::stack_icon(gui, &inter.db.stack(s)), glint: crate::tooltip::glint(&inter.db, s) });
        }
        ndless_rt::set_phase(8);
        hud.effects = inter.potions.icons();
        // the bosses about (`ServerBossEvent`: the withers' bars, health / max)
        hud.bosses.clear();
        if let Some(m) = inter.mobs.as_ref() {
            for w in m.list.iter().filter(|x| x.species() == horizon_motion_core::mobs::Species::Wither && x.alive()) {
                let name = horizon_render_core::lang::get_or("entity.minecraft.wither", "Wither");
                hud.bosses.push((name, w.health / w.attrs.max_health.max(1.0), "purple"));
            }
        }
        // the dragon's (`EnderDragonFight.dragonEvent`: pink)
        if let Some(progress) = inter.dragon.as_ref().and_then(|f| f.boss(player.motion.position)) {
            let name = horizon_render_core::lang::get_or("entity.minecraft.ender_dragon", "Ender Dragon");
            hud.bosses.insert(0, (name, progress, "pink"));
        }
        hud.xp = (inter.xp.experience.progress, inter.xp.experience.level);
        let mut batch = hud.batch(gui, &mut player, started.elapsed().as_millis() as i64, paused || container.is_some() || dead || chat.open);
        if paused || dead {
            menu.draw(gui, &mut batch, &app.settings);
        } else if let Some(c) = container.as_mut() {
            c.prepare(gui);
            c.draw(gui, &mut batch, &inter.inv, &inter.db);
        }
        if app.settings.touch_menus && (paused || container.is_some() || dead) {
            menu::pointer(gui, &mut batch, app.pointer.0, app.pointer.1);
        }
        // Show FPS: the frames of the last second, top left
        // the chat's lines and input box
        if !paused && !dead {
            chat.draw(gui, &mut batch);
        }
        // the advancements made: the chat line (show_advancement_messages)
        for line in std::mem::take(&mut inter.adv.announced) {
            if inter.rules.bool("show_advancement_messages") {
                chat.say(line, crate::commands::WHITE);
            }
        }
        // the advancements made: their toasts at the top right
        if !inter.adv.toasts.is_empty() && !paused {
            crate::advance::draw_toasts(gui, &mut batch, &inter.adv.toasts);
        }
        if app.settings.show_fps && !paused {
            batch.text(&gui.atlas, &format!("{fps} fps"), 2.0, 2.0, u32::MAX, true);
        }
        gui.draw(&batch, &mut app.screen);
        // standing in a nether portal: the screen turns purple as it takes
        // the player (`Gui.renderPortalOverlay`'s fade, as a tint)
        let portal = inter.portal_progress(creative);
        if portal > 0.0 && !paused {
            let a = (portal * portal * 200.0) as u32;
            let (pr, pg, pb) = (0x58u32 >> 3, 0x18u32 >> 2, 0x9Cu32 >> 3);
            for px in app.screen.iter_mut() {
                let c = u32::from(*px);
                let (r0, g0, b0) = (c >> 11, c >> 5 & 63, c & 31);
                let mix = |x: u32, y: u32| (x * (256 - a) + y * a) >> 8;
                *px = (mix(r0, pr) << 11 | mix(g0, pg) << 5 | mix(b0, pb)) as u16;
            }
        }
        // the inventory's player, in its armour
        if !paused
            && let Some((b, scale, look)) = container.as_ref().and_then(|c| c.player_box(&inter.db))
            && let Some(m) = inter.mobs.as_mut()
        {
            let armor = inter.inv.armor.map(|s| s.map(|s| inter.db.stack(s)));
            let models = m.models.get(crate::mobs::PLAYER_MODEL..).unwrap_or(&[]);
            crate::heads::draw_gui_player(models, &mut m.textures, &mut app.screen, b, scale, look, &armor);
        }
        // the enchanting screen's book, drawn into the picture
        if !paused
            && let Some((x, y, open, flip)) = container.as_ref().and_then(|c| c.book(partial as f32))
            && let Some(m) = inter.mobs.as_mut()
            && let Some(model) = m.models.get(crate::mobs::BOOK_MODEL)
        {
            crate::heads::draw_gui_book(model, &mut m.textures, &mut app.screen, x, y, open, flip);
        }
        prof[2] += overlay_at.elapsed().as_secs_f32() * 1000.0;
        let t0 = Instant::now();
        blit(&app.screen);
        prof[3] += t0.elapsed().as_secs_f32() * 1000.0;
        prof[4] += loop_ms;
        frames += 1;
        fps_frames += 1;
        if fps_since.elapsed() >= Duration::from_secs(1) {
            fps = fps_frames;
            fps_frames = 0;
            fps_since = Instant::now();
        }
        if frames % 32 == 0 {
            let p = player.motion.position;
            ndless_rt::serial_line(&format!(
                "frame {frames} tick {ticks}: keys {input:#x}, {} triangles, at {:.2} {:.2} {:.2}; ms a frame: world {:.1} warp+present {:.1} overlays+hud {:.1} blit {:.1} all {:.1}",
                r.drawn_triangles, p.x, p.y, p.z, prof[0] / 32.0, prof[1] / 32.0, prof[2] / 32.0, prof[3] / 32.0, prof[4] / 32.0
            ));
            prof = [0.0; 5];
        }
    }
    // multiplayer: goodbye to the bridge; the world is the server's, nothing is saved here
    if let Some(mut n) = net.take() {
        n.close();
        app.log.line(&format!("multiplayer: left after {frames} frames, {} answers, {} KB in", n.answers, n.bytes_in >> 10));
        return Ok(false);
    }
    // Save and Quit: `GenericMessageScreen(menu.savingLevel)` while level.dat is written
    if let Some(gui) = app.gui.as_mut() {
        let mut batch = gui.batch();
        menu::message(gui, &mut batch, &horizon_render_core::lang::get_or("menu.savingLevel", "Saving world"));
        gui.draw(&batch, &mut app.screen);
        blit(&app.screen);
    }
    // a still-open screen's grid and carried stack go back first
    if let Some(mut c) = container.take() {
        let close = Nav { back: true, ..Nav::default() };
        c.input(&close, &mut inter.inv, &inter.db);
    }
    let mut saved = player.saved(inter.inv.selected as i32);
    saved.effects = inter.potions.saved();
    saved.xp_level = inter.xp.experience.level;
    saved.xp_progress = inter.xp.experience.progress;
    saved.xp_total = inter.xp.experience.total;
    saved.xp_seed = inter.xp.seed;
    if let Some(m) = inter.mobs.as_ref() {
        let db = &inter.db;
        m.stands.save(&ddir.join(crate::armor_stands::FILE), &|s| db.from_stack(s).and_then(|s| db.components(s)));
        m.carts.save(&ddir.join(crate::carts::FILE), &|s| db.from_stack(s).and_then(|s| db.components(s)));
    }
    if let Some(f) = inter.dragon.as_ref() {
        f.save();
    }
    saved.inventory = inter.inv.saved_slots().into_iter().map(|(i, s)| (i, inter.db.items[s.item as usize].id.clone(), s.count, inter.db.components(s))).collect();
    // `NetherPortalBlock.getPortalDestination`: the other dimension, at
    // this position scaled by 8 (into the Nether 1/8), its portal found or
    // built there when it opens
    saved.seen_credits = level.player.as_ref().is_some_and(|p| p.seen_credits);
    let travel = inter.travel.take();
    let end_travel = std::mem::take(&mut inter.end_travel);
    saved.portal_cooldown = inter.portal.cooldown;
    if end_travel && !end {
        // `EndPortalBlock.getPortalDestination`: into the End, onto the
        // obsidian platform at its spawn (`arriving` 4 builds it)
        saved.end = true;
        saved.nether = false;
        saved.pos = [f64::from(crate::end::SPAWN[0]) + 0.5, f64::from(crate::end::SPAWN[1]), f64::from(crate::end::SPAWN[2]) + 0.5];
        saved.yaw = -90.0;
        saved.pitch = 0.0;
        saved.arriving = 4;
        app.log.line("through the end portal into the End");
    } else if end_travel {
        // the exit portal: home, to the world's spawn (`arriving` 3); the
        // first time, the End poem and the credits (`WinScreen`)
        if !saved.seen_credits {
            run_credits(app, true);
            saved.seen_credits = true;
        }
        saved.end = false;
        saved.nether = false;
        saved.arriving = 3;
        app.log.line("through the exit portal back to the overworld");
    } else if let Some(entry) = travel {
        let p = player.motion.position;
        let k = if nether { 8.0 } else { 0.125 };
        let axis_x = player.state_prop(player.world.block(entry[0], entry[1], entry[2]).0, "axis") == Some("x");
        saved.pos = [p.x * k, p.y.clamp(1.0, if nether { 300.0 } else { 120.0 }), p.z * k];
        saved.nether = !nether;
        saved.arriving = if axis_x { 1 } else { 2 };
        app.log.line(&format!("through the portal at {} {} {} into the {}", entry[0], entry[1], entry[2], if nether { "overworld" } else { "Nether" }));
    } else if respawn_home {
        // dead in the Nether or the End: the overworld opens at its spawn (`arriving` 3)
        saved.nether = false;
        saved.end = false;
        saved.arriving = 3;
        app.log.line("respawning in the overworld");
    } else {
        saved.nether = nether;
        saved.end = end;
        // Save and Quit: `leave_game`
        inter.stats.custom("leave_game", 1);
    }
    level.player = Some(saved);
    level.last_played = worlds::now_ms();
    if let Some(m) = inter.mobs.as_mut() {
        let registry = player.registry();
        m.save_all(player.world.chunks.keys().copied(), Some(registry));
    }
    inter.paintings.save(&ddir.join(crate::paintings::FILE));
    inter.cushions.save(&ddir.join(crate::cushions::FILE));
    inter.save_trades(&ddir.join("trades.tns"));
    inter.stats.save(&dir.join(crate::stats::FILE));
    inter.adv.save(&dir);
    if let Err(e) = inter.rules.save(&dir) {
        app.log.line(&format!("game rules not saved: {e}"));
    }
    inter.storage.save(&ddir.join(crate::storage::FILE), &inter.db);
    if let Err(e) = inter.edits.save(&ddir) {
        app.log.line(&format!("edits not saved: {e}"));
    }
    if let Err(e) = level.save(&dir) {
        app.log.line(&format!("save failed: {e}"));
        ndless_rt::msgbox("Horizon", &format!("Could not save the world:\n{e}"));
    }
    app.log.line(&format!("back to the title after {frames} frames, {ticks} ticks"));
    app.log.line(&ndless_rt::ramboost_status());
    Ok(travel.is_some() || end_travel || respawn_home)
}

/// Video Settings' Smooth Lighting and Fog on the rasterizer (again after
/// each fog change: the Nether's colour sets the fog anew).
/// `WinScreen` until it has rolled past or the menu key closes it: the
/// poem (when `poem`), the credits; a key held speeds it up, up scrolls back.
fn run_credits(app: &mut App, poem: bool) {
    let Some(mut gui) = app.gui.take() else { return };
    let mut win = crate::credits::WinScreen::new(poem, &app.data, "Player", &gui.atlas);
    let mut last = Instant::now();
    let mut was = app.keys;
    loop {
        let (held, _) = app.poll(true);
        let now = Instant::now();
        let ticks = (now - last).as_secs_f32().min(0.2) * 20.0;
        last = now;
        if held & keys::QUIT != 0 && was & keys::QUIT == 0 {
            break;
        }
        was = held;
        win.speedup = held & (keys::SELECT | keys::RISE | keys::SPRINT) != 0;
        win.back = held & keys::FORWARD != 0;
        let mut batch = gui.batch();
        win.draw(&mut batch, &gui.atlas, ticks);
        app.screen.fill(0);
        gui.draw(&batch, &mut app.screen);
        blit(&app.screen);
        if win.finished(batch.height) {
            break;
        }
    }
    app.gui = Some(gui);
}

fn apply_raster_settings(r: &mut Raster, s: &Settings) {
    r.smooth = s.smooth_lighting;
    if !s.fog {
        r.clear_fog();
    }
}

/// Performance's settings on the mobs: the spawn caps, the draw range and
/// the decoded textures' memory.
fn apply_mob_settings(m: &mut crate::mobs::Mobs, s: &Settings) {
    m.cap_quarters = [4, 2, 1][usize::from(s.mobs.min(2))];
    m.draw_factor = [1.0, 0.5, 0.25][usize::from(s.mob_distance.min(2))];
    m.textures.budget = menu::MOB_TEXTURE_KB[usize::from(s.mob_textures.min(2))] << 10;
}
