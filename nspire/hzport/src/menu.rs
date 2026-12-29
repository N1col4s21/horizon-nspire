//! Horizon's menus on the calculator: the title screen, Select World, Create
//! New World, the delete confirmation, Options and the pause menu, drawn
//! with Horizon's own GUI code (horizon-render-core's `ui` widgets,
//! `HudBatch`, fonts, sprites and language table) at the positions Horizon
//! gives them (horizon-client's title.rs `Title::buttons`/`draw_logo`, the
//! world list's constants, title/create_world.rs `grid`/`tabs`/`buttons`/
//! `draw_create`, and game/screens.rs `pause_grid`/`pause_buttons`).
//! Horizon's screen code itself needs its save system, accounts and
//! servers; buttons for what the calculator lacks are drawn inactive, as
//! Horizon draws an unavailable button. Keys move the focus, which Horizon's
//! keyboard navigation draws like a hovered widget.
use crate::gui::Gui;
use crate::worlds::{self, GameMode, WorldEntry};
use horizon_render_core::hud::{HudBatch, rgba};
use horizon_render_core::text::Text;
use horizon_render_core::{lang, ui};
use std::path::{Path, PathBuf};

/// What a pressed button asks for.
#[derive(Clone, PartialEq, Debug)]
pub enum Action {
    Options,
    Quit,
    Resume,
    QuitToTitle,
    /// the death screen's Respawn (Spectate World in hardcore)
    Respawn,
    Done,
    /// open the save in this folder
    Play(String),
    /// make this world, then open it
    Create(NewWorld),
    /// Multiplayer: join the server through the cable (hzbridge on the laptop)
    Multiplayer,
}

/// Create New World's choices.
#[derive(Clone, PartialEq, Debug)]
pub struct NewWorld {
    pub name: String,
    pub seed: i64,
    pub mode: GameMode,
    pub hardcore: bool,
    pub difficulty: u8,
    pub commands: bool,
    /// `WorldGenSettings.bonus_chest`: Bonus Chest
    pub bonus_chest: bool,
    /// `WorldGenSettings.generate_features`: Generate Structures
    pub structures: bool,
    /// the game rules chosen under More
    pub rules: crate::rules::GameRules,
}

/// The calculator's settings (Options).
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    /// Render distance in blocks, one of `VIEW_STEPS` (short ones draw
    /// less and run faster; the fog moves in with it).
    pub render_distance: u8,
    /// Look speed, percent.
    pub sensitivity: u8,
    /// A new world's size in chunks per side, one of `WORLD_STEPS`: all of
    /// it is made when the world is created (bigger takes longer and needs
    /// more storage), then walked through without loading.
    pub world_size: u8,
    /// Simulation Distance, chunks around the player that tick (1 to 3).
    pub simulation: u8,
    /// `options.particles` (vanilla's options.txt `particles`): 0 all,
    /// 1 decreased, 2 minimal; 3 off (not vanilla's).
    pub particles: u8,
    /// Video Settings' Resolution (not vanilla's): the world drawn at
    /// `RESOLUTIONS[resolution]` and stretched to the screen; lower draws
    /// fewer pixels and runs faster (the HUD and hand stay sharp)
    pub resolution: u8,
    /// `options.viewBobbing` (options.txt `bobView`)
    pub bobbing: bool,
    /// Chunk Loading (not vanilla's): the time a frame gives the chunks
    /// coming in, `LOADING_MS[loading]`: smooth frames, or land in sooner
    pub loading: u8,
    /// Show FPS (not vanilla's: F3's first line): frames a second, top left
    pub show_fps: bool,
    /// Smooth Lighting (`options.ao`): off draws each face in one colour (faster)
    pub smooth_lighting: bool,
    /// Fog: off draws the far world without fading into the sky (a little faster)
    pub fog: bool,
    /// Chunk Borders (vanilla's F3+G): the lines of the chunk the player is in
    pub chunk_borders: bool,
    /// `autoJump` (off, as on the calculator before: not vanilla's default)
    pub auto_jump: bool,
    /// `toggleSprint` / `toggleCrouch`: the key flips it instead of being held
    pub toggle_sprint: bool,
    pub toggle_sneak: bool,
    /// Frame Generation: 0 off, 1 Normal (each frame drawn over as many shown
    /// as keep ~18 a second), 2 Max (~25 a second); the shown ones are the last
    /// drawn frame moved to the camera now (raster.rs `Warp`)
    pub framegen: u8,
    /// Controls' Touchpad Cursor (not vanilla's): in menus and inventories
    /// the touchpad moves a mouse pointer, pressing it in is the left button
    pub touch_menus: bool,
    /// Controls' Touchpad Look (not vanilla's): sliding a finger on the
    /// touchpad turns the head, as the mouse does (pressing it in still walks)
    pub touch_look: bool,
    // Video Settings > Performance (not vanilla's); each one's default is
    // the game as it was before it
    /// Mobs: 0 all, 1 half, 2 a quarter (natural spawning's caps), 3 none
    /// (the mob code not loaded at all: about 1 MB; their saves are kept)
    pub mobs: u8,
    /// Mob Distance: how far mobs are drawn, 0 normal (vanilla's), 1 half,
    /// 2 a quarter of it
    pub mob_distance: u8,
    /// Animated Textures (fire, water, lava, portals)
    pub animated: bool,
    /// the first-person hand and held item
    pub hand: bool,
    /// the selected block's outline
    pub outline: bool,
    /// Mob Texture Memory: the decoded mob textures kept, `MOB_TEXTURE_KB`
    pub mob_textures: u8,
    /// Block Textures: 0 at 16x16, 1 halved to 8x8 when a world opens (a
    /// quarter of the memory, faster to draw)
    pub block_textures: u8,
    /// Ambient Effects: torch smoke, drips, falling leaves, campfire smoke
    pub ambient: bool,
    /// Menu Image Memory: the GUI's cached pictures, `MENU_IMAGE_KB`
    pub menu_images: u8,
}
/// Mob Texture Memory's sizes, KB.
pub const MOB_TEXTURE_KB: [usize; 3] = [320, 192, 96];
/// Menu Image Memory's sizes, KB.
pub const MENU_IMAGE_KB: [usize; 3] = [320, 192, 128];
/// Video Settings' resolutions, the world's pixels across and down.
pub const RESOLUTIONS: [(usize, usize); 3] = [(160, 120), (107, 80), (80, 60)];
/// Chunk Loading's milliseconds a frame: Smooth, Balanced, Fast.
pub const LOADING_MS: [u32; 3] = [20, 40, 80];
impl Default for Settings {
    fn default() -> Self {
        Self { render_distance: 16, sensitivity: 100, world_size: 12, simulation: 2, particles: 0, resolution: 0, bobbing: true, loading: 0, show_fps: false, touch_menus: false, touch_look: false, mobs: 0, mob_distance: 0, animated: true, hand: true, outline: true, mob_textures: 0, block_textures: 0, ambient: true, menu_images: 0, smooth_lighting: true, fog: true, chunk_borders: false, auto_jump: false, toggle_sprint: false, toggle_sneak: false, framegen: 0 }
    }
}
/// The render distances on offer, in blocks.
pub const VIEW_STEPS: [u8; 8] = [8, 12, 16, 20, 24, 32, 40, 48];

/// The world sizes on offer, in chunks per side.
pub const WORLD_STEPS: [u8; 9] = [1, 2, 4, 8, 12, 16, 20, 24, 32];

/// `v` moved `d` steps along `steps` (to the nearest step first).
fn step_in(steps: &[u8], v: u8, d: i32) -> u8 {
    let i = steps.iter().position(|&s| s >= v).unwrap_or(steps.len() - 1) as i32;
    steps[(i + d).clamp(0, steps.len() as i32 - 1) as usize]
}
fn step(v: u8, d: i32) -> u8 {
    step_in(&VIEW_STEPS, v, d)
}

impl Settings {
    /// The rasterizer's view distance in blocks.
    pub fn view_blocks(&self) -> i32 {
        self.render_distance as i32
    }
    pub fn load(path: &Path) -> Self {
        let mut s = Self::default();
        if let Ok(text) = std::fs::read_to_string(path) {
            for line in text.lines() {
                match line.split_once(':') {
                    Some(("renderDistance", v)) => s.render_distance = step(v.trim().parse().unwrap_or(16u8), 0),
                    Some(("mouseSensitivity", v)) => s.sensitivity = v.trim().parse().unwrap_or(100u8).clamp(10, 200),
                    Some(("worldSize", v)) => s.world_size = step_in(&WORLD_STEPS, v.trim().parse().unwrap_or(12u8), 0),
                    Some(("simulationDistance", v)) => s.simulation = v.trim().parse().unwrap_or(2u8).clamp(1, 3),
                    Some(("particles", v)) => s.particles = v.trim().parse().unwrap_or(0u8).min(crate::particles::OFF),
                    Some(("renderResolution", v)) => s.resolution = v.trim().parse().unwrap_or(0u8).min(RESOLUTIONS.len() as u8 - 1),
                    Some(("bobView", v)) => s.bobbing = v.trim() != "false",
                    Some(("chunkLoading", v)) => s.loading = v.trim().parse().unwrap_or(0u8).min(LOADING_MS.len() as u8 - 1),
                    Some(("showFps", v)) => s.show_fps = v.trim() == "true",
                    Some(("touchpadCursor", v)) => s.touch_menus = v.trim() == "true",
                    Some(("touchpadLook", v)) => s.touch_look = v.trim() == "true",
                    Some(("mobs", v)) => s.mobs = v.trim().parse().unwrap_or(0u8).min(3),
                    Some(("mobDistance", v)) => s.mob_distance = v.trim().parse().unwrap_or(0u8).min(2),
                    Some(("animatedTextures", v)) => s.animated = v.trim() != "false",
                    Some(("hand", v)) => s.hand = v.trim() != "false",
                    Some(("blockOutline", v)) => s.outline = v.trim() != "false",
                    Some(("mobTextureMemory", v)) => s.mob_textures = v.trim().parse().unwrap_or(0u8).min(2),
                    Some(("blockTextures", v)) => s.block_textures = v.trim().parse().unwrap_or(0u8).min(1),
                    Some(("ambientEffects", v)) => s.ambient = v.trim() != "false",
                    Some(("menuImageMemory", v)) => s.menu_images = v.trim().parse().unwrap_or(0u8).min(2),
                    Some(("ao", v)) => s.smooth_lighting = v.trim() != "false",
                    Some(("fog", v)) => s.fog = v.trim() != "false",
                    Some(("chunkBorders", v)) => s.chunk_borders = v.trim() == "true",
                    Some(("frameGeneration", v)) => s.framegen = v.trim().parse::<u8>().unwrap_or(0).min(2),
                    Some(("autoJump", v)) => s.auto_jump = v.trim() == "true",
                    Some(("toggleSprint", v)) => s.toggle_sprint = v.trim() == "true",
                    Some(("toggleCrouch", v)) => s.toggle_sneak = v.trim() == "true",
                    _ => {}
                }
            }
        }
        s
    }
    /// options.txt's keys.
    pub fn save(&self, path: &Path) {
        let _ = std::fs::write(
            path,
            format!(
                "renderDistance:{}\nmouseSensitivity:{}\nworldSize:{}\nsimulationDistance:{}\nparticles:{}\nrenderResolution:{}\nbobView:{}\nchunkLoading:{}\nshowFps:{}\ntouchpadCursor:{}\ntouchpadLook:{}\nmobs:{}\nmobDistance:{}\nanimatedTextures:{}\nhand:{}\nblockOutline:{}\nmobTextureMemory:{}\nblockTextures:{}\nambientEffects:{}\nmenuImageMemory:{}\nao:{}\nfog:{}\nchunkBorders:{}\nautoJump:{}\ntoggleSprint:{}\ntoggleCrouch:{}\nframeGeneration:{}\n",
                self.render_distance, self.sensitivity, self.world_size, self.simulation, self.particles, self.resolution, self.bobbing, self.loading, self.show_fps, self.touch_menus, self.touch_look,
                self.mobs, self.mob_distance, self.animated, self.hand, self.outline, self.mob_textures, self.block_textures, self.ambient, self.menu_images, self.smooth_lighting, self.fog, self.chunk_borders, self.auto_jump, self.toggle_sprint, self.toggle_sneak, self.framegen
            ),
        );
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    Title,
    /// Options, over the title (false) or the game (true)
    Options(bool),
    /// Video Settings, from Options (over the game: true)
    Video(bool),
    /// Controls, from Options (over the game: true): the touchpad's uses
    Controls(bool),
    /// Performance, from Video Settings (over the game: true)
    Performance(bool),
    Pause,
    SelectWorld,
    CreateWorld,
    DeleteWorld,
    /// `DeathScreen`
    Dead,
    /// `DeathScreen.TitleConfirmScreen`: Title Screen asks first (not in hardcore)
    DeathConfirm,
    /// a page of text with Done (`INFO`): what a button does on the calculator
    Info(u8),
    /// `EditWorldScreen`: the name, a backup
    EditWorld,
    /// the pause menu's world options: the difficulty
    WorldOptions,
    /// `AbstractGameRulesScreen`: Create New World's (false) or the open
    /// world's (`InWorldGameRulesScreen`, true)
    GameRules(bool),
    /// `StatsScreen`: General, Items, Mobs
    Stats,
    /// `AdvancementsScreen`: the trees by tab
    Advancements,
}

/// The `Info` pages: a title and lines.
const INFO: &[(&str, &[&str])] = &[
    /* 0 */ ("Multiplayer", &["Multiplayer needs a network connection,", "which the calculator doesn't have.", "", "To play a world on another calculator,", "copy its folder in Horizon/hzr/saves."]),
    /* 1 */ ("Minecraft Realms", &["Realms are servers on the internet:", "the calculator can't reach them."]),
    /* 2 */ ("Friends", &["Friends need a Microsoft account online."]),
    /* 3 */ ("Language", &["English (US)", "", "Other languages would need more memory", "for text than the calculator has spare."]),
    /* 4 */ ("Accessibility Settings", &["View Bobbing, Show FPS and the Touchpad", "options are in Options > Video Settings", "and Options > Controls."]),
    /* 5 */ ("Skin Customization", &["Your player wears the default skin."]),
    /* 6 */ ("Music & Sounds", &["The calculator has no speaker:", "the game is silent here."]),
    /* 7 */ ("Chat Settings", &["Press T (or /) in a world to type", "a command; the answer shows above", "the hotbar for a few seconds."]),
    /* 8 */ ("Resource Packs", &["Default (built in): Minecraft's own", "textures, at 16x16 or 8x8", "(Options > Video Settings > Performance)."]),
    /* 9 */ ("Telemetry Data", &["Nothing is collected or sent:", "the calculator has no network."]),
    /* 10 */ ("Credits & Attribution", &["Minecraft by Mojang Studios.", "Not an official Minecraft product.", "", "Horizon: Minecraft Java in Rust.", "Calculator port: hzport (Ndless)."]),
    /* 11 */ ("Advancements", &["Advancements aren't tracked yet."]),
    /* 12 */ ("Statistics", &[]),
    /* 13 */ ("Game Rules", &["The world uses the default game rules."]),
    /* 14 */ ("Experiments", &["No experimental features."]),
    /* 15 */ ("Data Packs", &["Only the built-in vanilla data pack."]),
    /* 16 */ ("Customize World", &["The normal world type has", "nothing to customize."]),
    /* 17 */ ("Report a Bug", &["The game's log is in Horizon/hzr", "(hzport_log.tns): send it along."]),
    /* 18 */ ("Optimize World", &["Worlds are saved in the calculator's", "own format: nothing to upgrade."]),
];

/// What a widget does.
#[derive(Clone, PartialEq, Debug)]
enum Kind {
    Act(Action),
    /// change screen
    Open(Screen),
    /// Options' sliders: 0 render distance, 1 sensitivity, 2 simulation
    /// distance, 3 particles; Video Settings': 4 resolution, 5 view bobbing,
    /// 6 chunk loading, 7 show fps; Controls': 8 touchpad cursor, 9 touchpad look
    Slider(u8),
    /// Create New World's text boxes: 0 name, 1 seed
    Field(u8),
    /// Create New World's cycle buttons: 0 game mode, 1 difficulty, 2 commands
    Cycle(u8),
    /// Create New World's tabs
    Tab(usize),
    /// Select World's rows
    Row(usize),
    /// Select World's Delete, Create New World's Create
    Delete,
    Create,
    Confirm,
    /// Edit World's Make Backup and Save; Select World's Re-Create
    Backup,
    SaveEdit,
    Recreate,
    /// the Game Rules screen: a rule's switch or number box (index into `RULES`), Done, Cancel
    Rule(usize),
    RulesDone,
    RulesCancel,
    /// the Statistics screen's tabs
    StatTab(usize),
    Inactive,
}

/// A widget as drawn.
struct Item {
    rect: [f32; 4],
    label: String,
    icon: Option<&'static str>,
    kind: Kind,
}

/// Create New World's state (`WorldCreationUiState`).
struct Creating {
    tab: usize,
    name: String,
    seed: String,
    /// survival, hardcore, creative (the cycle's order)
    mode: u8,
    difficulty: u8,
    /// None: follows the game mode, as vanilla's default
    commands: Option<bool>,
    /// Bonus Chest (off by default, as vanilla)
    bonus_chest: bool,
    /// More's Game Rules
    rules: crate::rules::GameRules,
    /// Generate Structures (on by default, as vanilla)
    structures: bool,
}
impl Default for Creating {
    fn default() -> Self {
        Self {
            tab: 0,
            name: lang::get_or("selectWorld.newWorld", "New World"),
            seed: String::new(),
            mode: 0,
            difficulty: 2,
            commands: None,
            bonus_chest: false,
            structures: true,
            rules: Default::default(),
        }
    }
}
impl Creating {
    fn commands(&self) -> bool {
        self.mode != 1 && self.commands.unwrap_or(self.mode == 2)
    }
}

pub struct Menu {
    pub screen: Screen,
    focus: usize,
    splash: Option<String>,
    started: std::time::Instant,
    data: PathBuf,
    worlds: Vec<WorldEntry>,
    selected: Option<usize>,
    scroll: f32,
    create: Creating,
    caret: ui::Caret,
    /// when the screen opened (the death screens' buttons wait a second:
    /// `DeathScreen.delayTicker`, `ConfirmScreen.setDelay(20)`)
    opened: std::time::Instant,
    /// the death screen's cause (`death.attack.*`), score and world kind
    pub death_message: String,
    pub death_score: i32,
    pub hardcore: bool,
    /// where an Info page's Done goes back to
    info_back: Screen,
    /// the Statistics page's lines (the game fills them in)
    pub stats: Vec<String>,
    /// the Game Rules screen: the rules edited (a world's are copied in and
    /// read back by the game), as they were when it opened, a number box's
    /// text being typed, the list's scroll
    pub rules: crate::rules::GameRules,
    rules_before: crate::rules::GameRules,
    rule_text: std::collections::HashMap<&'static str, String>,
    rules_scroll: f32,
    /// the Statistics screen: the player's statistics (the game copies them
    /// in), the open tab, the list's scroll
    pub stat_values: crate::stats::Stats,
    stat_tab: usize,
    stat_scroll: f32,
    /// the Advancements screen: what it shows (the game copies it in), the
    /// open tab, the selected advancement, the view's scroll
    pub adv_data: crate::advance::ScreenData,
    adv_tab: usize,
    adv_sel: Option<usize>,
    adv_scroll: Option<(i32, i32)>,
    /// Edit World: the name being typed, and what Make Backup said
    edit_name: String,
    edit_note: String,
    /// World Options' difficulty (0 peaceful .. 3 hard; the game reads it back)
    pub difficulty: u8,
    /// World Options' Allow Commands (`level.dat` allowCommands)
    pub commands: bool,
}

/// Keys as menu input (rising edges).
#[derive(Clone, Default)]
pub struct Nav {
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    pub select: bool,
    /// enter alone (space types in a text box)
    pub enter: bool,
    pub back: bool,
    pub tab: bool,
    /// characters typed this frame ('\u{8}' = delete)
    pub text: Vec<char>,
    /// Touchpad Cursor: the pointer (screen pixels), while a screen is open
    pub pointer: Option<(f32, f32)>,
    /// the pointer moved this frame
    pub moved: bool,
    /// the touchpad pressed in this frame: the left button down
    pub click: bool,
    /// the touchpad held in (a slider follows the pointer)
    pub drag: bool,
}

/// The on/off sliders: a click flips them.
fn toggle(s: u8) -> bool {
    matches!(s, 5 | 7 | 8 | 9 | 12 | 13 | 14 | 17 | 19 | 20 | 21)
}

/// A slider set from where along it the pointer is (`AbstractSliderButton.setValueFromMouse`).
fn set_slider(settings: &mut Settings, s: u8, t: f32) {
    let pick = |n: usize| ((t * (n - 1) as f32).round() as usize).min(n - 1);
    match s {
        0 => settings.render_distance = VIEW_STEPS[pick(VIEW_STEPS.len())],
        2 => settings.simulation = 1 + pick(3) as u8,
        3 => settings.particles = pick(crate::particles::OFF as usize + 1) as u8,
        4 => settings.resolution = pick(RESOLUTIONS.len()) as u8,
        5 => settings.bobbing = !settings.bobbing,
        6 => settings.loading = pick(LOADING_MS.len()) as u8,
        7 => settings.show_fps = !settings.show_fps,
        8 => settings.touch_menus = !settings.touch_menus,
        9 => settings.touch_look = !settings.touch_look,
        10 => settings.mobs = pick(4) as u8,
        11 => settings.mob_distance = pick(3) as u8,
        12 => settings.animated = !settings.animated,
        13 => settings.hand = !settings.hand,
        14 => settings.outline = !settings.outline,
        15 => settings.mob_textures = 2 - ((t * 2.0).round() as u8).min(2),
        16 => settings.block_textures = pick(2) as u8,
        17 => settings.ambient = !settings.ambient,
        18 => settings.menu_images = 2 - ((t * 2.0).round() as u8).min(2),
        19 => settings.smooth_lighting = !settings.smooth_lighting,
        20 => settings.fog = !settings.fog,
        21 => settings.chunk_borders = !settings.chunk_borders,
        22 => settings.auto_jump = !settings.auto_jump,
        23 => settings.toggle_sneak = !settings.toggle_sneak,
        24 => settings.toggle_sprint = !settings.toggle_sprint,
        25 => settings.framegen = pick(3) as u8,
        _ => settings.sensitivity = 10 + pick(20) as u8 * 10,
    }
}

/// The mouse pointer (the system's arrow, which Minecraft leaves to the OS),
/// its tip at (x, y).
pub fn pointer(gui: &Gui, batch: &mut HudBatch, x: f32, y: f32) {
    const ARROW: [&str; 16] = [
        "#",
        "##",
        "#o#",
        "#oo#",
        "#ooo#",
        "#oooo#",
        "#ooooo#",
        "#oooooo#",
        "#ooooooo#",
        "#oooooooo#",
        "#oooo#####",
        "#oo#oo#",
        "#o# #oo#",
        "##  #oo#",
        "     #oo#",
        "      ##",
    ];
    let (x, y) = (x.floor(), y.floor());
    for (r, row) in ARROW.iter().enumerate() {
        for (c, ch) in row.chars().enumerate() {
            let color = match ch {
                '#' => rgba(0, 0, 0, 255),
                'o' => u32::MAX,
                _ => continue,
            };
            batch.fill(&gui.atlas, x + c as f32, y + r as f32, 1.0, 1.0, color);
        }
    }
}

const SLIDERS: [&str; 2] = ["options.renderDistance", "options.sensitivity"];
// title.rs: the world list
/// The Game Rules list (`AbstractGameRulesScreen`): under the 36-pixel
/// header, over the 33-pixel footer, 24-pixel rows 220 wide.
const RULES_TOP: f32 = 36.0;
/// `StatsScreen`'s footer (Done)
const STATS_FOOTER: f32 = 33.0;
const RULES_FOOTER: f32 = 33.0;
const RULE_ROW: f32 = 24.0;
const RULE_ROW_W: f32 = 220.0;

/// A row of the Game Rules list.
#[derive(Clone, Copy)]
enum RuleRow {
    Category(&'static str),
    Rule(usize),
}
const LIST_TOP: f32 = 49.0;
const LIST_BOTTOM: f32 = 60.0;
const ROW_HEIGHT: f32 = 36.0;
const ROW_WIDTH: f32 = 270.0;
// create_world.rs
const TAB_BAR: f32 = 24.0;
const FOOTER: f32 = 33.0;
const TABS: [&str; 3] = ["createWorld.tab.game.title", "createWorld.tab.world.title", "createWorld.tab.more.title"];
const DIFFICULTIES: [&str; 4] = ["peaceful", "easy", "normal", "hard"];
const NAME: horizon_render_core::clipboard::FieldId = ("world.name", 0);
const SEED: horizon_render_core::clipboard::FieldId = ("world.seed", 0);
const EDIT_NAME: horizon_render_core::clipboard::FieldId = ("world.edit.name", 0);

fn tr(key: &str) -> String {
    Text::translate(key, &[]).plain()
}
/// `CycleButton`'s "Label: Value".
fn labelled(key: &str, value: String) -> String {
    Text::translate("options.generic_value", &[Text::translate(key, &[]), Text::literal(value)]).plain()
}
fn on_off(on: bool) -> String {
    tr(if on { "options.on" } else { "options.off" })
}
fn game_mode_key(mode: u8) -> &'static str {
    ["selectWorld.gameMode.survival", "selectWorld.gameMode.hardcore", "selectWorld.gameMode.creative"][mode as usize % 3]
}
/// create_world.rs `grid`
fn grid(w: f32, h: f32, tab: usize) -> (f32, f32) {
    let (gw, gh) = match tab {
        0 => (210.0, 117.0),
        1 => (310.0, 117.0),
        _ => (210.0, 76.0),
    };
    let area = h - TAB_BAR - FOOTER;
    (((w - gw) * 0.5).trunc(), TAB_BAR + ((area - gh) * 0.166_666_67).trunc())
}
/// create_world.rs `tabs`: the tab row's left and each tab's width
fn tabs(w: f32) -> (f32, f32) {
    let width = w.min(400.0) - 28.0;
    let even = |v: f32| (v / 2.0).trunc() * 2.0;
    (even(((w - width) / 2.0).trunc()), even((width / TABS.len() as f32).trunc()))
}
/// `dd/MM/yyyy, HH:mm` of ms since 1970 (UTC: the calculator has no zone)
fn date(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let (days, rest) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // civil_from_days
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{d:02}/{m:02}/{y}, {:02}:{:02}", rest / 3600, rest % 3600 / 60)
}

impl Menu {
    pub fn new(root: &Path) -> Self {
        // SplashManager: a random line of texts/splashes.txt
        let splash = std::fs::read_to_string(root.join("assets/minecraft/texts/splashes.txt")).ok().and_then(|t| {
            let lines: Vec<&str> = t.lines().filter(|l| !l.trim().is_empty()).collect();
            let seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as usize);
            lines.get(seed % lines.len().max(1)).map(|s| s.to_string())
        });
        Self {
            screen: Screen::Title,
            focus: 0,
            splash,
            started: std::time::Instant::now(),
            data: root.to_path_buf(),
            worlds: Vec::new(),
            selected: None,
            scroll: 0.0,
            create: Creating::default(),
            caret: ui::Caret::default(),
            opened: std::time::Instant::now(),
            death_message: String::new(),
            death_score: 0,
            hardcore: false,
            info_back: Screen::Title,
            stats: Vec::new(),
            rules: Default::default(),
            rules_before: Default::default(),
            rule_text: Default::default(),
            rules_scroll: 0.0,
            stat_values: Default::default(),
            stat_tab: 0,
            stat_scroll: 0.0,
            adv_data: Default::default(),
            adv_tab: 0,
            adv_sel: None,
            adv_scroll: None,
            edit_name: String::new(),
            edit_note: String::new(),
            difficulty: 2,
            commands: false,
        }
    }

    /// `Gui.setScreen(new DeathScreen(cause, hardcore))`.
    pub fn died(&mut self, message: String, score: i32, hardcore: bool) {
        self.death_message = message;
        self.death_score = score;
        self.hardcore = hardcore;
        self.open(Screen::Dead);
    }

    /// The death screens' buttons wait 20 ticks.
    fn waiting(&self) -> bool {
        self.opened.elapsed() < std::time::Duration::from_secs(1)
    }

    pub fn open(&mut self, screen: Screen) {
        match screen {
            Screen::SelectWorld => {
                self.worlds = worlds::list(&self.data);
                self.selected = if self.worlds.is_empty() { None } else { Some(0) };
                self.scroll = 0.0;
            }
            Screen::CreateWorld => self.create = Creating::default(),
            Screen::Info(_) if !matches!(self.screen, Screen::Info(_)) => self.info_back = self.screen,
            Screen::EditWorld => {
                self.edit_name = self.selected.and_then(|i| self.worlds.get(i)).map_or(String::new(), |w| w.level.name.clone());
                self.edit_note.clear();
            }
            _ => {}
        }
        self.screen = screen;
        self.focus = 0;
        self.opened = std::time::Instant::now();
    }

    /// The screen's widgets, in focus order.
    fn items(&self, w: f32, h: f32) -> Vec<Item> {
        let item = |rect: [f32; 4], label: String, kind: Kind| Item { rect, label, icon: None, kind };
        let b = |x: f32, y: f32, bw: f32, key: &str, kind: Kind| item([x, y, bw, 20.0], tr(key), kind);
        let mut v = Vec::new();
        match self.screen {
            Screen::Title => {
                let cx = (w / 2.0).floor();
                let y = (h / 4.0).floor() + 48.0;
                v.push(b(cx - 100.0, y, 200.0, "menu.singleplayer", Kind::Open(Screen::SelectWorld)));
                v.push(b(cx - 100.0, y + 24.0, 200.0, "menu.multiplayer", Kind::Act(Action::Multiplayer)));
                v.push(b(cx - 100.0, y + 48.0, 200.0, "menu.online", Kind::Open(Screen::Info(1))));
                v.push(b(cx - 100.0, y + 96.0, 98.0, "menu.options", Kind::Act(Action::Options)));
                v.push(b(cx + 2.0, y + 96.0, 98.0, "menu.quit", Kind::Act(Action::Quit)));
                for (i, icon) in ["friends/friends", "icon/language", "icon/accessibility"].into_iter().enumerate() {
                    let mut it = item([cx - 34.0 + i as f32 * 24.0, y + 72.0, 20.0, 20.0], String::new(), Kind::Open(Screen::Info(2 + i as u8)));
                    it.icon = Some(icon);
                    v.push(it);
                }
            }
            Screen::Pause => {
                let (x0, y0) = (((w - 212.0) * 0.5).floor(), ((h - 166.0) * 0.25).floor());
                v.push(b(x0 + 4.0, y0 + 50.0, 204.0, "menu.returnToGame", Kind::Act(Action::Resume)));
                v.push(b(x0 + 4.0, y0 + 74.0, 98.0, "gui.advancements", Kind::Open(Screen::Advancements)));
                v.push(b(x0 + 110.0, y0 + 74.0, 98.0, "gui.stats", Kind::Open(Screen::Stats)));
                v.push(b(x0 + 4.0, y0 + 122.0, 98.0, "menu.options", Kind::Act(Action::Options)));
                v.push(b(x0 + 110.0, y0 + 122.0, 98.0, "options.worldOptions.button", Kind::Open(Screen::WorldOptions)));
                v.push(b(x0 + 4.0, y0 + 146.0, 204.0, "menu.returnToMenu", Kind::Act(Action::QuitToTitle)));
                for (i, icon) in ["pause_menu/bug", "pause_menu/social_interactions", "friends/friends", "pause_menu/player_reporting"]
                    .into_iter()
                    .enumerate()
                {
                    let mut it = item([x0 + 60.0 + i as f32 * 24.0, y0 + 98.0, 20.0, 20.0], String::new(), Kind::Open(Screen::Info([17, 2, 2, 9][i])));
                    it.icon = Some(icon);
                    v.push(it);
                }
            }
            Screen::Dead => {
                // DeathScreen.init: `width / 2 - 100`, `height / 4 + 72` and `+ 96`
                let (x, y) = ((w / 2.0).floor() - 100.0, (h / 4.0).floor());
                let wait = self.waiting();
                let act = |k: Kind| if wait { Kind::Inactive } else { k };
                let respawn = if self.hardcore { "deathScreen.spectate" } else { "deathScreen.respawn" };
                v.push(b(x, y + 72.0, 200.0, respawn, act(Kind::Act(Action::Respawn))));
                // handleExitToTitleScreen: hardcore leaves at once, else it asks
                let title = if self.hardcore { Kind::Act(Action::QuitToTitle) } else { Kind::Open(Screen::DeathConfirm) };
                v.push(b(x, y + 96.0, 200.0, "deathScreen.titleScreen", act(title)));
            }
            Screen::DeathConfirm => {
                // ConfirmScreen.addButtons: 150 wide, at clamp(message bottom
                // + 20, height / 6 + 96, height - 24)
                let y = (110.0f32).clamp((h / 6.0).floor() + 96.0, h - 24.0);
                let wait = self.waiting();
                let act = |k: Kind| if wait { Kind::Inactive } else { k };
                v.push(b((w / 2.0).floor() - 155.0, y, 150.0, "deathScreen.titleScreen", act(Kind::Act(Action::QuitToTitle))));
                v.push(b((w / 2.0).floor() + 5.0, y, 150.0, "deathScreen.respawn", act(Kind::Act(Action::Respawn))));
            }
            Screen::Options(_) => {
                for i in 0..2u8 {
                    let x = (w / 2.0).floor() - 155.0 + i as f32 * 160.0;
                    v.push(item([x, 29.0, 150.0, 20.0], String::new(), Kind::Slider(i)));
                }
                // not vanilla's: the size new worlds are made with
                v.push(item([(w / 2.0).floor() - 155.0, 53.0, 150.0, 20.0], String::new(), Kind::Slider(2)));
                // Video Settings' Particles, beside it
                v.push(item([(w / 2.0).floor() + 5.0, 53.0, 150.0, 20.0], String::new(), Kind::Slider(3)));
                let rows = [
                    "options.skinCustomisation",
                    "options.sounds",
                    "options.video",
                    "options.controls",
                    "options.language",
                    "options.chat",
                    "options.resourcepack",
                    "options.accessibility",
                    "options.telemetry",
                    "options.credits_and_attribution",
                ];
                let in_world = matches!(self.screen, Screen::Options(true));
                for (i, key) in rows.iter().enumerate() {
                    let x = (w / 2.0).floor() - 155.0 + (i % 2) as f32 * 160.0;
                    let y = 89.0 + (i / 2) as f32 * 24.0;
                    if y + 20.0 <= h - 33.0 {
                        let kind = match *key {
                            "options.video" => Kind::Open(Screen::Video(in_world)),
                            "options.controls" => Kind::Open(Screen::Controls(in_world)),
                            "options.skinCustomisation" => Kind::Open(Screen::Info(5)),
                            "options.sounds" => Kind::Open(Screen::Info(6)),
                            "options.language" => Kind::Open(Screen::Info(3)),
                            "options.chat" => Kind::Open(Screen::Info(7)),
                            "options.resourcepack" => Kind::Open(Screen::Info(8)),
                            "options.accessibility" => Kind::Open(Screen::Info(4)),
                            "options.telemetry" => Kind::Open(Screen::Info(9)),
                            "options.credits_and_attribution" => Kind::Open(Screen::Info(10)),
                            _ => Kind::Inactive,
                        };
                        v.push(b(x, y, 150.0, key, kind));
                    }
                }
                v.push(b((w / 2.0).floor() - 100.0, h - 27.0, 200.0, "gui.done", Kind::Act(Action::Done)));
            }
            Screen::Video(_) => {
                // resolution, view bobbing, chunk loading, show fps, smooth
                // lighting, fog, chunk borders, frame generation; then Performance...
                for (i, s) in [4u8, 5, 6, 7, 19, 20, 21, 25].into_iter().enumerate() {
                    let x = (w / 2.0).floor() - 155.0 + (i % 2) as f32 * 160.0;
                    let y = 29.0 + (i / 2) as f32 * 24.0;
                    v.push(item([x, y, 150.0, 20.0], String::new(), Kind::Slider(s)));
                }
                let in_world = matches!(self.screen, Screen::Video(true));
                v.push(item([(w / 2.0).floor() - 75.0, 29.0 + 4.0 * 24.0, 150.0, 20.0], "Performance...".into(), Kind::Open(Screen::Performance(in_world))));
                v.push(b((w / 2.0).floor() - 100.0, h - 27.0, 200.0, "gui.done", Kind::Act(Action::Done)));
            }
            Screen::Performance(_) => {
                for i in 0..9u8 {
                    let x = (w / 2.0).floor() - 155.0 + (i % 2) as f32 * 160.0;
                    let y = 29.0 + (i / 2) as f32 * 24.0;
                    v.push(item([x, y, 150.0, 20.0], String::new(), Kind::Slider(10 + i)));
                }
                v.push(b((w / 2.0).floor() - 100.0, h - 27.0, 200.0, "gui.done", Kind::Act(Action::Done)));
            }
            Screen::Controls(_) => {
                for i in 0..2u8 {
                    let x = (w / 2.0).floor() - 155.0 + i as f32 * 160.0;
                    v.push(item([x, 29.0, 150.0, 20.0], String::new(), Kind::Slider(8 + i)));
                }
                // ControlsScreen: Sneak and Sprint (Hold/Toggle), Auto-Jump
                for (k, id) in [23u8, 24, 22].into_iter().enumerate() {
                    let x = (w / 2.0).floor() - 155.0 + (k % 2) as f32 * 160.0;
                    v.push(item([x, 53.0 + (k / 2) as f32 * 24.0, 150.0, 20.0], String::new(), Kind::Slider(id)));
                }
                v.push(b((w / 2.0).floor() - 100.0, h - 27.0, 200.0, "gui.done", Kind::Act(Action::Done)));
            }
            Screen::SelectWorld => {
                for i in 0..self.worlds.len() {
                    v.push(item(self.row_rect(i, w), String::new(), Kind::Row(i)));
                }
                let chosen = self.selected.is_some();
                let c = (w / 2.0).floor();
                let play = match self.selected.and_then(|i| self.worlds.get(i)) {
                    Some(world) => Kind::Act(Action::Play(world.folder.clone())),
                    None => Kind::Inactive,
                };
                v.push(b(c - 154.0, h - 52.0, 150.0, "selectWorld.select", play));
                v.push(b(c + 4.0, h - 52.0, 150.0, "selectWorld.create", Kind::Open(Screen::CreateWorld)));
                v.push(b(c - 154.0, h - 28.0, 71.0, "selectWorld.edit", if chosen { Kind::Open(Screen::EditWorld) } else { Kind::Inactive }));
                v.push(b(c - 75.0, h - 28.0, 71.0, "selectWorld.delete", if chosen { Kind::Delete } else { Kind::Inactive }));
                v.push(b(c + 4.0, h - 28.0, 71.0, "selectWorld.recreate", if chosen { Kind::Recreate } else { Kind::Inactive }));
                v.push(b(c + 83.0, h - 28.0, 71.0, "gui.back", Kind::Open(Screen::Title)));
            }
            Screen::Info(_) => {
                v.push(b((w / 2.0).floor() - 100.0, h - 27.0, 200.0, "gui.done", Kind::Open(self.info_back)));
            }
            Screen::EditWorld => {
                // EditWorldScreen: the name box, then a column of 200-wide buttons
                let x = (w / 2.0).floor() - 100.0;
                v.push(item([x, 40.0, 200.0, 20.0], String::new(), Kind::Field(2)));
                v.push(b(x, 66.0, 200.0, "selectWorld.edit.resetIcon", Kind::Inactive));
                v.push(b(x, 88.0, 200.0, "selectWorld.edit.openFolder", Kind::Inactive));
                v.push(b(x, 110.0, 200.0, "selectWorld.edit.backup", Kind::Backup));
                v.push(b(x, 132.0, 200.0, "selectWorld.edit.backupFolder", Kind::Inactive));
                v.push(b(x, 154.0, 200.0, "selectWorld.edit.optimize", Kind::Open(Screen::Info(18))));
                v.push(b(x, h - 28.0, 98.0, "selectWorld.edit.save", Kind::SaveEdit));
                v.push(b(x + 102.0, h - 28.0, 98.0, "gui.cancel", Kind::Open(Screen::SelectWorld)));
            }
            Screen::Advancements => {
                v.push(b((w / 2.0).floor() - 100.0, h - 27.0, 200.0, "gui.done", Kind::Open(Screen::Pause)));
            }
            Screen::Stats => {
                let (x0, tw) = tabs(w);
                for i in 0..3 {
                    let kind = if self.stat_tab_active(i) { Kind::StatTab(i) } else { Kind::Inactive };
                    v.push(item([x0 + tw * i as f32, 0.0, tw, TAB_BAR], String::new(), kind));
                }
                v.push(b((w / 2.0).floor() - 100.0, h - STATS_FOOTER + 6.0, 200.0, "gui.done", Kind::Open(Screen::Pause)));
            }
            Screen::GameRules(_) => {
                // RuleList: a row each, the switch or box on its right (44 wide)
                let left = ((w - RULE_ROW_W) / 2.0).floor();
                for (i, row) in self.rule_rows().iter().enumerate() {
                    let y = RULES_TOP + 2.0 + RULE_ROW * i as f32 - self.rules_scroll;
                    if let RuleRow::Rule(r) = row {
                        v.push(item([left + RULE_ROW_W - 44.0 - 2.0, y + 2.0, 44.0, 20.0], String::new(), Kind::Rule(*r)));
                    }
                }
                let x = ((w - 308.0) * 0.5).trunc();
                let done = if self.rules_invalid() { Kind::Inactive } else { Kind::RulesDone };
                v.push(b(x, h - 27.0, 150.0, "gui.done", done));
                v.push(b(x + 158.0, h - 27.0, 150.0, "gui.cancel", Kind::RulesCancel));
            }
            Screen::WorldOptions => {
                let x = (w / 2.0).floor() - 155.0;
                let difficulty = labelled("options.difficulty", tr(&format!("options.difficulty.{}", DIFFICULTIES[self.difficulty as usize % 4])));
                // hardcore is locked at Hard
                v.push(item([x, 40.0, 310.0, 20.0], difficulty, if self.hardcore { Kind::Inactive } else { Kind::Cycle(3) }));
                // `ShareToLanScreen`'s Allow Cheats, here (no LAN on the calculator)
                v.push(item([x, 64.0, 310.0, 20.0], labelled("selectWorld.allowCommands", on_off(self.commands)), Kind::Cycle(4)));
                // InWorldGameRulesScreen
                v.push(item([x, 88.0, 310.0, 20.0], format!("{}...", tr("selectWorld.gameRules")), Kind::Open(Screen::GameRules(true))));
                v.push(b((w / 2.0).floor() - 100.0, h - 27.0, 200.0, "gui.done", Kind::Open(Screen::Pause)));
            }
            Screen::DeleteWorld => {
                let y = self.confirm_buttons_y(h);
                v.push(b((w / 2.0).floor() - 152.0, y, 150.0, "selectWorld.deleteButton", Kind::Confirm));
                v.push(b((w / 2.0).floor() + 2.0, y, 150.0, "gui.cancel", Kind::Open(Screen::SelectWorld)));
            }
            Screen::CreateWorld => {
                let (x0, tw) = tabs(w);
                for i in 0..TABS.len() {
                    v.push(item([x0 + tw * i as f32, 0.0, tw, TAB_BAR], String::new(), Kind::Tab(i)));
                }
                let o = &self.create;
                let (gx, gy) = grid(w, h, o.tab);
                match o.tab {
                    0 => {
                        v.push(item([gx + 1.0, gy + 13.0, 208.0, 20.0], String::new(), Kind::Field(0)));
                        v.push(item([gx, gy + 41.0, 210.0, 20.0], labelled("selectWorld.gameMode", tr(game_mode_key(o.mode))), Kind::Cycle(0)));
                        let difficulty = labelled(
                            "options.difficulty",
                            tr(&format!("options.difficulty.{}", DIFFICULTIES[o.difficulty as usize])),
                        );
                        let hard = o.mode == 1;
                        v.push(item([gx, gy + 69.0, 210.0, 20.0], difficulty, if hard { Kind::Inactive } else { Kind::Cycle(1) }));
                        let commands = labelled("selectWorld.allowCommands", on_off(o.commands()));
                        v.push(item([gx, gy + 97.0, 210.0, 20.0], commands, if hard { Kind::Inactive } else { Kind::Cycle(2) }));
                    }
                    1 => {
                        v.push(item([gx, gy, 150.0, 20.0], labelled("selectWorld.mapType", tr("generator.minecraft.normal")), Kind::Inactive));
                        v.push(b(gx + 160.0, gy, 150.0, "selectWorld.customizeType", Kind::Open(Screen::Info(16))));
                        v.push(item([gx, gy + 41.0, 308.0, 20.0], String::new(), Kind::Field(1)));
                        v.push(item([gx + 266.0, gy + 73.0, 44.0, 20.0], on_off(o.structures), Kind::Cycle(6)));
                        v.push(item([gx + 266.0, gy + 97.0, 44.0, 20.0], on_off(o.bonus_chest), Kind::Cycle(5)));
                    }
                    _ => {
                        for (i, key) in ["selectWorld.gameRules", "selectWorld.experiments", "selectWorld.dataPacks"].iter().enumerate() {
                            let kind = if i == 0 { Kind::Open(Screen::GameRules(false)) } else { Kind::Open(Screen::Info(13 + i as u8)) };
                            v.push(b(gx, gy + 28.0 * i as f32, 210.0, key, kind));
                        }
                    }
                }
                let x = ((w - 308.0) * 0.5).trunc();
                v.push(b(x, h - 27.0, 150.0, "selectWorld.create", Kind::Create));
                v.push(b(x + 158.0, h - 27.0, 150.0, "gui.cancel", Kind::Open(Screen::SelectWorld)));
            }
        }
        v
    }

    fn row_rect(&self, i: usize, w: f32) -> [f32; 4] {
        let left = (w / 2.0).floor() - ROW_WIDTH / 2.0;
        [left, LIST_TOP + 4.0 + i as f32 * ROW_HEIGHT - self.scroll - 2.0, ROW_WIDTH, ROW_HEIGHT]
    }

    fn delete_message(&self) -> Vec<String> {
        let name = self.selected.and_then(|i| self.worlds.get(i)).map_or(String::new(), |w| w.level.name.clone());
        vec![Text::translate("selectWorld.deleteWarning", &[Text::literal(name)]).plain()]
    }
    /// ConfirmScreen: the title at 70, the message lines from 90, the buttons under them
    fn confirm_buttons_y(&self, _h: f32) -> f32 {
        90.0 + self.delete_message().len() as f32 * 9.0 + 12.0
    }

    /// (tests) the Statistics screen's tab
    pub fn set_stat_tab(&mut self, t: usize) {
        self.stat_tab = t;
    }
    /// `AdvancementsScreen` (game/advancements_screen.rs `draw_advancements`):
    /// the window, the tab's background tiles, the lines between parents
    /// and children (black under white), the frames and icons, the tabs
    /// above, the title; the selected advancement's title, description
    /// and progress as a tooltip.
    fn draw_advancements(&mut self, gui: &Gui, batch: &mut HudBatch) {
        use crate::advance::Node;
        use horizon_motion_core::advancements::Frame;
        let atlas = &gui.atlas;
        let (w, h) = (batch.width, batch.height);
        let (left, top) = (((w - 252.0) / 2.0).floor(), ((h - 140.0) / 2.0).floor());
        let (ix, iy) = (left + 9.0, top + 18.0);
        ui::menu_background(batch, atlas, 0.0, 0.0, w, h, true);
        {
            let t = tr("gui.advancements");
            let tw = HudBatch::text_width(atlas, &t);
            batch.text(atlas, &t, ((w - tw) / 2.0).floor(), 12.0, u32::MAX, true);
        }
        let data = &self.adv_data;
        let here: Vec<usize> = (0..data.nodes.len()).filter(|&i| data.nodes[i].tab == self.adv_tab).collect();
        if here.is_empty() {
            batch.fill(atlas, ix, iy, 234.0, 113.0, 0xFF00_0000);
            for (key, y) in [("advancements.empty", iy + 56.0 - 4.0), ("advancements.sad_label", iy + 113.0 - 9.0)] {
                let t = Text::translate(key, &[]);
                let tw = atlas.font.width_text(&t);
                batch.text_styled(atlas, &t, (ix + 117.0 - tw / 2.0).floor(), y, u32::MAX, true);
            }
        } else {
            // the bounds; centred when opened, then following the selection
            let (mut min_x, mut min_y, mut max_x, mut max_y) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
            for &i in &here {
                let (x, y) = data.nodes[i].pos;
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x + 28);
                max_y = max_y.max(y + 27);
            }
            let (mut sx, mut sy) = self.adv_scroll.unwrap_or((117 - (max_x + min_x) / 2, 56 - (max_y + min_y) / 2));
            if let Some(sel) = self.adv_sel {
                let (x, y) = data.nodes[sel].pos;
                if x + sx < 4 { sx = 4 - x; }
                if x + sx + 30 > 234 { sx = 234 - 30 - x; }
                if y + sy < 4 { sy = 4 - y; }
                if y + sy + 30 > 113 { sy = 113 - 30 - y; }
            }
            self.adv_scroll = Some((sx, sy));
            let start = batch.vertices.len();
            let bg = data.tabs.get(self.adv_tab).map(|t| t.2.clone()).unwrap_or_default();
            let bg = bg.strip_prefix("minecraft:").unwrap_or(&bg).to_string();
            let (l, t) = ((sx % 16) as f32, (sy % 16) as f32);
            for x in -1..=15 {
                for y in -1..=8 {
                    batch.sprite_scaled(atlas, &bg, ix + l + 16.0 * x as f32, iy + t + 16.0 * y as f32, 16.0, 16.0, u32::MAX);
                }
            }
            let (ox, oy) = (ix as i32 + sx, iy as i32 + sy);
            for background in [true, false] {
                let col = if background { 0xFF00_0000 } else { u32::MAX };
                let hline = |batch: &mut HudBatch, x0: i32, x1: i32, y: i32| {
                    let (a, b) = (x0.min(x1), x0.max(x1));
                    batch.fill(atlas, a as f32, y as f32, (b + 1 - a) as f32, 1.0, col);
                };
                let vline = |batch: &mut HudBatch, x: i32, y0: i32, y1: i32| {
                    let (a, b) = (y0.min(y1), y0.max(y1));
                    if b > a + 1 {
                        batch.fill(atlas, x as f32, (a + 1) as f32, 1.0, (b - a - 1) as f32, col);
                    }
                };
                for &i in &here {
                    let Some(p) = data.nodes[i].parent else { continue };
                    let (px, py) = data.nodes[p].pos;
                    let (mx, my) = data.nodes[i].pos;
                    let dep_x = ox + px + 13;
                    let split_x = ox + px + 26 + 4;
                    let dep_y = oy + py + 13;
                    let (my_x, my_y) = (ox + mx + 13, oy + my + 13);
                    if background {
                        hline(batch, split_x, dep_x, dep_y - 1);
                        hline(batch, split_x + 1, dep_x, dep_y);
                        hline(batch, split_x, dep_x, dep_y + 1);
                        hline(batch, my_x, split_x - 1, my_y - 1);
                        hline(batch, my_x, split_x - 1, my_y);
                        hline(batch, my_x, split_x - 1, my_y + 1);
                        vline(batch, split_x - 1, my_y, dep_y);
                        vline(batch, split_x + 1, my_y, dep_y);
                    } else {
                        hline(batch, split_x, dep_x, dep_y);
                        hline(batch, my_x, split_x, my_y);
                        vline(batch, split_x, my_y, dep_y);
                    }
                }
            }
            let frame_sprite = |n: &Node| match (n.frame, n.done) {
                (Frame::Task, true) => "gui/sprites/advancements/task_frame_obtained",
                (Frame::Task, false) => "gui/sprites/advancements/task_frame_unobtained",
                (Frame::Goal, true) => "gui/sprites/advancements/goal_frame_obtained",
                (Frame::Goal, false) => "gui/sprites/advancements/goal_frame_unobtained",
                (Frame::Challenge, true) => "gui/sprites/advancements/challenge_frame_obtained",
                (Frame::Challenge, false) => "gui/sprites/advancements/challenge_frame_unobtained",
            };
            for &i in &here {
                let n = &data.nodes[i];
                if n.hidden && !n.done {
                    continue;
                }
                let (x, y) = ((ox + n.pos.0) as f32, (oy + n.pos.1) as f32);
                batch.sprite_scaled(atlas, frame_sprite(n), x + 3.0, y, 26.0, 26.0, u32::MAX);
                if let Some(icon) = crate::hud::stack_icon(gui, &horizon_motion_core::items::ItemStack::new(&n.icon, 1)) {
                    batch.sprite_scaled(atlas, &icon, x + 8.0, y + 5.0, 16.0, 16.0, u32::MAX);
                }
                if self.adv_sel == Some(i) {
                    batch.fill(atlas, x + 3.0, y, 26.0, 26.0, 0x60FF_FFFF);
                }
            }
            batch.clip_since(start, ix, iy, ix + 234.0, iy + 113.0);
        }
        // the window, the tabs above it, the title
        batch.sprite_region(atlas, "gui/advancements/window", [left, top, 252.0, 140.0], 256.0, 256.0);
        if data.tabs.len() > 1 {
            let n = data.tabs.len().min(8);
            for (i, (_, icon, _)) in data.tabs.iter().take(8).enumerate() {
                let (x, y) = (left + 32.0 * i as f32, top - 28.0);
                let part = if i == 0 { "above_left" } else if i == n - 1 { "above_right" } else { "above_middle" };
                let sel = if i == self.adv_tab { "_selected" } else { "" };
                batch.sprite_scaled(atlas, &format!("gui/sprites/advancements/tab_{part}{sel}"), x, y, 28.0, 32.0, u32::MAX);
                if let Some(ic) = crate::hud::stack_icon(gui, &horizon_motion_core::items::ItemStack::new(icon, 1)) {
                    batch.sprite_scaled(atlas, &ic, x + 6.0, y + 9.0, 16.0, 16.0, u32::MAX);
                }
            }
        }
        let title = data.tabs.get(self.adv_tab).map_or_else(|| tr("gui.advancements"), |t| t.0.clone());
        batch.text(atlas, &title, left + 8.0, top + 6.0, 0xFF40_4040, false);
        // the selected one: its title, description and progress
        if let Some(sel) = self.adv_sel.filter(|&s| s < data.nodes.len() && data.nodes[s].tab == self.adv_tab) {
            let n = &data.nodes[sel];
            let mut lines = vec![Text::literal(n.title.clone())];
            let colour = if n.frame == Frame::Challenge { horizon_render_core::text::DARK_PURPLE } else { horizon_render_core::text::GREEN };
            for l in atlas.font.split(&Text::literal(n.description.clone()), 163.0) {
                lines.push(l.with_color(colour));
            }
            if n.counts.1 > 1 {
                lines.push(Text::translate("advancements.progress", &[Text::literal(n.counts.0.to_string()), Text::literal(n.counts.1.to_string())]));
            }
            let (x, y) = (((ix as i32) + self.adv_scroll.unwrap_or_default().0 + n.pos.0 + 26) as f32, ((iy as i32) + self.adv_scroll.unwrap_or_default().1 + n.pos.1) as f32);
            ui::tooltip(batch, atlas, &lines, (x.min(w - 120.0), y));
        }
    }

    /// The Statistics list: its rows' height and how many (`stats_rows`).
    fn stat_rows(&self) -> (f32, usize) {
        match self.stat_tab {
            0 => (14.0, crate::stats::CUSTOM.len()),
            1 => (22.0, self.stat_values.items(None).len() + 1),
            _ => (36.0, self.stat_values.mobs().len()),
        }
    }
    /// The Items and Mobs tabs are active only while their list has rows.
    fn stat_tab_active(&self, i: usize) -> bool {
        match i {
            1 => !self.stat_values.items(None).is_empty(),
            2 => !self.stat_values.mobs().is_empty(),
            _ => true,
        }
    }

    /// `StatsScreen`: the tab bar, the tab's list between the separators,
    /// Done (game/stats_screen.rs `draw_stats`).
    fn draw_stats(&self, gui: &Gui, batch: &mut HudBatch) {
        use crate::stats::{COLUMNS, CUSTOM, Format, format};
        let atlas = &gui.atlas;
        let (w, h) = (batch.width, batch.height);
        let (top, bottom) = (TAB_BAR, h - STATS_FOOTER);
        ui::tiled(batch, atlas, "gui/tab_header_background", 0.0, 0.0, w, TAB_BAR, 16.0, u32::MAX);
        ui::menu_background(batch, atlas, 0.0, TAB_BAR, w, h - TAB_BAR, true);
        ui::tiled_sized(batch, atlas, "gui/footer_separator", 0.0, bottom, w, 2.0, [32.0, 2.0], u32::MAX);
        // the tabs
        let (x0, tw) = tabs(w);
        let right = x0 + tw * 3.0;
        for (x, width) in [(0.0, x0), (right, w - right)] {
            ui::tiled_sized(batch, atlas, "gui/header_separator", x, TAB_BAR - 2.0, width, 2.0, [32.0, 2.0], u32::MAX);
        }
        let items = self.items(w, h);
        let focusable: Vec<usize> = (0..items.len()).filter(|&i| items[i].kind != Kind::Inactive).collect();
        let focused = focusable.get(self.focus).copied();
        const LABELS: [&str; 3] = ["stat.generalButton", "stat.itemsButton", "stat.mobsButton"];
        for t in 0..3 {
            let x = x0 + tw * t as f32;
            let selected = self.stat_tab == t;
            let hover = focused.is_some_and(|f| items[f].kind == Kind::StatTab(t));
            let sprite = match (selected, hover) {
                (true, true) => "gui/sprites/widget/tab_selected_highlighted",
                (true, false) => "gui/sprites/widget/tab_selected",
                (false, true) => "gui/sprites/widget/tab_highlighted",
                (false, false) => "gui/sprites/widget/tab",
            };
            ui::nine_slice(batch, atlas, sprite, x, 0.0, tw, TAB_BAR, u32::MAX);
            let label = Text::translate(LABELS[t], &[]);
            let lw = atlas.font.width_text(&label);
            let colour = if selected || self.stat_tab_active(t) { u32::MAX } else { 0xFFA0_A0A0 };
            batch.text_styled(atlas, &label, (x + (tw - lw) / 2.0).floor(), 8.0, colour, true);
            if selected {
                batch.fill(atlas, x + 2.0, TAB_BAR - 3.0, tw - 4.0, 1.0, u32::MAX);
            }
        }
        // the list
        let (row_h, _) = self.stat_rows();
        let left = ((w - 280.0) / 2.0).floor();
        let row_y = |i: usize| top + 4.0 + i as f32 * row_h - self.stat_scroll;
        let visible = |y: f32| y >= top && y + row_h <= bottom;
        let s = &self.stat_values;
        match self.stat_tab {
            0 => {
                let mut rows: Vec<(String, String)> = CUSTOM
                    .iter()
                    .map(|(k, f)| (Text::translate(&format!("stat.minecraft.{k}"), &[]).plain(), format(*f, s.get("custom", k))))
                    .collect();
                rows.sort_by(|a, b| a.0.cmp(&b.0));
                for (i, (label, value)) in rows.iter().enumerate() {
                    let y = row_y(i);
                    if !visible(y) {
                        continue;
                    }
                    let colour = if i % 2 == 0 { u32::MAX } else { 0xFFBA_BABA };
                    let ty = (y + (row_h - 8.0) / 2.0).floor();
                    batch.text(atlas, label, left + 2.0, ty, colour, true);
                    let vw = HudBatch::text_width(atlas, value);
                    batch.text(atlas, value, left + 280.0 - vw - 4.0, ty, colour, true);
                }
            }
            1 => {
                let list = s.items(None);
                // the header row: a column's picture on a slot
                let y = row_y(0);
                if visible(y) {
                    for (c, (_, sprite)) in COLUMNS.iter().enumerate() {
                        let x = left + 75.0 + 40.0 * c as f32 - 18.0;
                        batch.sprite(atlas, "gui/sprites/container/slot", x, y + 1.0);
                        batch.sprite(atlas, sprite, x, y + 1.0);
                    }
                }
                for (i, id) in list.iter().enumerate() {
                    let y = row_y(i + 1);
                    if !visible(y) {
                        continue;
                    }
                    batch.sprite(atlas, "gui/sprites/container/slot", left + 1.0, y + 1.0);
                    if let Some(icon) = crate::hud::stack_icon(gui, &horizon_motion_core::items::ItemStack::new(id, 1)) {
                        batch.sprite_scaled(atlas, &icon, left + 2.0, y + 2.0, 16.0, 16.0, u32::MAX);
                    }
                    let colour = if (i + 1) % 2 == 0 { u32::MAX } else { 0xFFBA_BABA };
                    for (c, (ty, _)) in COLUMNS.iter().enumerate() {
                        let x = left + 75.0 + 40.0 * c as f32;
                        let v = s.get(ty, id);
                        // a column with nothing for an item that can't be (mined) shows "-"
                        let text = if c == 0 && v == 0 { Text::translate("stats.none", &[]).plain() } else { format(Format::Default, v) };
                        let tw = HudBatch::text_width(atlas, &text);
                        batch.text(atlas, &text, x - tw, (y + 7.0).floor(), colour, true);
                    }
                }
            }
            _ => {
                for (i, mob) in s.mobs().iter().enumerate() {
                    let y = row_y(i);
                    if !visible(y) {
                        continue;
                    }
                    let name = Text::translate(&format!("entity.{}", mob.replace(':', ".")), &[]);
                    let (kills, by) = (s.get("killed", mob), s.get("killed_by", mob));
                    let k = if kills == 0 {
                        Text::translate("stat_type.minecraft.killed.none", std::slice::from_ref(&name))
                    } else {
                        Text::translate("stat_type.minecraft.killed", &[Text::literal(kills.to_string()), name.clone()])
                    };
                    let b = if by == 0 {
                        Text::translate("stat_type.minecraft.killed_by.none", std::slice::from_ref(&name))
                    } else {
                        Text::translate("stat_type.minecraft.killed_by", &[name.clone(), Text::literal(by.to_string())])
                    };
                    batch.text_styled(atlas, &name, left + 2.0, y + 1.0, u32::MAX, true);
                    batch.text_styled(atlas, &k, left + 12.0, y + 10.0, if kills > 0 { 0xFFBA_BABA } else { 0xFF80_8080 }, true);
                    batch.text_styled(atlas, &b, left + 12.0, y + 19.0, if by > 0 { 0xFFBA_BABA } else { 0xFF80_8080 }, true);
                }
            }
        }
    }

    /// `RuleList.populateChildren`: the categories by id, each with its
    /// rules by their names' ids.
    fn rule_rows(&self) -> Vec<RuleRow> {
        let mut cats: Vec<&'static str> = Vec::new();
        for r in crate::rules::RULES {
            if !cats.contains(&r.category) {
                cats.push(r.category);
            }
        }
        cats.sort();
        let mut out = Vec::new();
        for c in cats {
            out.push(RuleRow::Category(c));
            let mut rules: Vec<usize> = (0..crate::rules::RULES.len()).filter(|&i| crate::rules::RULES[i].category == c).collect();
            rules.sort_by_key(|&i| crate::rules::name_key(&crate::rules::RULES[i]));
            out.extend(rules.into_iter().map(RuleRow::Rule));
        }
        out
    }
    /// A number box not holding a valid number (Done is off: `markInvalid`).
    fn rules_invalid(&self) -> bool {
        self.rule_text.iter().any(|(name, t)| crate::rules::RULES.iter().find(|r| r.name == *name).is_some_and(|r| !t.parse::<i32>().is_ok_and(|n| (r.min..=r.max).contains(&n))))
    }

    /// Handles a frame's keys; returns the pressed button's action.
    pub fn input(&mut self, nav: &Nav, settings: &mut Settings) -> Option<Action> {
        let (w, h) = (320.0, 240.0);
        let items = self.items(w, h);
        let focusable: Vec<usize> = (0..items.len()).filter(|&i| items[i].kind != Kind::Inactive).collect();
        if focusable.is_empty() {
            return nav.back.then_some(Action::Done).filter(|_| !matches!(self.screen, Screen::Title | Screen::Dead | Screen::DeathConfirm));
        }
        self.focus = self.focus.min(focusable.len() - 1);
        // Touchpad Cursor: the widget under the pointer is hovered (focused);
        // a press clicks it, a slider follows the pointer while held
        let mut clicked = false;
        if let Some((px, py)) = nav.pointer {
            let under = focusable.iter().position(|&i| {
                let [x, y, iw, ih] = items[i].rect;
                px >= x && px < x + iw && py >= y && py < y + ih
            });
            if let Some(k) = under {
                let kind = &items[focusable[k]].kind;
                // a world row is chosen by a click, not by passing over it
                if nav.click || (nav.moved && !matches!(kind, Kind::Row(_))) {
                    if let Kind::Row(i) = *kind
                        && nav.click
                    {
                        // a click on the chosen world plays it (vanilla's double click)
                        clicked = self.selected == Some(i);
                    } else {
                        clicked = nav.click;
                    }
                    self.focus = k;
                }
                if let Kind::Slider(s) = *kind {
                    if toggle(s) {
                        if nav.click {
                            set_slider(settings, s, 0.0);
                        }
                    } else if nav.click || nav.drag {
                        let [x, _, iw, _] = items[focusable[k]].rect;
                        set_slider(settings, s, ((px - x - 4.0) / (iw - 8.0)).clamp(0.0, 1.0));
                    }
                    clicked = false;
                }
            }
        }
        let current = items[focusable[self.focus]].kind.clone();
        // a text box takes the keys; Tab or Enter leaves it
        if let Kind::Field(f) = current
            && !clicked
        {
            let value = match f {
                0 => &mut self.create.name,
                1 => &mut self.create.seed,
                _ => &mut self.edit_name,
            };
            for &c in &nav.text {
                if c == '\u{8}' {
                    value.pop();
                } else if value.chars().count() < 32 {
                    value.push(c);
                }
            }
            if nav.tab || nav.enter {
                self.focus = (self.focus + 1) % focusable.len();
            }
            if nav.back {
                self.open(Screen::SelectWorld);
            }
            return None;
        }
        if self.screen == Screen::Advancements {
            // Tab (or 1 and 3) the next or last tree; the arrows the nearest
            // advancement that way; select or Escape back
            let n_tabs = self.adv_data.tabs.len().max(1);
            let mut tab = self.adv_tab.min(n_tabs - 1);
            if nav.tab || nav.text.contains(&'3') {
                tab = (tab + 1) % n_tabs;
            }
            if nav.text.contains(&'1') {
                tab = (tab + n_tabs - 1) % n_tabs;
            }
            if tab != self.adv_tab {
                self.adv_tab = tab;
                self.adv_sel = None;
                self.adv_scroll = None;
            }
            let here: Vec<usize> = (0..self.adv_data.nodes.len()).filter(|&i| self.adv_data.nodes[i].tab == self.adv_tab).collect();
            if self.adv_sel.is_none_or(|s| !here.contains(&s)) {
                self.adv_sel = here.first().copied();
            }
            let dir = if nav.left { Some((-1, 0)) } else if nav.right { Some((1, 0)) } else if nav.up { Some((0, -1)) } else if nav.down { Some((0, 1)) } else { None };
            if let (Some((dx, dy)), Some(sel)) = (dir, self.adv_sel) {
                let (sx, sy) = self.adv_data.nodes[sel].pos;
                let best = here.iter().copied().filter(|&i| {
                    let (x, y) = self.adv_data.nodes[i].pos;
                    (x - sx) * dx + (y - sy) * dy > 4
                }).min_by_key(|&i| {
                    let (x, y) = self.adv_data.nodes[i].pos;
                    let along = (x - sx) * dx + (y - sy) * dy;
                    let across = ((x - sx) * dy).abs() + ((y - sy) * dx).abs();
                    along + across * 2
                });
                if best.is_some() {
                    self.adv_sel = best;
                }
            }
            if nav.back || nav.select || clicked {
                self.open(Screen::Pause);
            }
            return None;
        }
        if self.screen == Screen::Stats {
            let (row_h, rows) = self.stat_rows();
            let content = row_h * rows as f32 + 4.0;
            let room = h - STATS_FOOTER - TAB_BAR;
            if nav.down {
                self.stat_scroll += row_h;
            }
            if nav.up {
                self.stat_scroll -= row_h;
            }
            self.stat_scroll = self.stat_scroll.clamp(0.0, (content - room).max(0.0));
            let n = focusable.len();
            if nav.right || nav.tab {
                self.focus = (self.focus + 1) % n;
            }
            if nav.left {
                self.focus = (self.focus + n - 1) % n;
            }
            if nav.back {
                self.open(Screen::Pause);
                return None;
            }
            if nav.select || clicked {
                match items[focusable[self.focus]].kind.clone() {
                    Kind::StatTab(t) => {
                        self.stat_tab = t;
                        self.stat_scroll = 0.0;
                    }
                    Kind::Open(s) => self.open(s),
                    _ => {}
                }
            }
            return None;
        }
        // a number rule's box takes the digits (IntegerRuleEntry's EditBox)
        if let Kind::Rule(r) = items[focusable[self.focus]].kind
            && let crate::rules::Value::Int(v) = self.rules.get(crate::rules::RULES[r].name).unwrap_or(crate::rules::RULES[r].default)
            && !nav.text.is_empty()
        {
            let rule = &crate::rules::RULES[r];
            let text = self.rule_text.entry(rule.name).or_insert_with(|| v.to_string());
            for &c in &nav.text {
                if c == '\u{8}' {
                    text.pop();
                } else if (c.is_ascii_digit() || c == '-') && text.len() < 10 {
                    text.push(c);
                }
            }
            if let Ok(n) = text.parse::<i32>()
                && (rule.min..=rule.max).contains(&n)
            {
                self.rules.set(rule.name, crate::rules::Value::Int(n));
            }
        }
        let n = focusable.len();
        if nav.down || nav.tab {
            self.focus = (self.focus + 1) % n;
        }
        if nav.up {
            self.focus = (self.focus + n - 1) % n;
        }
        let kind = items[focusable[self.focus]].kind.clone();
        // the rule list follows the focus
        if let Kind::Rule(_) = kind {
            let [_, y, _, rh] = items[focusable[self.focus]].rect;
            if y - 2.0 < RULES_TOP {
                self.rules_scroll -= RULES_TOP - (y - 2.0);
            } else if y + rh + 2.0 > h - RULES_FOOTER {
                self.rules_scroll += y + rh + 2.0 - (h - RULES_FOOTER);
            }
            self.rules_scroll = self.rules_scroll.max(0.0);
        }
        if let Kind::Row(i) = kind {
            // the list follows the focus: selected, and scrolled into view
            self.selected = Some(i);
            let [_, y, _, rh] = self.row_rect(i, w);
            if y < LIST_TOP {
                self.scroll -= LIST_TOP - y;
            } else if y + rh > h - LIST_BOTTOM {
                self.scroll += y + rh - (h - LIST_BOTTOM);
            }
        }
        if let Kind::Slider(s) = kind
            && (nav.left || nav.right)
        {
            let d: i32 = if nav.right { 1 } else { -1 };
            match s {
                0 => settings.render_distance = step(settings.render_distance, d),
                2 => settings.simulation = (settings.simulation as i32 + d).clamp(1, 3) as u8,
                3 => settings.particles = (settings.particles as i32 + d).clamp(0, crate::particles::OFF as i32) as u8,
                4 => settings.resolution = (settings.resolution as i32 + d).clamp(0, RESOLUTIONS.len() as i32 - 1) as u8,
                5 => settings.bobbing = d > 0,
                6 => settings.loading = (settings.loading as i32 + d).clamp(0, LOADING_MS.len() as i32 - 1) as u8,
                7 => settings.show_fps = d > 0,
                8 => settings.touch_menus = d > 0,
                9 => settings.touch_look = d > 0,
                10 => settings.mobs = (settings.mobs as i32 + d).clamp(0, 3) as u8,
                11 => settings.mob_distance = (settings.mob_distance as i32 + d).clamp(0, 2) as u8,
                12 => settings.animated = d > 0,
                13 => settings.hand = d > 0,
                14 => settings.outline = d > 0,
                15 => settings.mob_textures = (settings.mob_textures as i32 - d).clamp(0, 2) as u8,
                16 => settings.block_textures = (settings.block_textures as i32 + d).clamp(0, 1) as u8,
                17 => settings.ambient = d > 0,
                18 => settings.menu_images = (settings.menu_images as i32 - d).clamp(0, 2) as u8,
                19 => settings.smooth_lighting = d > 0,
                20 => settings.fog = d > 0,
                21 => settings.chunk_borders = d > 0,
                22 => settings.auto_jump = d > 0,
                23 => settings.toggle_sneak = d > 0,
                24 => settings.toggle_sprint = d > 0,
                25 => settings.framegen = (settings.framegen as i32 + d).clamp(0, 2) as u8,
                _ => settings.sensitivity = (settings.sensitivity as i32 + d * 10).clamp(10, 200) as u8,
            }
        }
        if nav.back {
            return match self.screen {
                Screen::Pause => Some(Action::Resume),
                Screen::Options(_) => Some(Action::Done),
                Screen::Video(in_world) | Screen::Controls(in_world) => {
                    self.open(Screen::Options(in_world));
                    None
                }
                Screen::Performance(in_world) => {
                    self.open(Screen::Video(in_world));
                    None
                }
                Screen::SelectWorld => {
                    self.open(Screen::Title);
                    None
                }
                Screen::CreateWorld | Screen::DeleteWorld => {
                    self.open(Screen::SelectWorld);
                    None
                }
                Screen::Title => None,
                // DeathScreen.shouldCloseOnEsc: false
                Screen::Dead => None,
                // ConfirmScreen.keyPressed: Escape answers no (the player respawns)
                Screen::DeathConfirm => Some(Action::Respawn),
                Screen::Info(_) => {
                    self.open(self.info_back);
                    None
                }
                Screen::EditWorld => {
                    self.open(Screen::SelectWorld);
                    None
                }
                Screen::WorldOptions => {
                    self.open(Screen::Pause);
                    None
                }
                // Escape cancels (the changes dropped)
                Screen::GameRules(false) => {
                    self.screen = Screen::CreateWorld;
                    self.focus = 0;
                    None
                }
                Screen::GameRules(true) => {
                    self.rules = self.rules_before.clone();
                    self.open(Screen::WorldOptions);
                    None
                }
                Screen::Stats | Screen::Advancements => {
                    self.open(Screen::Pause);
                    None
                }
            };
        }
        if !nav.select && !clicked {
            return None;
        }
        match kind {
            // Video Settings' and Controls' Done: back to Options
            Kind::Act(Action::Done) if matches!(self.screen, Screen::Video(_) | Screen::Controls(_)) => {
                let (Screen::Video(in_world) | Screen::Controls(in_world)) = self.screen else { unreachable!() };
                self.open(Screen::Options(in_world));
            }
            Kind::Act(Action::Done) if matches!(self.screen, Screen::Performance(_)) => {
                let Screen::Performance(in_world) = self.screen else { unreachable!() };
                self.open(Screen::Video(in_world));
            }
            Kind::StatTab(t) => {
                self.stat_tab = t;
                self.stat_scroll = 0.0;
            }
            Kind::Rule(r) => {
                let rule = &crate::rules::RULES[r];
                if let crate::rules::Value::Bool(v) = self.rules.get(rule.name).unwrap_or(rule.default) {
                    self.rules.set(rule.name, crate::rules::Value::Bool(!v));
                }
            }
            Kind::RulesDone | Kind::RulesCancel => {
                let done = kind == Kind::RulesDone;
                match self.screen {
                    Screen::GameRules(false) => {
                        if done {
                            self.create.rules = self.rules.clone();
                        }
                        // back to Create New World as it was (not `open`, which starts it afresh)
                        self.screen = Screen::CreateWorld;
                        self.focus = 0;
                    }
                    _ => {
                        if !done {
                            self.rules = self.rules_before.clone();
                        }
                        self.open(Screen::WorldOptions);
                    }
                }
            }
            Kind::Act(a) => return Some(a),
            Kind::Open(Screen::GameRules(in_world)) => {
                // the rules as they are now; edited on a copy
                if !in_world {
                    self.rules = self.create.rules.clone();
                }
                self.rules_before = self.rules.clone();
                self.rule_text.clear();
                self.rules_scroll = 0.0;
                self.screen = Screen::GameRules(in_world);
                self.focus = 0;
            }
            Kind::Open(s) => self.open(s),
            Kind::Row(i) => return self.worlds.get(i).map(|w| Action::Play(w.folder.clone())),
            Kind::Delete => {
                let keep = self.selected;
                self.screen = Screen::DeleteWorld;
                self.focus = 0;
                self.selected = keep;
            }
            Kind::Confirm => {
                if let Some(world) = self.selected.and_then(|i| self.worlds.get(i)) {
                    worlds::delete(&self.data, &world.folder);
                }
                self.open(Screen::SelectWorld);
            }
            Kind::Tab(t) => {
                self.create.tab = t;
            }
            Kind::Cycle(c) => {
                let o = &mut self.create;
                match c {
                    0 => o.mode = (o.mode + 1) % 3,
                    1 => o.difficulty = (o.difficulty + 1) % 4,
                    3 => self.difficulty = (self.difficulty + 1) % 4,
                    4 => self.commands = !self.commands,
                    5 => o.bonus_chest = !o.bonus_chest,
                    6 => o.structures = !o.structures,
                    _ => o.commands = Some(!o.commands()),
                }
            }
            Kind::Backup => {
                // EditWorldScreen.makeBackup: a copy of the save, apart from the list
                if let Some(world) = self.selected.and_then(|i| self.worlds.get(i)) {
                    let to = self.data.join("backups").join(format!("{}_{}", world.folder, worlds::now_ms() / 1000));
                    self.edit_note = match copy_dir(&worlds::saves(&self.data).join(&world.folder), &to) {
                        Ok(n) => format!("Backup made: {n} files in hzr/backups"),
                        Err(e) => format!("Backup failed: {e}"),
                    };
                }
            }
            Kind::SaveEdit => {
                // EditWorldScreen.onRename: level.dat's LevelName
                if let Some(world) = self.selected.and_then(|i| self.worlds.get(i)) {
                    let dir = worlds::saves(&self.data).join(&world.folder);
                    if let Some(mut level) = worlds::Level::load(&dir) {
                        let name = self.edit_name.trim();
                        if !name.is_empty() {
                            level.name = name.to_string();
                            let _ = level.save(&dir);
                        }
                    }
                }
                let keep = self.selected;
                self.open(Screen::SelectWorld);
                self.selected = keep;
            }
            Kind::Recreate => {
                // `CreateWorldScreen.createFromExisting`: its name, seed and settings
                if let Some(level) = self.selected.and_then(|i| self.worlds.get(i)).map(|w| w.level.clone()) {
                    self.open(Screen::CreateWorld);
                    let o = &mut self.create;
                    o.name = level.name.clone();
                    o.seed = level.seed.to_string();
                    o.mode = if level.hardcore { 1 } else if level.mode == GameMode::Creative { 2 } else { 0 };
                    o.difficulty = level.difficulty.min(3);
                    o.commands = Some(level.commands);
                    o.bonus_chest = level.bonus_chest;
                    o.structures = level.structures;
                }
            }
            Kind::Create => {
                let o = &self.create;
                let name = if o.name.trim().is_empty() { tr("selectWorld.newWorld") } else { o.name.trim().to_string() };
                return Some(Action::Create(NewWorld {
                    name,
                    seed: worlds::parse_seed(&o.seed).unwrap_or_else(worlds::random_seed),
                    mode: if o.mode == 2 { GameMode::Creative } else { GameMode::Survival },
                    hardcore: o.mode == 1,
                    difficulty: if o.mode == 1 { 3 } else { o.difficulty },
                    commands: o.commands(),
                    bonus_chest: o.bonus_chest,
                    structures: o.structures,
                    rules: o.rules.clone(),
                }));
            }
            Kind::Slider(_) | Kind::Field(_) | Kind::Inactive => {}
        }
        None
    }

    /// The screen into `batch`; the panorama or game is already drawn under it.
    pub fn draw(&mut self, gui: &Gui, batch: &mut HudBatch, settings: &Settings) {
        let atlas = &gui.atlas;
        let (w, h) = (batch.width, batch.height);
        let centered = |batch: &mut HudBatch, text: &str, y: f32, color: u32| {
            let t = Text::literal(text);
            let tw = atlas.font.width_text(&t);
            batch.text_styled(atlas, &t, ((w - tw) / 2.0).floor(), y, color, true);
        };
        match self.screen {
            Screen::Title => {
                // draw_logo: the logo's top 44 of 64 rows, the edition banner overlapping by 7
                batch.sprite_region(atlas, "gui/title/minecraft", [(w / 2.0).floor() - 128.0, 30.0, 256.0, 44.0], 256.0, 64.0);
                batch.sprite_region(
                    atlas,
                    horizon_render_core::title_edition::SPRITE,
                    [(w / 2.0).floor() - 64.0, 30.0 + 44.0 - 7.0, 128.0, 14.0],
                    128.0,
                    16.0,
                );
                if let Some(splash) = self.splash.as_deref() {
                    // Title::draw: yellow, pulsing, turned -20 degrees at (w/2 + 123, 69)
                    let tw = HudBatch::text_width(atlas, splash);
                    let start = batch.vertices.len();
                    batch.text(atlas, splash, -(tw / 2.0).floor(), -8.0, rgba(255, 255, 0, 255), true);
                    let scale = (1.8 - (self.started.elapsed().as_secs_f32() * std::f32::consts::TAU).sin().abs() * 0.1) * 100.0
                        / (tw + 32.0);
                    let (sin, cos) = (-20.0f32).to_radians().sin_cos();
                    for v in &mut batch.vertices[start..] {
                        let [x, y] = v.pos;
                        v.pos = [w / 2.0 + 123.0 + scale * (x * cos - y * sin), 69.0 + scale * (x * sin + y * cos)];
                    }
                }
                let version = format!("Horizon {} (Rust)", horizon_core::VANILLA_VERSION);
                batch.text(atlas, &version, 2.0, h - 10.0, u32::MAX, true);
                let notice = "Not affiliated with Mojang or Microsoft";
                let tw = HudBatch::text_width(atlas, notice).ceil();
                batch.text(atlas, notice, w - tw - 2.0, h - 10.0, u32::MAX, true);
            }
            Screen::Pause => {
                ui::menu_background(batch, atlas, 0.0, 0.0, w, h, true);
                centered(batch, &tr("menu.game"), 40.0, u32::MAX);
            }
            Screen::Info(n) => {
                let in_world = matches!(self.info_back, Screen::Pause | Screen::Options(true));
                ui::menu_background(batch, atlas, 0.0, 0.0, w, h, in_world);
                let (title, lines) = INFO.get(n as usize).copied().unwrap_or(("", &[]));
                centered(batch, title, 20.0, u32::MAX);
                let stats: Vec<&str> = self.stats.iter().map(String::as_str).collect();
                let lines: &[&str] = if n == 12 { &stats } else { lines };
                for (i, line) in lines.iter().enumerate() {
                    centered(batch, line, 50.0 + i as f32 * 12.0, rgba(224, 224, 224, 255));
                }
            }
            Screen::EditWorld => {
                ui::menu_background(batch, atlas, 0.0, 0.0, w, h, false);
                centered(batch, &tr("selectWorld.edit.title"), 12.0, u32::MAX);
                batch.text(atlas, &tr("selectWorld.enterName"), (w / 2.0).floor() - 100.0, 28.0, rgba(160, 160, 160, 255), true);
                if !self.edit_note.is_empty() {
                    centered(batch, &self.edit_note, 180.0, rgba(255, 255, 85, 255));
                }
            }
            Screen::Stats => self.draw_stats(gui, batch),
            Screen::Advancements => self.draw_advancements(gui, batch),
            Screen::GameRules(in_world) => {
                ui::menu_background(batch, atlas, 0.0, 0.0, w, h, in_world);
                centered(batch, &tr(if in_world { "editGamerule.title" } else { "selectWorld.gameRules" }), 12.0, u32::MAX);
                // the list's rows between header and footer (rows past them are cut off)
                let left = ((w - RULE_ROW_W) / 2.0).floor();
                let (top, bottom) = (RULES_TOP, h - RULES_FOOTER);
                ui::tiled_sized(batch, atlas, "gui/header_separator", 0.0, top - 2.0, w, 2.0, [32.0, 2.0], u32::MAX);
                ui::tiled_sized(batch, atlas, "gui/footer_separator", 0.0, bottom, w, 2.0, [32.0, 2.0], u32::MAX);
                for (i, row) in self.rule_rows().iter().enumerate() {
                    let y = top + 2.0 + RULE_ROW * i as f32 - self.rules_scroll;
                    if y < top || y + RULE_ROW > bottom {
                        continue;
                    }
                    match row {
                        RuleRow::Category(c) => {
                            let t = Text::literal(lang::get(&crate::rules::category_key(c))).with_color(horizon_render_core::text::YELLOW).bold();
                            let tw = atlas.font.width_text(&t);
                            batch.text_styled(atlas, &t, ((w - tw) / 2.0).floor(), y + 8.0, u32::MAX, true);
                        }
                        RuleRow::Rule(r) => {
                            let rule = &crate::rules::RULES[*r];
                            let name = crate::rules::label(rule);
                            // the name, cut to the room left of the widget
                            let room = RULE_ROW_W - 44.0 - 8.0;
                            let mut shown = name.clone();
                            while !shown.is_empty() && HudBatch::text_width(atlas, &shown) > room {
                                shown.pop();
                            }
                            batch.text(atlas, &shown, left, y + 8.0, u32::MAX, true);
                        }
                    }
                }
            }
            Screen::WorldOptions => {
                ui::menu_background(batch, atlas, 0.0, 0.0, w, h, true);
                centered(batch, tr("options.worldOptions.button").trim_end_matches("..."), 12.0, u32::MAX);
            }
            Screen::Dead | Screen::DeathConfirm => {
                // fillGradient(0x60500000 -> 0xA0803030), a row at a time
                for y in 0..h.ceil() as i32 {
                    let t = y as f32 / h.max(1.0);
                    let lerp = |a: f32, b: f32| (a + (b - a) * t) as u8;
                    batch.fill(atlas, 0.0, y as f32, w, 1.0, rgba(lerp(80.0, 128.0), lerp(0.0, 48.0), lerp(0.0, 48.0), lerp(96.0, 160.0)));
                }
                if self.screen == Screen::DeathConfirm {
                    centered(batch, &tr("deathScreen.quit.confirm"), 70.0, u32::MAX);
                } else {
                    // the title at double size, the cause, the score
                    let title = Text::translate(if self.hardcore { "deathScreen.title.hardcore" } else { "deathScreen.title" }, &[]);
                    let tw = atlas.font.width_text(&title);
                    ui::text_scaled(batch, atlas, &title, (w / 2.0 - tw).floor(), 60.0, 2.0, u32::MAX);
                    if !self.death_message.is_empty() {
                        centered(batch, &self.death_message, 85.0, u32::MAX);
                    }
                    let score = Text::translate("deathScreen.score.value", &[Text::colored(self.death_score.to_string(), horizon_render_core::text::YELLOW)]);
                    let sw = atlas.font.width_text(&score);
                    batch.text_styled(atlas, &score, ((w - sw) / 2.0).floor(), 100.0, u32::MAX, true);
                }
            }
            Screen::Options(in_world) => {
                ui::menu_background(batch, atlas, 0.0, 0.0, w, h, in_world);
                centered(batch, &tr("options.title"), 12.0, u32::MAX);
            }
            Screen::Video(in_world) => {
                ui::menu_background(batch, atlas, 0.0, 0.0, w, h, in_world);
                centered(batch, &tr("options.videoTitle"), 12.0, u32::MAX);
            }
            Screen::Controls(in_world) => {
                ui::menu_background(batch, atlas, 0.0, 0.0, w, h, in_world);
                centered(batch, &tr("controls.title"), 12.0, u32::MAX);
            }
            Screen::Performance(in_world) => {
                ui::menu_background(batch, atlas, 0.0, 0.0, w, h, in_world);
                centered(batch, "Performance", 12.0, u32::MAX);
                centered(batch, "Mobs: None and Block Textures apply when a world opens", h - 44.0, rgba(160, 160, 160, 255));
            }
            Screen::SelectWorld => self.draw_world_list(gui, batch),
            Screen::DeleteWorld => {
                ui::menu_background(batch, atlas, 0.0, 0.0, w, h, false);
                centered(batch, &tr("selectWorld.deleteQuestion"), 70.0, u32::MAX);
                for (i, line) in self.delete_message().iter().enumerate() {
                    centered(batch, line, 90.0 + i as f32 * 9.0, u32::MAX);
                }
            }
            Screen::CreateWorld => self.draw_create_back(gui, batch),
        }
        // the widgets
        let items = self.items(w, h);
        let focusable: Vec<usize> = (0..items.len()).filter(|&i| items[i].kind != Kind::Inactive).collect();
        let focused = focusable.get(self.focus).copied();
        for (i, it) in items.iter().enumerate() {
            let [x, y, iw, ih] = it.rect;
            let active = it.kind != Kind::Inactive;
            let hover = focused == Some(i);
            match &it.kind {
                Kind::Row(_) | Kind::Tab(_) => {}
                Kind::StatTab(_) => {}
                Kind::Rule(r) => {
                    let rule = &crate::rules::RULES[*r];
                    // off the list (scrolled away): not drawn
                    if y < RULES_TOP || y + ih > h - RULES_FOOTER {
                        continue;
                    }
                    match self.rules.get(rule.name).unwrap_or(rule.default) {
                        crate::rules::Value::Bool(on) => {
                            ui::button(batch, atlas, x, y, iw, ih, &Text::literal(on_off(on)), true, hover);
                        }
                        crate::rules::Value::Int(v) => {
                            let text = self.rule_text.get(rule.name).cloned().unwrap_or_else(|| v.to_string());
                            let valid = text.parse::<i32>().is_ok_and(|n| (rule.min..=rule.max).contains(&n));
                            let sprite = if hover { "gui/sprites/widget/text_field_highlighted" } else { "gui/sprites/widget/text_field" };
                            ui::nine_slice(batch, atlas, sprite, x, y, iw, ih, u32::MAX);
                            // IntegerRuleEntry: E0E0E0, red while not a valid number
                            let colour = if valid { 0xFFE0_E0E0 } else { 0xFF00_00FF };
                            batch.text(atlas, &text, x + 4.0, y + 6.0, colour, true);
                        }
                    }
                }
                Kind::Slider(s) => {
                    let (label, value) = match s {
                        0 => (
                            labelled(SLIDERS[0], format!("{} blocks", settings.render_distance)),
                            VIEW_STEPS.iter().position(|&v| v == settings.render_distance).unwrap_or(0) as f32 / (VIEW_STEPS.len() - 1) as f32,
                        ),
                        3 => {
                            let value = match settings.particles {
                                0 => tr("options.particles.all"),
                                1 => tr("options.particles.decreased"),
                                2 => tr("options.particles.minimal"),
                                _ => tr("options.off"),
                            };
                            (labelled("options.particles", value), f32::from(settings.particles) / f32::from(crate::particles::OFF))
                        }
                        4 => {
                            let (rw, rh) = RESOLUTIONS[settings.resolution as usize];
                            let name = ["Normal", "Low", "Lowest"][settings.resolution as usize];
                            (format!("Resolution: {name} ({rw}x{rh})"), f32::from(settings.resolution) / (RESOLUTIONS.len() - 1) as f32)
                        }
                        5 => (labelled("options.viewBobbing", tr(if settings.bobbing { "options.on" } else { "options.off" })), if settings.bobbing { 1.0 } else { 0.0 }),
                        6 => (
                            format!("Chunk Loading: {}", ["Smooth", "Balanced", "Fast"][settings.loading as usize]),
                            f32::from(settings.loading) / (LOADING_MS.len() - 1) as f32,
                        ),
                        7 => (format!("Show FPS: {}", tr(if settings.show_fps { "options.on" } else { "options.off" })), if settings.show_fps { 1.0 } else { 0.0 }),
                        8 => (format!("Touchpad Cursor: {}", on_off(settings.touch_menus)), if settings.touch_menus { 1.0 } else { 0.0 }),
                        9 => (format!("Touchpad Look: {}", on_off(settings.touch_look)), if settings.touch_look { 1.0 } else { 0.0 }),
                        10 => (format!("Mobs: {}", ["All", "Half", "Quarter", "None"][settings.mobs as usize]), f32::from(settings.mobs) / 3.0),
                        11 => (format!("Mob Distance: {}", ["Normal", "Half", "Quarter"][settings.mob_distance as usize]), f32::from(settings.mob_distance) / 2.0),
                        12 => (format!("Animated Textures: {}", on_off(settings.animated)), if settings.animated { 1.0 } else { 0.0 }),
                        13 => (format!("Hand: {}", if settings.hand { "Shown" } else { "Hidden" }), if settings.hand { 1.0 } else { 0.0 }),
                        14 => (format!("Block Outline: {}", on_off(settings.outline)), if settings.outline { 1.0 } else { 0.0 }),
                        15 => (format!("Mob Textures: {} KB", MOB_TEXTURE_KB[settings.mob_textures as usize]), 1.0 - f32::from(settings.mob_textures) / 2.0),
                        16 => (format!("Block Textures: {}", ["16x16", "8x8"][settings.block_textures as usize]), f32::from(settings.block_textures)),
                        17 => (format!("Ambient Effects: {}", on_off(settings.ambient)), if settings.ambient { 1.0 } else { 0.0 }),
                        18 => (format!("Menu Images: {} KB", MENU_IMAGE_KB[settings.menu_images as usize]), 1.0 - f32::from(settings.menu_images) / 2.0),
                        19 => (labelled("options.ao", tr(if settings.smooth_lighting { "options.on" } else { "options.off" })), if settings.smooth_lighting { 1.0 } else { 0.0 }),
                        20 => (format!("Fog: {}", on_off(settings.fog)), if settings.fog { 1.0 } else { 0.0 }),
                        21 => (format!("Chunk Borders: {}", on_off(settings.chunk_borders)), if settings.chunk_borders { 1.0 } else { 0.0 }),
                        22 => (labelled("options.autoJump", on_off(settings.auto_jump)), if settings.auto_jump { 1.0 } else { 0.0 }),
                        23 => (labelled("key.sneak", tr(if settings.toggle_sneak { "options.key.toggle" } else { "options.key.hold" })), if settings.toggle_sneak { 1.0 } else { 0.0 }),
                        25 => (format!("Frame Generation: {}", ["Off", "Normal", "Max"][settings.framegen.min(2) as usize]), f32::from(settings.framegen) / 2.0),
                        24 => (labelled("key.sprint", tr(if settings.toggle_sprint { "options.key.toggle" } else { "options.key.hold" })), if settings.toggle_sprint { 1.0 } else { 0.0 }),
                        2 => (
                            labelled("options.simulationDistance", format!("{} chunk{}", settings.simulation, if settings.simulation == 1 { "" } else { "s" })),
                            f32::from(settings.simulation - 1) / 2.0,
                        ),
                        _ => (
                            labelled(SLIDERS[1], format!("{}%", settings.sensitivity)),
                            (settings.sensitivity as f32 - 10.0) / 190.0,
                        ),
                    };
                    ui::slider(batch, atlas, x, y, iw, &Text::literal(label), value, hover, true, false);
                }
                Kind::Field(f) => {
                    let value = match *f {
                        0 => self.create.name.clone(),
                        1 => self.create.seed.clone(),
                        _ => self.edit_name.clone(),
                    };
                    let id = match *f {
                        0 => NAME,
                        1 => SEED,
                        _ => EDIT_NAME,
                    };
                    self.caret.draw(batch, atlas, (id, &value, 32), [x, y, iw, ih], hover, self.started);
                    if *f == 1 && value.is_empty() && !hover {
                        let field = ui::EditBox::new(x, y, iw, 20.0);
                        batch.text_styled(
                            atlas,
                            &Text::translate("selectWorld.seedInfo", &[]).with_color(horizon_render_core::text::DARK_GRAY),
                            field.text_x(),
                            field.text_y(),
                            u32::MAX,
                            true,
                        );
                    }
                }
                _ => {
                    ui::button(batch, atlas, x, y, iw, ih, &Text::literal(it.label.clone()), active, hover);
                    if let Some(icon) = it.icon {
                        // SpriteIconButton.CenteredIcon: a 15px icon at w/2 - 7, h/2 - 7
                        batch.sprite_scaled(atlas, &format!("gui/sprites/{icon}"), x + (iw / 2.0).floor() - 7.0, y + 3.0, 15.0, 15.0, u32::MAX);
                    }
                }
            }
        }
        if self.screen == Screen::CreateWorld {
            self.draw_create_front(gui, batch, &items, focused);
        }
    }

    /// title.rs Mode::Select: title, search box, the rows, separators.
    fn draw_world_list(&self, gui: &Gui, batch: &mut HudBatch) {
        let atlas = &gui.atlas;
        let (w, h) = (batch.width, batch.height);
        ui::menu_background(batch, atlas, 0.0, 0.0, w, h, false);
        let title = Text::translate("selectWorld.title", &[]);
        let tw = atlas.font.width_text(&title);
        batch.text_styled(atlas, &title, ((w - tw) / 2.0).floor(), 8.0, u32::MAX, true);
        let search = ui::EditBox::new((w / 2.0).floor() - 100.0, 21.0, 200.0, 20.0);
        ui::nine_slice(batch, atlas, "gui/sprites/widget/text_field", search.x, search.y, 200.0, 20.0, u32::MAX);
        batch.text_styled(
            atlas,
            &Text::translate("gui.selectWorld.search", &[]).italic().with_color(horizon_render_core::text::GRAY),
            (w / 2.0).floor() - 96.0,
            27.0,
            u32::MAX,
            true,
        );
        let (top, bottom) = (LIST_TOP, h - LIST_BOTTOM);
        ui::list_background(batch, atlas, top, bottom, false);
        let first = batch.vertices.len();
        for (i, world) in self.worlds.iter().enumerate() {
            let [rx, ry, _, _] = self.row_rect(i, w);
            let (x, y) = (rx + 2.0, ry + 2.0);
            if y + 32.0 <= top || y >= bottom {
                continue;
            }
            if self.selected == Some(i) {
                batch.fill(atlas, x - 2.0, y - 2.0, ROW_WIDTH, ROW_HEIGHT, u32::MAX);
                batch.fill(atlas, x - 1.0, y - 1.0, ROW_WIDTH - 2.0, ROW_HEIGHT - 2.0, rgba(0, 0, 0, 255));
            }
            batch.sprite_scaled(atlas, "misc/unknown_server", x, y, 32.0, 32.0, u32::MAX);
            batch.text(atlas, &world.level.name, x + 35.0, y + 1.0, u32::MAX, true);
            let line = format!("{} ({})", world.folder, date(world.level.last_played));
            batch.text(atlas, &line, x + 35.0, y + 12.0, rgba(128, 128, 128, 255), true);
            // world_info: the mode, commands, version
            let mode = if world.level.hardcore {
                Text::colored(tr("gameMode.hardcore"), 0xFF0000)
            } else {
                Text::literal(tr(match world.level.mode { GameMode::Creative => "gameMode.creative", GameMode::Spectator => "gameMode.spectator", GameMode::Survival => "gameMode.survival" }))
            };
            let commands = if world.level.commands { format!(", {}", tr("selectWorld.commands")) } else { String::new() };
            let details = mode
                .append(Text::literal(format!("{commands}, {} ", tr("selectWorld.version"))))
                .append(Text::literal(horizon_core::VANILLA_VERSION));
            batch.text_styled(atlas, &details, x + 35.0, y + 21.0, rgba(128, 128, 128, 255), true);
        }
        batch.clip_since(first, 0.0, top, w, bottom);
        ui::separators(batch, atlas, top, bottom, false);
    }

    /// draw_create's background: the tab header strip, the menu background, the tabs.
    fn draw_create_back(&self, gui: &Gui, batch: &mut HudBatch) {
        let atlas = &gui.atlas;
        let (w, h) = (batch.width, batch.height);
        ui::tiled(batch, atlas, "gui/tab_header_background", 0.0, 0.0, w, TAB_BAR, 16.0, u32::MAX);
        ui::menu_background(batch, atlas, 0.0, TAB_BAR, w, h - TAB_BAR, false);
        let (x0, tw) = tabs(w);
        let right = x0 + tw * TABS.len() as f32;
        for (x, width) in [(0.0, x0), (right, w - right)] {
            ui::tiled_sized(batch, atlas, "gui/header_separator", x, TAB_BAR - 2.0, width, 2.0, [32.0, 2.0], u32::MAX);
        }
    }

    /// draw_create's tabs, labels and footer, once the widgets are in.
    fn draw_create_front(&self, gui: &Gui, batch: &mut HudBatch, items: &[Item], focused: Option<usize>) {
        let atlas = &gui.atlas;
        let (w, h) = (batch.width, batch.height);
        let o = &self.create;
        for (i, it) in items.iter().enumerate() {
            let Kind::Tab(t) = it.kind else { continue };
            let [x, _, tw, _] = it.rect;
            let selected = o.tab == t;
            let hover = focused == Some(i);
            let label = Text::translate(TABS[t], &[]);
            let sprite = match (selected, hover) {
                (true, true) => "gui/sprites/widget/tab_selected_highlighted",
                (true, false) => "gui/sprites/widget/tab_selected",
                (false, true) => "gui/sprites/widget/tab_highlighted",
                (false, false) => "gui/sprites/widget/tab",
            };
            ui::nine_slice(batch, atlas, sprite, x, 0.0, tw, TAB_BAR, u32::MAX);
            let lw = atlas.font.width_text(&label).floor();
            if selected {
                ui::menu_background(batch, atlas, x + 2.0, 2.0, tw - 4.0, TAB_BAR - 2.0, false);
                let uw = lw.min(tw - 4.0);
                batch.fill(atlas, x + ((tw - uw) / 2.0).floor(), TAB_BAR - 2.0, uw, 1.0, u32::MAX);
            }
            let top = if selected { 0.0 } else { 3.0 };
            batch.text_styled(atlas, &label, x + (tw / 2.0).floor() - (lw / 2.0).floor(), ((top + TAB_BAR - 9.0) / 2.0).floor() + 1.0, u32::MAX, true);
        }
        let (gx, gy) = grid(w, h, o.tab);
        let label = |batch: &mut HudBatch, key: &str, x: f32, y: f32| {
            batch.text_styled(atlas, &Text::translate(key, &[]), x, y, u32::MAX, true);
        };
        match o.tab {
            0 => label(batch, "selectWorld.enterName", gx + 1.0, gy),
            1 => {
                label(batch, "selectWorld.enterSeed", gx, gy + 28.0);
                label(batch, "selectWorld.mapFeatures", gx, gy + 78.0);
                label(batch, "selectWorld.bonusItems", gx, gy + 102.0);
            }
            _ => {}
        }
        ui::tiled_sized(batch, atlas, "gui/footer_separator", 0.0, h - FOOTER - 2.0, w, 2.0, [32.0, 2.0], u32::MAX);
    }
}

/// `LevelLoadingScreen` / `GenericMessageScreen`, the calculator's way: the
/// menu background, what is happening, and how far along.
pub fn loading(gui: &Gui, batch: &mut HudBatch, what: &str, done: usize, total: usize) {
    let atlas = &gui.atlas;
    let (w, h) = (batch.width, batch.height);
    ui::menu_background(batch, atlas, 0.0, 0.0, w, h, false);
    let title = tr("connect.joining");
    let tw = HudBatch::text_width(atlas, &title);
    batch.text(atlas, &title, ((w - tw) / 2.0).floor(), (h / 2.0).floor() - 30.0, u32::MAX, true);
    let tw = HudBatch::text_width(atlas, what);
    batch.text(atlas, what, ((w - tw) / 2.0).floor(), (h / 2.0).floor() - 14.0, rgba(160, 160, 160, 255), true);
    if total > 0 {
        let (bx, by, bw) = ((w / 2.0).floor() - 100.0, (h / 2.0).floor() + 4.0, 200.0);
        batch.fill(atlas, bx - 1.0, by - 1.0, bw + 2.0, 12.0, rgba(255, 255, 255, 255));
        batch.fill(atlas, bx, by, bw, 10.0, rgba(0, 0, 0, 255));
        let filled = (bw - 2.0) * done.min(total) as f32 / total.max(1) as f32;
        batch.fill(atlas, bx + 1.0, by + 1.0, filled, 8.0, rgba(255, 255, 255, 255));
    }
}

/// `GenericMessageScreen` with one line (Saving world).
pub fn message(gui: &Gui, batch: &mut HudBatch, text: &str) {
    let atlas = &gui.atlas;
    let (w, h) = (batch.width, batch.height);
    ui::menu_background(batch, atlas, 0.0, 0.0, w, h, false);
    let tw = HudBatch::text_width(atlas, text);
    batch.text(atlas, text, ((w - tw) / 2.0).floor(), (h / 2.0).floor() - 4.0, u32::MAX, true);
}

/// The bar of [`loading`] alone, straight onto the 320x240 screen (while the
/// world is built the GUI is not in memory).
pub fn loading_bar(screen: &mut [u16], done: usize, total: usize) {
    let (bx, by, bw) = (60usize, 124usize, 200usize);
    let filled = (bw - 2) * done.min(total) / total.max(1);
    for y in by + 1..by + 9 {
        screen[y * 320 + bx + 1..y * 320 + bx + 1 + filled].fill(0xFFFF);
    }
}

/// A save folder copied (Make Backup): how many files.
fn copy_dir(from: &Path, to: &Path) -> std::io::Result<usize> {
    std::fs::create_dir_all(to)?;
    let mut n = 0;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let p = e.path();
        if p.is_dir() {
            n += copy_dir(&p, &to.join(e.file_name()))?;
        } else {
            std::fs::copy(&p, to.join(e.file_name()))?;
            n += 1;
        }
    }
    Ok(n)
}
