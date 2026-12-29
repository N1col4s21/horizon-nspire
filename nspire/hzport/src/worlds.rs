//! Saved worlds: `<data>/saves/<folder>/` holds `level.dat.tns`, NBT with
//! vanilla's keys (written with horizon-world's NBT code, uncompressed), and
//! `chunks.tns`, the generated and edited chunks (scene.rs's world file).
use horizon_world::nbt::{self, JavaString, Limits, NamedTag, Tag};
use std::path::{Path, PathBuf};

pub const LEVEL_FILE: &str = "level.dat.tns";
pub const CHUNKS_FILE: &str = "chunks.tns";
/// the area's light and meshes (scene.rs `MESHES_FILE`)
pub const MESHES_FILE: &str = crate::scene::MESHES_FILE;

/// `GameType`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum GameMode {
    #[default]
    Survival,
    Creative,
    /// a hardcore world's player after dying (`deathScreen.spectate`)
    Spectator,
}

/// A world's `level.dat`, the parts the calculator keeps.
#[derive(Clone, Debug, Default)]
pub struct Level {
    pub name: String,
    pub seed: i64,
    pub mode: GameMode,
    pub hardcore: bool,
    /// `options.difficulty`: 0 peaceful .. 3 hard
    pub difficulty: u8,
    pub commands: bool,
    /// `LastPlayed`, ms since 1970
    pub last_played: i64,
    /// the player, once saved: position, yaw, pitch, health, food, saturation, flying
    pub player: Option<PlayerData>,
    /// The world's size in chunks per side (Options' World Size when it was
    /// made; 12 for worlds older than the setting). Not vanilla's.
    pub area: i32,
    /// `WorldGenSettings.bonus_chest`: a chest of loot by the spawn, made
    /// when the player first comes into the world
    pub bonus_chest: bool,
    /// `WorldGenSettings.generate_features`: Generate Structures
    pub structures: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PlayerData {
    pub pos: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub health: f32,
    pub food: i32,
    pub saturation: f32,
    pub flying: bool,
    pub selected: i32,
    /// the hotbar: (slot, block id, count), as vanilla's Inventory list
    pub inventory: Vec<(u8, String, u8, Option<Tag>)>,
    /// `active_effects`: (id, duration, amplifier, ambient, show_particles)
    pub effects: Vec<(String, i32, i32, bool, bool)>,
    /// `XpLevel`, `XpP`, `XpTotal`
    pub xp_level: i32,
    pub xp_progress: f32,
    pub xp_total: i32,
    pub xp_seed: i32,
    /// `Dimension`: in the Nether (else the overworld)
    pub nether: bool,
    /// `PortalCooldown`: ticks before a portal takes the player again
    pub portal_cooldown: i32,
    /// just came through a portal (1: one along x, 2: along z): the exit
    /// portal is found (or built) around the position once the land there
    /// is made (not vanilla's key)
    pub arriving: u8,
    /// in the End (`Dimension` "minecraft:the_end")
    pub end: bool,
    /// `seenCredits`: the End poem shown once
    pub seen_credits: bool,
}

/// A save in the list.
pub struct WorldEntry {
    pub folder: String,
    pub level: Level,
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// horizon-client's `title::parse_seed` (`WorldOptions.parseSeed`): a number,
/// else Java's `String.hashCode`; empty = random.
pub fn parse_seed(text: &str) -> Option<i64> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    Some(t.parse::<i64>().unwrap_or_else(|_| {
        i64::from(t.encode_utf16().fold(0i32, |h, c| h.wrapping_mul(31).wrapping_add(i32::from(c))))
    }))
}

/// A random seed (`RandomSupport.generateUniqueSeed`'s job).
pub fn random_seed() -> i64 {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos() as u64);
    // splitmix64
    let mut z = n.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (z ^ (z >> 31)) as i64
}

fn s(v: &str) -> Tag {
    Tag::String(JavaString::from(v))
}

impl Level {
    fn to_nbt(&self) -> NamedTag {
        let mut data = vec![
            ("LevelName", s(&self.name)),
            ("LastPlayed", Tag::Long(self.last_played)),
            ("GameType", Tag::Int(match self.mode { GameMode::Survival => 0, GameMode::Creative => 1, GameMode::Spectator => 3 })),
            ("hardcore", Tag::Byte(self.hardcore as i8)),
            ("Difficulty", Tag::Byte(self.difficulty as i8)),
            ("allowCommands", Tag::Byte(self.commands as i8)),
            ("DataVersion", Tag::Int(horizon_world::DATA_VERSION)),
            ("Version", Tag::compound([("Name", s(horizon_core::VANILLA_VERSION))])),
            ("WorldGenSettings", Tag::compound([("seed", Tag::Long(self.seed)), ("generate_features", Tag::Byte(self.structures as i8)), ("bonus_chest", Tag::Byte(self.bonus_chest as i8))])),
            ("hzportArea", Tag::Int(self.area)),
            ("hzportStructures", Tag::Byte(self.structures as i8)),
        ];
        if let Some(p) = &self.player {
            let creative = self.mode == GameMode::Creative;
            data.push((
                "Player",
                Tag::compound([
                    ("Pos", Tag::List(p.pos.iter().map(|v| Tag::Double(v.to_bits())).collect())),
                    ("Rotation", Tag::List(vec![Tag::Float(p.yaw.to_bits()), Tag::Float(p.pitch.to_bits())])),
                    ("Health", Tag::Float(p.health.to_bits())),
                    ("foodLevel", Tag::Int(p.food)),
                    ("XpLevel", Tag::Int(p.xp_level)),
                    ("XpP", Tag::Float(p.xp_progress.to_bits())),
                    ("XpTotal", Tag::Int(p.xp_total)),
                    ("XpSeed", Tag::Int(p.xp_seed)),
                    ("Dimension", s(if p.nether { "minecraft:the_nether" } else if p.end { "minecraft:the_end" } else { "minecraft:overworld" })),
                    ("PortalCooldown", Tag::Int(p.portal_cooldown)),
                    ("seenCredits", Tag::Byte(p.seen_credits as i8)),
                    ("hzportArriving", Tag::Byte(p.arriving as i8)),
                    ("foodSaturationLevel", Tag::Float(p.saturation.to_bits())),
                    ("SelectedItemSlot", Tag::Int(p.selected)),
                    (
                        "Inventory",
                        Tag::List(
                            p.inventory
                                .iter()
                                .map(|(slot, id, count, components)| {
                                    let mut t = vec![("Slot", Tag::Byte(*slot as i8)), ("id", s(id)), ("count", Tag::Int(i32::from(*count)))];
                                    if let Some(c) = components {
                                        t.push(("components", c.clone()));
                                    }
                                    Tag::compound(t)
                                })
                                .collect(),
                        ),
                    ),
                    (
                        "active_effects",
                        Tag::List(
                            p.effects
                                .iter()
                                .map(|(id, duration, amp, ambient, particles)| {
                                    let id = if id.contains(':') { id.clone() } else { format!("minecraft:{id}") };
                                    Tag::compound([
                                        ("id", s(&id)),
                                        ("duration", Tag::Int(*duration)),
                                        ("amplifier", Tag::Byte(*amp as i8)),
                                        ("ambient", Tag::Byte(*ambient as i8)),
                                        ("show_particles", Tag::Byte(*particles as i8)),
                                    ])
                                })
                                .collect(),
                        ),
                    ),
                    (
                        "abilities",
                        Tag::compound([
                            ("flying", Tag::Byte(p.flying as i8)),
                            ("mayfly", Tag::Byte(creative as i8)),
                            ("instabuild", Tag::Byte(creative as i8)),
                            ("invulnerable", Tag::Byte(creative as i8)),
                        ]),
                    ),
                ]),
            ));
        }
        NamedTag { name: JavaString::from(""), tag: Tag::compound([("Data", Tag::compound(data))]) }
    }

    /// A Java world's level.dat (its `Data`, read as the calculator's own).
    pub fn from_java(root: &Tag) -> Option<Self> {
        Self::from_nbt(root)
    }

    fn from_nbt(root: &Tag) -> Option<Self> {
        let d = root.get("Data")?;
        let int = |t: Option<&Tag>| match t {
            Some(Tag::Byte(v)) => Some(*v as i64),
            Some(Tag::Int(v)) => Some(*v as i64),
            Some(Tag::Long(v)) => Some(*v),
            _ => None,
        };
        let float = |t: Option<&Tag>| match t {
            Some(Tag::Float(v)) => Some(f32::from_bits(*v)),
            _ => None,
        };
        let name = match d.get("LevelName") {
            Some(Tag::String(n)) => n.to_string_lossy(),
            _ => return None,
        };
        let player = d.get("Player").and_then(|p| {
            let Some(Tag::List(pos)) = p.get("Pos") else { return None };
            let Some(Tag::List(rot)) = p.get("Rotation") else { return None };
            let d = |t: &Tag| if let Tag::Double(v) = t { f64::from_bits(*v) } else { 0.0 };
            let f = |t: &Tag| if let Tag::Float(v) = t { f32::from_bits(*v) } else { 0.0 };
            Some(PlayerData {
                pos: [d(pos.first()?), d(pos.get(1)?), d(pos.get(2)?)],
                yaw: f(rot.first()?),
                pitch: f(rot.get(1)?),
                health: float(p.get("Health")).unwrap_or(20.0),
                food: int(p.get("foodLevel")).unwrap_or(20) as i32,
                xp_level: int(p.get("XpLevel")).unwrap_or(0) as i32,
                xp_progress: float(p.get("XpP")).unwrap_or(0.0),
                xp_total: int(p.get("XpTotal")).unwrap_or(0) as i32,
                xp_seed: int(p.get("XpSeed")).unwrap_or(0) as i32,
                nether: matches!(p.get("Dimension"), Some(Tag::String(d)) if d.to_string_lossy() == "minecraft:the_nether"),
                portal_cooldown: int(p.get("PortalCooldown")).unwrap_or(0) as i32,
                arriving: int(p.get("hzportArriving")).unwrap_or(0) as u8,
                end: matches!(p.get("Dimension"), Some(Tag::String(d)) if d.to_string_lossy() == "minecraft:the_end"),
                seen_credits: int(p.get("seenCredits")).unwrap_or(0) != 0,
                saturation: float(p.get("foodSaturationLevel")).unwrap_or(5.0),
                flying: p.get("abilities").and_then(|a| int(a.get("flying"))).unwrap_or(0) != 0,
                selected: int(p.get("SelectedItemSlot")).unwrap_or(0) as i32,
                inventory: match p.get("Inventory") {
                    Some(Tag::List(items)) => items
                        .iter()
                        .filter_map(|t| {
                            let Some(Tag::String(id)) = t.get("id") else { return None };
                            Some((int(t.get("Slot"))? as u8, id.to_string_lossy(), int(t.get("count")).unwrap_or(1) as u8, t.get("components").cloned()))
                        })
                        .collect(),
                    _ => Vec::new(),
                },
                effects: match p.get("active_effects") {
                    Some(Tag::List(list)) => list
                        .iter()
                        .filter_map(|t| {
                            let Some(Tag::String(id)) = t.get("id") else { return None };
                            let id = id.to_string_lossy();
                            Some((id.trim_start_matches("minecraft:").to_string(), int(t.get("duration")).unwrap_or(0) as i32, int(t.get("amplifier")).unwrap_or(0) as i32, int(t.get("ambient")).unwrap_or(0) != 0, int(t.get("show_particles")).unwrap_or(1) != 0))
                        })
                        .collect(),
                    _ => Vec::new(),
                },
            })
        });
        Some(Self {
            name,
            seed: d.get("WorldGenSettings").and_then(|w| int(w.get("seed"))).unwrap_or(0),
            mode: match int(d.get("GameType")) { Some(1) => GameMode::Creative, Some(3) => GameMode::Spectator, _ => GameMode::Survival },
            hardcore: int(d.get("hardcore")).unwrap_or(0) != 0,
            difficulty: int(d.get("Difficulty")).unwrap_or(2) as u8,
            commands: int(d.get("allowCommands")).unwrap_or(0) != 0,
            last_played: int(d.get("LastPlayed")).unwrap_or(0),
            player,
            // 0: an endless world (`scene::build_endless`)
            area: int(d.get("hzportArea")).map_or(12, |a| if a == 0 { 0 } else { a.clamp(1, 64) as i32 }),
            bonus_chest: d.get("WorldGenSettings").and_then(|w| int(w.get("bonus_chest"))).unwrap_or(0) != 0,
            // worlds from before the structures came (no `hzportStructures`)
            // keep their land as it was made: their chunks are made again
            // from the generator each time, a village would appear in them
            structures: int(d.get("hzportStructures")).unwrap_or(0) != 0,
        })
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let bytes = nbt::write_named(&self.to_nbt(), Limits::default())
            .map_err(|e| std::io::Error::other(format!("{e:?}")))?;
        std::fs::write(dir.join(LEVEL_FILE), bytes)
    }

    pub fn load(dir: &Path) -> Option<Self> {
        let bytes = std::fs::read(dir.join(LEVEL_FILE)).ok()?;
        let (named, _) = nbt::read_named(&bytes, Limits::default()).ok()?;
        Self::from_nbt(&named.tag)
    }
}

pub fn saves(data: &Path) -> PathBuf {
    data.join("saves")
}

/// The saves, most recently played first (`LevelStorageSource.loadLevelSummaries`).
pub fn list(data: &Path) -> Vec<WorldEntry> {
    let mut out: Vec<WorldEntry> = std::fs::read_dir(saves(data))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let folder = e.file_name().to_string_lossy().into_owned();
            // the multiplayer folder (a server's world, nothing to open here)
            if folder == "_multiplayer" {
                return None;
            }
            Level::load(&e.path()).map(|level| WorldEntry { folder, level })
        })
        .collect();
    out.sort_by_key(|w| std::cmp::Reverse(w.level.last_played));
    out
}

/// `FileUtil.findAvailableName`: the name made a folder name, with " (n)"
/// added while taken.
pub fn new_folder(data: &Path, name: &str) -> String {
    let mut base: String = name
        .chars()
        .map(|c| if "/\\:*?\"<>|.".contains(c) || (c as u32) < 32 { '_' } else { c })
        .collect();
    base = base.trim().to_string();
    if base.is_empty() {
        base = "World".into();
    }
    base.truncate(24);
    let root = saves(data);
    let mut folder = base.clone();
    let mut n = 1;
    while root.join(&folder).exists() {
        folder = format!("{base} ({n})");
        n += 1;
    }
    folder
}

/// Deletes a save's files and folder.
pub fn delete(data: &Path, folder: &str) {
    let dir = saves(data).join(folder);
    // with the player's changes and anything a generation left behind
    for f in [LEVEL_FILE, CHUNKS_FILE, MESHES_FILE, crate::blocks::EDITS_FILE, "terrain.tns", "decorated.tns", "chunks.new.tns", "meshes.new.tns"] {
        let _ = std::fs::remove_file(dir.join(f));
    }
    let _ = std::fs::remove_dir(&dir);
}
