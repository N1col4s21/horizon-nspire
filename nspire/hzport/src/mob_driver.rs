//! The game's side of the mobs (Horizon's game/creatures.rs and
//! game/natural_spawning.rs, ported for one local player): the list of
//! mobs, their ticks, the events they raise, spawning, and drawing.
use crate::mobs::{MobTextures, MobTypes, texture_ids};
use crate::raster::{Camera, Raster};
use horizon_core::geometry::{Aabb, Vec3};
use horizon_core::random::{LegacyRandom, RandomSource};
use horizon_motion_core::blocks::BlockFacts;
use horizon_motion_core::mesher::Vertex;
use horizon_motion_core::mobs::{
    Damage, Mob, MobData, MobEvent, MobWorld, PendingPushes, PlayerView, Seen, Species, Teams, Who,
    render,
    seen_grid::SeenGrid,
    spawn_rules::{Dimension, SpawnLevel},
    spawn_selection::{self, Category, Counted, Heightmap, NaturalLevel, SpawnCost, SpawnPlayer, SpawnRequest, SpawnState, Spawned, StructureAt, StructureSpawns},
    spawning::{self, BiomeFacts, LocalDifficulty},
};
use horizon_render_core::world::World;
use horizon_world::registry::BlockStateId;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The port's clock stands at noon (`dayTime` 6000: no day cycle).
const NOON: i64 = 6000;
/// The local player's UUID as the mobs know it.
/// The most mobs at once (the room the list is made with): spawning, eggs,
/// breeding and splits stop there (the chunks' saved mobs still load).
pub const LIMIT: usize = 48;
pub const PLAYER_UUID: [i32; 4] = [0x4E53_5049, 0x5245_0000, 0x8000_0000_u32 as i32, 1];
/// The mob loot (`entities/*` tables and what they read), JSON.
pub const MOB_LOOT: &str = "nspire-mobloot.pack";

/// Every mob the world holds, and what they need.
/// Multiplayer: another player on the server, as drawn.
#[derive(Clone, Debug)]
pub struct RemotePlayer {
    pub server_id: i32,
    pub name: String,
    pub position: Vec3,
    pub previous: Vec3,
    pub body_yaw: f32,
    pub previous_body_yaw: f32,
    pub head_yaw: f32,
    pub previous_head_yaw: f32,
    pub pitch: f32,
    pub limb_position: f32,
    pub limb_speed: f32,
    pub previous_limb_speed: f32,
    pub target: Puppet,
}

/// Multiplayer: where the server has a puppet (`Mobs::add_puppet`) and the ticks left to get there.
#[derive(Clone, Copy, Debug)]
pub struct Puppet {
    pub target: [f64; 3],
    pub yaw: f32,
    pub head: f32,
    pub pitch: f32,
    pub steps: u8,
}

pub struct Mobs {
    pub types: MobTypes,
    /// the evokers' fangs (game/fangs.rs)
    pub fangs: Vec<Fangs>,
    /// Performance's Mobs: natural spawning's caps in quarters (4: vanilla's)
    pub cap_quarters: u32,
    /// Performance's Mob Distance: the draw range's factor (1: vanilla's)
    pub draw_factor: f64,
    /// `dye_mix`: the dye two dyes craft into, by their ids (set by the game
    /// from its recipes)
    pub dye_mixes: HashMap<(u8, u8), u8>,
    /// the mobs' projectiles but arrows (snowballs, fireballs, spit, potions,
    /// shulker bullets, wither skulls, wind charges): `tick_projectiles`
    pub projectiles: Vec<horizon_motion_core::projectiles::Projectile>,
    pub data: MobData,
    pub block_tags: HashMap<String, HashSet<String>>,
    pub textures: MobTextures,
    pub list: Vec<Mob>,
    /// the mobs a tick has taken out of `list` (they count against `LIMIT`)
    ticking: usize,
    next_id: u32,
    /// the level's random as the mobs see it (`Level.random`)
    pub random: LegacyRandom,
    /// the world difficulty, 0 peaceful to 3 hard
    pub difficulty: u8,
    /// scratch: the quads of one mob, the textures they use
    pub(crate) quads: Vec<Vertex>,
    ids: Vec<u32>,
    /// mobs drawn the last frame
    pub drawn: usize,
    pub game_time: i64,
    seed: i64,
    /// natural spawning on (off in tests)
    pub spawning: bool,
    /// multiplayer: the server's entities shown as mobs, by mob id (`add_puppet`)
    pub puppets: HashMap<u32, Puppet>,
    /// multiplayer: the other players
    pub players: Vec<RemotePlayer>,
    /// for the statistics: the mobs the player killed (their ids), the damage dealt
    pub player_kills: Vec<(String, [f64; 3])>,
    pub damage_dealt: f32,
    /// game rules: `spawn_monsters`, `mob_drops`
    pub spawn_monsters: bool,
    pub mob_drops: bool,
    /// the mobs already dead (their death handled once)
    died: HashSet<u32>,
    /// the mob that last hurt the player, and when (`getLastHurtByMob`)
    player_hurt_by: Option<(Who, i64)>,
    /// the mob the player last hit, and when (`getLastHurtMob`)
    player_last_hurt: Option<(u32, i64)>,
    /// mobs the player has hurt (`lastHurtByPlayer`: their loot counts as a kill)
    player_hurt_mob: HashMap<u32, ()>,
    lid_openers: HashMap<(i32, i32, i32), i32>,
    /// each weapon's attack damage and attack speed modifiers
    weapons: HashMap<String, (f32, f32)>,
    pub(crate) loot: Option<MobLoot>,
    /// the save folder's entities (`open_store`)
    store: Option<crate::store::Store>,
    /// placed heads and skulls (heads.rs)
    pub heads: Option<crate::heads::Heads>,
    /// the packed models that are no mob's (`EXTRA_MODELS`: the fangs)
    pub models: Vec<horizon_motion_core::mobs::Part>,
    /// the armor stands (armor_stands.rs)
    pub stands: crate::armor_stands::ArmorStands,
    /// the minecarts and end crystals (carts.rs)
    pub carts: crate::carts::Carts,
    /// the mobs are the Nether's (no daylight, its spawning)
    pub nether: bool,
    /// the tools' block transformers and the items' durability
    pub uses: crate::mobs::ItemUses,
    /// the data folder
    pub root: PathBuf,
    /// particles the mobs asked for, by type (tests)
    particle_counts: std::collections::BTreeMap<String, u32>,
}

/// The mob loot (`drops::die`'s tables), read a death at a time: the shared
/// part (enchantments, item facts, tags, predicates) and the tables the
/// mob's death rolls, from `nspire-mobloot.pack`'s records; let go when no
/// mob has died for a while (held for good it took ~0.7 MiB).
pub struct MobLoot {
    root: PathBuf,
    data: Option<horizon_world::loot::LootData>,
    /// the tables `data` has
    tables: Vec<String>,
    /// ticks since `data` was last used
    idle: u32,
    sequences: horizon_motion_core::random_sequences::RandomSequences,
    /// each table's `random_sequence`
    sequence_of: HashMap<String, String>,
    seed: i64,
}
/// Ticks the loot is kept after a death (more deaths often follow: a blast).
const LOOT_KEPT: u32 = 200;
impl MobLoot {
    pub fn tick(&mut self) {
        self.idle += 1;
        if self.idle > LOOT_KEPT {
            self.data = None;
            self.tables.clear();
        }
    }
    /// The loot holding `wanted` and the tables they name (a sheep's wool
    /// colour, nested tables), read when it has not got them.
    fn read(&mut self, wanted: &[String]) {
        self.idle = 0;
        if self.data.is_some() && wanted.iter().all(|t| self.tables.contains(t)) {
            return;
        }
        self.data = None;
        let Ok((records, index)) = crate::mobs::LootRecords::open(&self.root) else { return };
        let mut names: Vec<String> = self.tables.clone();
        names.extend(wanted.iter().cloned());
        let mut tables = serde_json::Map::new();
        let mut i = 0;
        while i < names.len() {
            let name = names[i].clone();
            i += 1;
            if tables.contains_key(&name) {
                continue;
            }
            let Some(text) = index.get(&name).and_then(|&k| records.text(k).ok()) else { continue };
            // the tables this one names
            for other in index.keys() {
                if !tables.contains_key(other) && !names.contains(other) && text.contains(&format!("\"{other}\"")) {
                    names.push(other.clone());
                }
            }
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(seq) = v["random_sequence"].as_str() {
                    self.sequence_of.insert(name.clone(), seq.to_string());
                }
                tables.insert(name, v);
            }
        }
        let Some(mut shared) = records.text(0).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) else { return };
        self.tables = tables.keys().cloned().collect();
        shared["tables"] = serde_json::Value::Object(tables);
        self.data = Some(horizon_world::loot::LootData::nspire_from_subset(shared));
    }
    /// `sequence_loot`: `table` rolled with its random sequence (the level's
    /// random when it has none), the stacks split.
    pub fn roll(&mut self, table: &str, level: &mut LegacyRandom) -> Vec<(Arc<str>, u32)> {
        self.read(&[table.to_string()]);
        let Some(loot) = self.data.as_ref() else { return Vec::new() };
        let stacks = match self.sequence_of.get(table) {
            Some(seq) => {
                let r = self.sequences.get(seq, self.seed);
                loot.roll_split(table, r)
            }
            None => loot.roll_split(table, level),
        };
        stacks.into_iter().filter(|s| s.count > 0 && s.item != "minecraft:air").map(|s| (Arc::<str>::from(s.item.as_str()), s.count as u32)).collect()
    }
    /// `table` rolled as stacks with their data (a barter's enchanted book,
    /// its fire resistance potions).
    pub fn roll_stacks(&mut self, table: &str, level: &mut LegacyRandom) -> Vec<horizon_motion_core::items::ItemStack> {
        self.read(&[table.to_string()]);
        let Some(loot) = self.data.as_ref() else { return Vec::new() };
        let stacks = match self.sequence_of.get(table) {
            Some(seq) => {
                let r = self.sequences.get(seq, self.seed);
                loot.roll_split(table, r)
            }
            None => loot.roll_split(table, level),
        };
        stacks
            .into_iter()
            .filter(|s| s.count > 0 && s.item != "minecraft:air")
            .map(|s| {
                let mut st = horizon_motion_core::items::ItemStack::new(&s.item, s.count as u32);
                if let Some(p) = &s.potion {
                    st = st.with_potion(p);
                }
                for (e, l) in &s.enchantments {
                    if s.item == "minecraft:enchanted_book" {
                        st.data_mut().stored_enchantments.push((Arc::from(e.as_str()), *l as u32));
                    } else {
                        st.enchant(e, *l as u32);
                    }
                }
                st
            })
            .collect()
    }
    /// `drop_death_loot`: the mob's loot (its table, held and worn items).
    fn drop(&mut self, m: &Mob, by_player: Option<()>, held: Option<&str>, held_enchants: &[(Arc<str>, u32)], out: &mut Outcome) {
        use horizon_motion_core::mobs::drops;
        use horizon_world::loot::{LootDamage, LootEntity};
        let mut wanted: Vec<String> = drops::death_loot_table(m, true).into_iter().collect();
        if m.last_damage.is_some_and(|(d, _)| matches!(d.attacker, Some(Who::Mob(_)))) {
            wanted.push("minecraft:charged_creeper/root".into());
        }
        self.read(&wanted);
        let Some(loot) = self.data.as_ref() else { return };
        // the player with what they hold (Looting: `enchantment_level` over
        // the killer's equipment)
        let player = by_player.map(|_| {
            let mut p = LootEntity::new("minecraft:player");
            if let Some(item) = held {
                let stack = horizon_world::loot::LootStack {
                    item: item.to_string(),
                    count: 1,
                    damage: 0,
                    enchantments: held_enchants.iter().map(|(e, l)| (e.to_string(), *l as i32)).collect(),
                    potion: None,
                    map: false,
                    exploration: None,
                    ominous_amplifier: None,
                    stew_effects: Vec::new(),
                    names: Vec::new(),
                    components: Vec::new(),
                };
                p.equipment.push(("mainhand".into(), stack));
            }
            p
        });
        let damage = m.last_damage.map(|(d, _)| {
            let source = match d.attacker {
                Some(Who::Player) => player.clone(),
                _ => None,
            };
            LootDamage { kind: damage_type(d.kind).into(), direct: source.clone(), source }
        });
        let death = drops::Death { loot, damage, player, luck: 0.0, vehicle: None, mob_drops: true, world_seed: self.seed };
        let mut dying = m.clone();
        let (items, _) = drops::die(&mut dying, &death, &mut self.sequences);
        let at = [m.position.x, m.position.y + 0.5, m.position.z];
        for d in items {
            match d {
                drops::Drop::Item(s) if s.count > 0 && s.item != "minecraft:air" => out.items.push((s.item.as_str().into(), s.count as u32, at)),
                drops::Drop::Stack(s) if s.count > 0 => out.items.push((s.item.clone(), s.count, at)),
                // LivingEntity.dropExperience: a kill the player made
                drops::Drop::Orb(value) => out.orbs.push(([m.position.x, m.position.y, m.position.z], value as u32)),
                _ => {}
            }
        }
    }
}

/// `damage_type` (game/creatures.rs): a damage kind's type id.
pub fn damage_type(kind: horizon_motion_core::mobs::DamageKind) -> &'static str {
    use horizon_motion_core::mobs::DamageKind as K;
    match kind {
        K::PlayerAttack => "minecraft:player_attack",
        K::MaceSmash => "minecraft:mace_smash",
        K::Arrow => "minecraft:arrow",
        K::Fall => "minecraft:fall",
        _ => "minecraft:generic",
    }
}

impl Mobs {
    /// The mob tables from `root`; with the block `registry`, placed heads
    /// are drawn too.
    pub fn load(root: &Path, seed: i64, registry: Option<&horizon_world::registry::BlockRegistry>) -> Result<Self, crate::scene::Error> {
        let (types, data, block_tags, weapons, mut head_models, uses) = MobTypes::open(root)?;
        let models = head_models.split_off(crate::heads::MODELS.len().min(head_models.len()));
        let mut heads = registry.map(|r| crate::heads::Heads::new(head_models, r));
        if let Some(h) = heads.as_mut() {
            h.book = models.get(crate::mobs::BOOK_MODEL).cloned();
            h.be_models = models.iter().skip(crate::mobs::BLOCK_ENTITY_MODEL).cloned().collect();
        }
        let textures = MobTextures::open(root)?;
        Ok(Self {
            game_time: 0,
            seed,
            spawning: true,
            puppets: HashMap::new(),
            players: Vec::new(),
            spawn_monsters: true,
            mob_drops: true,
            player_kills: Vec::new(),
            damage_dealt: 0.0,
            died: HashSet::new(),
            player_hurt_by: None,
            player_last_hurt: None,
            player_hurt_mob: HashMap::new(),
            lid_openers: HashMap::new(),
            weapons,
            projectiles: Vec::new(),
            fangs: Vec::new(),
            stands: crate::armor_stands::ArmorStands::new(models.iter().skip(crate::mobs::ARMOR_STAND_MODEL).take(5).chain(models.get(crate::mobs::PLAYER_MODEL + 5)).cloned().collect()),
            carts: crate::carts::Carts::new(models.iter().skip(crate::mobs::CART_MODEL).take(2).cloned().collect(), seed),
            nether: false,
            cap_quarters: 4,
            draw_factor: 1.0,
            dye_mixes: HashMap::new(),
            models,
            loot: Some(MobLoot { root: root.to_path_buf(), data: None, tables: Vec::new(), idle: 0, sequences: Default::default(), sequence_of: HashMap::new(), seed }),
            store: None,
            heads,
            uses,
            root: root.to_path_buf(),
            particle_counts: Default::default(),
            types,
            data,
            block_tags,
            textures,
            // the list's room reserved once while the heap is whole: grown
            // later it needs the old block and one twice its size together
            // (a 16 to 32 growth asked for 136 KB at 17.9 MiB in use)
            list: Vec::with_capacity(LIMIT),
            ticking: 0,
            next_id: 0,
            random: LegacyRandom::new(seed ^ 0x6D0B_5EED),
            difficulty: 2,
            quads: Vec::new(),
            ids: Vec::new(),
            drawn: 0,
        })
    }

    /// `ServerLevel.getCurrentDifficultyAt` (no day cycle here: noon of the
    /// first day, the moon full).
    pub fn local_difficulty(&self) -> LocalDifficulty {
        LocalDifficulty::new(self.difficulty, 6000, 0, spawning::MOON_BRIGHTNESS[0])
    }

    /// `biome_facts` (game/creatures.rs): what finalizeSpawn reads of the biome.
    pub fn biome_facts(&self, world: &World, biomes: &horizon_motion_core::biome::Biomes, x: i32, y: i32, z: i32) -> BiomeFacts {
        use horizon_motion_core::mobs::farm::Climate;
        let Some(chunk) = world.chunks.get(&(x >> 4, z >> 4)) else {
            return BiomeFacts::default();
        };
        let b = biomes.get(chunk.biome(x, y, z));
        let has = |t: &str| self.data.biome_has(t, &b.name);
        let climate = if has("minecraft:spawns_warm_variant_farm_animals") {
            Climate::Warm
        } else if has("minecraft:spawns_cold_variant_farm_animals") {
            Climate::Cold
        } else {
            Climate::Temperate
        };
        BiomeFacts {
            coral_nautilus: has("minecraft:spawns_coral_variant_zombie_nautilus"),
            climate,
            temperature: b.temperature,
            snowy: has("minecraft:spawns_snow_foxes") || b.name.contains("snow") || b.name.contains("frozen"),
            snow_fox: has("minecraft:spawns_snow_foxes"),
            swamp: b.name.contains("swamp"),
            ocean: has("minecraft:is_ocean"),
            mushroom: b.name == "minecraft:mushroom_fields",
            desert: b.name == "minecraft:desert",
            jungle: has("minecraft:is_jungle"),
            wolf: horizon_motion_core::mobs::tame::wolf_variant_for(&b.name, &has),
            full_moon: true,
            frog: if has("minecraft:spawns_warm_variant_frogs") {
                1
            } else if has("minecraft:spawns_cold_variant_frogs") {
                2
            } else {
                0
            },
        }
    }

    /// `spawn_mob_for` (game/creatures.rs): a mob of `kind` at `at`,
    /// finalized like a natural spawn (`facts` of its biome), or None for
    /// a type the pack has not got.
    pub fn spawn(&mut self, kind: &str, at: [f64; 3], persistent: bool, facts: &BiomeFacts) -> Option<u32> {
        if self.full() {
            return None;
        }
        let kind = if kind.contains(':') { kind.to_owned() } else { format!("minecraft:{kind}") };
        let t = self.types.get(&kind)?;
        self.next_id += 1;
        let yaw = self.random.next_float() * 360.0;
        let mut mob = Mob::new(self.next_id, t, Vec3::new(at[0], at[1], at[2]), yaw);
        mob.persistent = persistent;
        let difficulty = self.local_difficulty();
        spawning::finalize(&mut mob, facts, &difficulty);
        let reason = if persistent {
            horizon_motion_core::mobs::raider::Reason::Other
        } else {
            horizon_motion_core::mobs::raider::Reason::Natural
        };
        horizon_motion_core::mobs::raider::finalize(&mut mob, reason);
        // MobGear: the halloween pumpkin (after the spawn gear)
        let halloween = horizon_motion_core::mobs::finalize::is_halloween();
        let mut random = mob.random.clone();
        horizon_motion_core::mobs::finalize::halloween_head(&mut mob, &mut random, halloween);
        mob.random = random;
        let id = mob.id;
        self.list.push(mob);
        Some(id)
    }

    /// Multiplayer: an entity of the server's as a mob without AI, moved
    /// where the server says (`puppet_move`); its id, None for a kind the
    /// pack has not got (items, players: drawn elsewhere).
    pub fn add_puppet(&mut self, kind: &str, at: [f64; 3], yaw: f32, head: f32) -> Option<u32> {
        let t = self.types.get(kind)?;
        self.next_id += 1;
        let mut mob = Mob::new(self.next_id, t, Vec3::new(at[0], at[1], at[2]), yaw);
        mob.no_ai = true;
        mob.persistent = true;
        mob.body_yaw = yaw;
        mob.previous_body_yaw = yaw;
        mob.head_yaw = head;
        mob.previous_head_yaw = head;
        let id = mob.id;
        self.list.push(mob);
        self.puppets.insert(id, Puppet { target: at, yaw, head, pitch: 0.0, steps: 0 });
        Some(id)
    }
    /// Where the server has the entity now: reached over 3 ticks, as
    /// vanilla's client interpolates (`InterpolationHandler`).
    pub fn puppet_move(&mut self, id: u32, at: [f64; 3], yaw: f32, pitch: f32, head: f32) {
        if let Some(p) = self.puppets.get_mut(&id) {
            *p = Puppet { target: at, yaw, head, pitch, steps: 3 };
        }
    }
    pub fn puppet_remove(&mut self, id: u32) {
        self.puppets.remove(&id);
        self.list.retain(|m| m.id != id);
    }
    /// Multiplayer: another player, drawn with the player's model.
    pub fn add_player(&mut self, server_id: i32, name: &str, at: [f64; 3], yaw: f32, head: f32) {
        let v = Vec3::new(at[0], at[1], at[2]);
        self.players.retain(|p| p.server_id != server_id);
        self.players.push(RemotePlayer { server_id, name: name.to_owned(), position: v, previous: v, body_yaw: yaw, previous_body_yaw: yaw, head_yaw: head, previous_head_yaw: head, pitch: 0.0, limb_position: 0.0, limb_speed: 0.0, previous_limb_speed: 0.0, target: Puppet { target: at, yaw, head, pitch: 0.0, steps: 0 } });
    }
    /// Multiplayer: where the server has a player or a puppet now (by the server's id or the mob id).
    pub fn player_move(&mut self, server_id: i32, at: [f64; 3], yaw: f32, pitch: f32, head: f32) -> bool {
        match self.players.iter_mut().find(|p| p.server_id == server_id) {
            Some(p) => {
                p.target = Puppet { target: at, yaw, head, pitch, steps: 3 };
                true
            }
            None => false,
        }
    }
    pub fn player_remove(&mut self, server_id: i32) -> bool {
        let n = self.players.len();
        self.players.retain(|p| p.server_id != server_id);
        n != self.players.len()
    }

    /// The other players into `r`: `PlayerRenderer`'s model and skin
    /// (Steve), `HumanoidModel.setupAnim`'s walk and head.
    pub fn draw_players(&mut self, r: &mut Raster, cam: &Camera, world: &World, partial: f32) {
        use horizon_motion_core::mobs::{anim::Poses, render};
        if self.players.is_empty() {
            return;
        }
        let Some(model) = self.models.get(crate::mobs::PLAYER_MODEL).cloned() else { return };
        let Some(skin) = self.textures.rect("entity/player/wide/steve") else { return };
        let camera = glam::DVec3::new(f64::from(cam.x) / 256.0, f64::from(cam.y) / 256.0, f64::from(cam.z) / 256.0);
        self.quads.clear();
        let pf = f64::from(partial);
        for p in &self.players {
            let at = glam::DVec3::new(p.previous.x + (p.position.x - p.previous.x) * pf, p.previous.y + (p.position.y - p.previous.y) * pf, p.previous.z + (p.position.z - p.previous.z) * pf);
            if (at - camera).length_squared() > f64::from(r.view) * f64::from(r.view) || !r.sphere_in_view(cam, [at.x, at.y + 0.9, at.z], 1.6) {
                continue;
            }
            let lerp_angle = |a: f32, b: f32| a + ((b - a + 540.0).rem_euclid(360.0) - 180.0) * partial;
            let body = lerp_angle(p.previous_body_yaw, p.body_yaw);
            let head = lerp_angle(p.previous_head_yaw, p.head_yaw);
            let limb_speed = (p.previous_limb_speed + (p.limb_speed - p.previous_limb_speed) * partial).min(1.0);
            let limb = p.limb_position - p.limb_speed * (1.0 - partial);
            let light = world.light(at.x.floor() as i32, (at.y + 1.62).floor() as i32, at.z.floor() as i32);
            let packed = (u32::from(light >> 4) * 16) | ((u32::from(light & 15) * 16) << 8);
            let base = glam::Mat4::from_translation((at - camera).as_vec3())
                * glam::Mat4::from_rotation_y((180.0 - body).to_radians())
                * glam::Mat4::from_scale(glam::Vec3::new(-1.0, -1.0, 1.0))
                * glam::Mat4::from_scale(glam::Vec3::splat(0.9375))
                * glam::Mat4::from_translation(glam::Vec3::new(0.0, -1.501, 0.0));
            let mut poses = Poses::new(&model);
            let pi = std::f32::consts::PI;
            let swing = |name: &str, poses: &mut Poses, amount: f32, phase: f32| {
                if poses.has(name) {
                    poses.get(name)[3] = (limb * 0.6662 + phase).cos() * amount * limb_speed;
                }
            };
            swing("right_arm", &mut poses, 1.0, pi);
            swing("left_arm", &mut poses, 1.0, 0.0);
            swing("right_leg", &mut poses, 1.4, 0.0);
            swing("left_leg", &mut poses, 1.4, pi);
            for name in ["head", "hat"] {
                if poses.has(name) {
                    let h = poses.get(name);
                    h[3] = p.pitch.to_radians();
                    h[4] = (head - body).to_radians();
                }
            }
            render::draw(&model, base, &poses, skin, 0xFFFF_FFFF, packed, 0, &mut self.quads);
        }
        if self.quads.is_empty() {
            return;
        }
        self.ids.clear();
        texture_ids(&self.quads, &mut self.ids);
        self.textures.load(&self.ids);
        r.mob_quads(cam, &self.quads, &self.textures, false);
    }

    /// A tick of every puppet: a step to its target, the walk animation
    /// from how far it went (`WalkAnimationState.update`).
    pub fn puppet_tick(&mut self) {
        self.game_time += 1;
        for p in &mut self.players {
            p.previous = p.position;
            p.previous_body_yaw = p.body_yaw;
            p.previous_head_yaw = p.head_yaw;
            p.previous_limb_speed = p.limb_speed;
            let t = &mut p.target;
            if t.steps > 0 {
                let k = 1.0 / f64::from(t.steps);
                let turn = |from: f32, to: f32| from + ((to - from + 540.0).rem_euclid(360.0) - 180.0) * k as f32;
                p.position = Vec3::new(p.position.x + (t.target[0] - p.position.x) * k, p.position.y + (t.target[1] - p.position.y) * k, p.position.z + (t.target[2] - p.position.z) * k);
                p.head_yaw = turn(p.head_yaw, t.head);
                // the body follows the head when walking, keeps within 50 degrees of it
                p.body_yaw = turn(p.body_yaw, t.yaw);
                p.pitch += (t.pitch - p.pitch) * k as f32;
                t.steps -= 1;
            }
            let diff = (p.head_yaw - p.body_yaw + 540.0).rem_euclid(360.0) - 180.0;
            if diff.abs() > 50.0 {
                p.body_yaw = p.head_yaw - 50.0 * diff.signum();
            }
            let (dx, dz) = (p.position.x - p.previous.x, p.position.z - p.previous.z);
            let speed = ((dx * dx + dz * dz).sqrt() as f32 * 4.0).min(1.0);
            p.limb_speed += (speed - p.limb_speed) * 0.4;
            p.limb_position += p.limb_speed;
        }
        for m in &mut self.list {
            let Some(p) = self.puppets.get_mut(&m.id) else { continue };
            m.previous = m.position;
            m.previous_yaw = m.yaw;
            m.previous_body_yaw = m.body_yaw;
            m.previous_head_yaw = m.head_yaw;
            m.previous_head_pitch = m.head_pitch;
            m.previous_limb_speed = m.limb_speed;
            if p.steps > 0 {
                let k = 1.0 / f64::from(p.steps);
                let turn = |from: f32, to: f32| from + ((to - from + 540.0).rem_euclid(360.0) - 180.0) * k as f32;
                m.position = Vec3::new(m.position.x + (p.target[0] - m.position.x) * k, m.position.y + (p.target[1] - m.position.y) * k, m.position.z + (p.target[2] - m.position.z) * k);
                m.yaw = turn(m.yaw, p.yaw);
                m.body_yaw = m.yaw;
                m.head_yaw = turn(m.head_yaw, p.head);
                m.head_pitch += (p.pitch - m.head_pitch) * k as f32;
                p.steps -= 1;
            }
            let (dx, dz) = (m.position.x - m.previous.x, m.position.z - m.previous.z);
            let speed = ((dx * dx + dz * dz).sqrt() as f32 * 4.0).min(1.0);
            m.limb_speed += (speed - m.limb_speed) * 0.4;
            m.limb_position += m.limb_speed;
            m.age += 1;
        }
    }

    /// Every mob in view into `r` (`mob_geometry`, game/creatures.rs): the
    /// model posed `partial` of a tick on, lit by the light at its eyes.
    pub fn draw(&mut self, r: &mut Raster, cam: &Camera, world: &World, partial: f32, translucent_pass: bool) {
        self.draw_with(r, cam, world, partial, translucent_pass, None);
    }
    /// `draw` (both passes) with one light for every mob (tests).
    pub fn draw_lit(&mut self, r: &mut Raster, cam: &Camera, world: &World, partial: f32, light: u32) {
        self.draw_with(r, cam, world, partial, false, Some(light));
        self.draw_with(r, cam, world, partial, true, Some(light));
    }
    fn draw_with(&mut self, r: &mut Raster, cam: &Camera, world: &World, partial: f32, translucent_pass: bool, fixed: Option<u32>) {
        let camera = glam::DVec3::new(f64::from(cam.x) / 256.0, f64::from(cam.y) / 256.0, f64::from(cam.z) / 256.0);
        let view = f64::from(r.view);
        if !translucent_pass {
            self.drawn = 0;
            self.textures.begin_frame();
        }
        for m in &self.list {
            if m.invisible || m.removed {
                continue;
            }
            let d = glam::DVec3::new(m.position.x, m.position.y, m.position.z) - camera;
            // Entity.shouldRenderAtSqrDistance: 64 times the box's mean edge
            // (and here no further than the world is drawn)
            let (w, h, _) = m.dims();
            let range = ((w + h + w) / 3.0 * 64.0).min(view) * self.draw_factor;
            if d.length_squared() >= range * range {
                continue;
            }
            // EntityRenderer.shouldRender: the box (grown by 0.5) in the view
            // (here its bounding sphere against the frustum's sides, as the
            // world's sections are tested)
            if !r.sphere_in_view(cam, [m.position.x, m.position.y + h * 0.5, m.position.z], (w.max(h) * 0.5 + 0.5) * 1.75) {
                continue;
            }
            let light = world.light(m.position.x.floor() as i32, (m.position.y + m.eye_height()).floor() as i32, m.position.z.floor() as i32);
            let mut packed = fixed.unwrap_or((u32::from(light >> 4) * 16) | ((u32::from(light & 15) * 16) << 8));
            // EntityRenderer.getBlockLightLevel: burning mobs and the
            // allay, blaze, magma cube, vex and wither are lit 15 by blocks
            if m.fire_ticks > 0 || matches!(m.species(), Species::Allay | Species::Blaze | Species::MagmaCube | Species::Vex | Species::Wither) {
                packed = (packed & 0xFF) | ((15 * 16) << 8);
            }
            if m.species() == Species::GlowSquid {
                let lit = (packed >> 12) & 15;
                let block = horizon_motion_core::mobs::aquatic::glow_squid_block_light(m, lit);
                packed = (packed & 0xFF) | ((block * 16) << 8);
            }
            self.quads.clear();
            let trace = std::env::var_os("HZ_TRACE").is_some();
            let t0 = std::time::Instant::now();
            let tex = &self.textures;
            render::render_with(m, partial, camera, &|name: &str| tex.rect(name), packed, &self.data, &[], &mut self.quads);
            if self.quads.is_empty() {
                continue;
            }
            let t1 = std::time::Instant::now();
            self.ids.clear();
            texture_ids(&self.quads, &mut self.ids);
            self.textures.load(&self.ids);
            let t2 = std::time::Instant::now();
            let tex = &self.textures;
            r.mob_quads(cam, &self.quads, tex, translucent_pass);
            if trace {
                eprintln!("  {}: render {} us, textures {} us, raster {} us, {} quads", m.kind.id, (t1 - t0).as_micros(), (t2 - t1).as_micros(), t2.elapsed().as_micros(), self.quads.len() / 4);
            }
            if !translucent_pass {
                self.drawn += 1;
            }
        }
        // the evokers' fangs (`EvokerFangsRenderer`: the jaws snapping up and closing)
        if !translucent_pass && !self.fangs.is_empty() && let Some(model) = self.models.get(crate::mobs::FANGS_MODEL) {
            use horizon_motion_core::mobs::anim::Poses;
            let Some(uv) = self.textures.rect("entity/illager/evoker_fangs") else { return };
            self.quads.clear();
            for f in &self.fangs {
                if !f.started {
                    continue;
                }
                let i = f.life - 2;
                let bite = if i <= 0 { 1.0 } else { 1.0 - (i as f32 - partial) / 20.0 };
                if bite == 0.0 {
                    continue;
                }
                let mut poses = Poses::new(model);
                let amount = (bite * 2.0).min(1.0);
                let amount = 1.0 - amount * amount * amount;
                let pi = std::f32::consts::PI;
                poses.zrot("upper_jaw", pi - amount * 0.35 * pi);
                poses.zrot("lower_jaw", pi + amount * 0.35 * pi);
                poses.get("base")[1] -= (bite + (bite * 2.7).sin()) * 7.2;
                let pre = if bite > 0.9 { (1.0 - bite) / 0.1 } else { 1.0 };
                let root = poses.get("root");
                root[1] = 24.0 - 20.0 * pre;
                root[6] = pre;
                root[7] = pre;
                root[8] = pre;
                let light = world.light(f.pos[0].floor() as i32, f.pos[1].floor() as i32, f.pos[2].floor() as i32);
                let packed = fixed.unwrap_or((u32::from(light >> 4) * 16) | ((u32::from(light & 15) * 16) << 8));
                let base = glam::Mat4::from_translation((glam::DVec3::from_array(f.pos) - camera).as_vec3())
                    * glam::Mat4::from_rotation_y((90.0 - f.yaw).to_radians())
                    * glam::Mat4::from_scale(glam::Vec3::new(-1.0, -1.0, 1.0))
                    * glam::Mat4::from_translation(glam::Vec3::new(0.0, -1.501, 0.0));
                render::draw(model, base, &poses, uv, 0xFFFF_FFFF, packed, 0, &mut self.quads);
            }
            if !self.quads.is_empty() {
                self.ids.clear();
                texture_ids(&self.quads, &mut self.ids);
                self.textures.load(&self.ids);
                r.mob_quads(cam, &self.quads, &self.textures, false);
            }
        }
        // the projectiles drawn as models
        if !translucent_pass && !self.projectiles.is_empty() {
            self.draw_projectiles(r, cam, world, partial);
        }
        // the armor stands
        if !translucent_pass {
            self.stands.draw(r, cam, world, &mut self.textures, &mut self.quads, partial);
        }
        // placed heads and skulls, with the mobs' textures
        if !translucent_pass && let Some(h) = self.heads.as_ref() {
            h.draw(r, cam, world, &mut self.textures, &mut self.quads, partial);
        }
    }
}

/// A block a mob wears or carries: the block (a name, or a state), its
/// model's matrix (to the world less the camera), the light at the mob and
/// whether it takes the hurt tint.
pub struct WornBlock {
    pub block: Result<&'static str, u32>,
    pub t: glam::Mat4,
    pub light: u8,
    pub hurt: bool,
}

impl Mobs {
    /// game/mob_blocks.rs `mob_block_geometry`'s blocks: `SnowGolemHeadLayer`
    /// (the carved pumpkin until sheared), `MushroomCowMushroomLayer`,
    /// `CarriedBlockLayer` (an enderman's block) and `IronGolemFlowerLayer`
    /// (the poppy it offers), at Horizon's transforms.
    pub fn worn_blocks(&self, cam: &Camera, world: &World, partial: f32, view: f64) -> Vec<WornBlock> {
        use glam::{Mat4, Vec3};
        let camera = glam::DVec3::new(f64::from(cam.x) / 256.0, f64::from(cam.y) / 256.0, f64::from(cam.z) / 256.0);
        let mut out = Vec::new();
        for m in &self.list {
            if m.invisible || m.removed || horizon_motion_core::mobs::trader::is_invisible(m) {
                continue;
            }
            let species = m.species();
            let worn = match species {
                Species::SnowGolem => !m.extra.sheared,
                Species::Mooshroom => !m.is_baby(),
                Species::Enderman => m.extra.carried.is_some(),
                Species::IronGolem => m.extra.counter > 0,
                _ => false,
            };
            if !worn || (glam::DVec3::new(m.position.x, m.position.y, m.position.z) - camera).length_squared() >= view * view {
                continue;
            }
            let light = world.light(m.position.x.floor() as i32, (m.position.y + m.eye_height()).floor() as i32, m.position.z.floor() as i32);
            let hurt = m.hurt_time > 0 || m.death_time > 0;
            let unit = Mat4::from_translation(Vec3::splat(-0.5));
            let flip = Mat4::from_scale(Vec3::new(-1.0, -1.0, 1.0));
            let at = |x: f32, y: f32, z: f32| Mat4::from_translation(Vec3::new(x, y, z));
            let spin = |degrees: f32| Mat4::from_rotation_y(degrees.to_radians());
            match species {
                Species::SnowGolem => {
                    let Some(head) = render::part_transform(m, partial, camera, &self.data, "head") else { continue };
                    let t = head * at(0.0, -0.34375, 0.0) * spin(180.0) * Mat4::from_scale(Vec3::new(0.625, -0.625, -0.625)) * unit;
                    out.push(WornBlock { block: Ok("minecraft:carved_pumpkin"), t, light, hurt });
                }
                Species::Mooshroom => {
                    let block = if m.extra.variant == 1 { "minecraft:brown_mushroom" } else { "minecraft:red_mushroom" };
                    let Some(head) = render::part_transform(m, partial, camera, &self.data, "head") else { continue };
                    let base = render::base_transform(m, partial, camera);
                    for t in [
                        base * at(0.2, -0.35, 0.5) * spin(-48.0) * flip * unit,
                        base * at(0.2, -0.35, 0.5) * spin(42.0) * at(0.1, 0.0, -0.6) * spin(-48.0) * flip * unit,
                        head * at(0.0, -0.7, -0.2) * spin(-78.0) * flip * unit,
                    ] {
                        out.push(WornBlock { block: Ok(block), t, light, hurt });
                    }
                }
                Species::Enderman => {
                    // CarriedBlockLayer: never the hurt tint
                    let base = render::base_transform(m, partial, camera);
                    let t = base
                        * at(0.0, 0.6875, -0.75)
                        * Mat4::from_rotation_x(20.0f32.to_radians())
                        * spin(45.0)
                        * at(0.25, 0.1875, 0.25)
                        * Mat4::from_scale(Vec3::new(-0.5, -0.5, 0.5))
                        * spin(90.0);
                    if let Some(state) = m.extra.carried {
                        out.push(WornBlock { block: Err(state.0), t, light, hurt: false });
                    }
                }
                _ => {
                    // IronGolemFlowerLayer: NO_OVERLAY
                    let Some(arm) = render::part_transform(m, partial, camera, &self.data, "right_arm") else { continue };
                    let t = arm * at(-1.1875, 1.0625, -0.9375) * Mat4::from_translation(Vec3::splat(0.5)) * Mat4::from_scale(Vec3::splat(0.5)) * Mat4::from_rotation_x((-90.0f32).to_radians()) * unit;
                    out.push(WornBlock { block: Ok("minecraft:poppy"), t, light, hurt: false });
                }
            }
        }
        out
    }
}

/// game/wind.rs `wind_knockback`'s push of one body: None past the diameter.
#[allow(clippy::too_many_arguments)]
pub fn wind_push(centre: [f64; 3], diameter: f64, multiplier: f32, feet: [f64; 3], eye: [f64; 3], lo: [f64; 3], hi: [f64; 3], occludes: &dyn Fn([i32; 3]) -> bool) -> Option<[f64; 3]> {
    let dist = ((feet[0] - centre[0]).powi(2) + (feet[1] - centre[1]).powi(2) + (feet[2] - centre[2]).powi(2)).sqrt() / diameter;
    if dist > 1.0 {
        return None;
    }
    let exposure = f64::from(crate::tnt::seen_percent(centre, lo, hi, occludes));
    let power = (1.0 - dist) * exposure * f64::from(multiplier);
    let d = [eye[0] - centre[0], eye[1] - centre[1], eye[2] - centre[2]];
    let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let dir = if l < 1.0e-5 { [0.0; 3] } else { [d[0] / l, d[1] / l, d[2] / l] };
    Some([dir[0] * power, dir[1] * power, dir[2] * power])
}

/// game/fangs.rs `Fangs` (`EvokerFangs`): rising out of the floor after a
/// delay, biting what stands on them for 6, sinking back after 22 ticks.
#[derive(Clone, Debug)]
pub struct Fangs {
    pub pos: [f64; 3],
    pub yaw: f32,
    warmup: i32,
    pub life: i32,
    owner: u32,
    pub started: bool,
}

/// game/creatures.rs `ProjWorld`: what a projectile flies through.
struct ProjWorld<'a, 'w> {
    w: &'a MobWorld<'w>,
    targets: Vec<(Who, Aabb)>,
}
impl horizon_motion_core::projectiles::ProjectileWorld for ProjWorld<'_, '_> {
    fn clip(&self, from: Vec3, to: Vec3) -> Option<(Vec3, [i32; 3], [i32; 3])> {
        let mut scene = horizon_render_core::collisions::SceneCollisions { world: self.w.world, binding: self.w.collision, subject: None };
        let r = horizon_core::geometry::traverse_blocks(from, to, 256, |p: horizon_core::position::BlockPos| {
            let state = self.w.world.block(p.x, p.y, p.z);
            if self.w.facts.is_air(state) {
                return None;
            }
            let shape = self.w.collision.collision_shape(&mut scene, state, [p.x, p.y, p.z]).ok()?;
            shape.clip(from, to, p)
        });
        let hit = r.ok().flatten()?;
        Some((hit.location, [hit.block.x, hit.block.y, hit.block.z], hit.direction.normal()))
    }
    /// Entity.updateFluidInteraction over the projectile's box
    fn in_water(&self, bounds: Aabb) -> bool {
        self.w.fluids(bounds, bounds.max_position().y).in_water
    }
    fn targets(&self) -> &[(Who, Aabb)] {
        &self.targets
    }
    fn empty(&self, p: [i32; 3]) -> bool {
        self.w.facts.is_air(self.w.world.block(p[0], p[1], p[2]))
    }
    fn solid(&self, p: [i32; 3]) -> bool {
        self.w.facts.get(self.w.world.block(p[0], p[1], p[2])).full_collision
    }
}

/// What a mob tick needs of the game around it.
pub struct Env<'a> {
    pub player: &'a mut crate::player::Player,
    /// the block facts the entities read (drops.rs `make`'s table)
    pub facts: &'a horizon_motion_core::blocks::BlockFacts,
    pub biomes: &'a horizon_motion_core::biome::Biomes,
    pub creative: bool,
    /// the item in the player's hand, and their head slot
    pub held: Option<Arc<str>>,
    /// its enchantments
    pub held_enchants: Vec<(Arc<str>, u32)>,
    /// in the Nether
    pub nether: bool,
    /// the player wears gold (`PiglinAi.isWearingSafeArmor`)
    pub gold_armor: bool,
    /// the player's active effects, without namespace
    pub effects: Vec<&'static str>,
    /// the simulation distance in chunks (entities tick within it)
    pub simulation: i32,
}

/// What the mobs did that the rest of the game carries out: blocks set and
/// broken, explosions, projectiles shot, items dropped, effects on the
/// player, particles.
#[derive(Default)]
pub struct Outcome {
    pub sets: Vec<([i32; 3], u32)>,
    pub names: Vec<([i32; 3], &'static str)>,
    pub breaks: Vec<([i32; 3], bool)>,
    pub explosions: Vec<([f64; 3], f32)>,
    pub projectiles: Vec<horizon_motion_core::projectiles::Projectile>,
    pub items: Vec<(Arc<str>, u32, [f64; 3])>,
    pub effects: Vec<(&'static str, i32, i32)>,
    pub particles: Vec<(horizon_render_core::particles::ParticleType, [f64; 3], [f64; 3])>,
    /// wind charges' bursts: centre, radius, knockback multiplier
    pub winds: Vec<([f64; 3], f32, f32)>,
    /// a warden's darkness: from, radius
    pub darkness: Vec<([f64; 3], f64)>,
    /// an elder guardian's curse, from
    pub curses: Vec<[f64; 3]>,
    /// experience orbs to award: where, how much
    pub orbs: Vec<([f64; 3], u32)>,
    /// mobs a wither killed (`createWitherRose`): where they stood
    pub roses: Vec<[f64; 3]>,
    /// stacks a mob throws (a piglin's barter): the stack, from, velocity
    pub thrown: Vec<(horizon_motion_core::items::ItemStack, [f64; 3], [f64; 3])>,
}

/// `game/natural_spawning.rs`'s level: the mob world plus what spawning
/// asks of the game (the mobs' boxes, the player, the pack's types).
struct SpawnWorld<'a> {
    w: MobWorld<'a>,
    mobs: &'a [Mob],
    types: &'a MobTypes,
    player: Option<(Vec3, Aabb, bool, bool)>,
    nearest: Vec<[f64; 3]>,
    pending: std::cell::RefCell<Vec<Aabb>>,
    structures: StructureSpawns,
}
impl SpawnLevel for SpawnWorld<'_> {
    fn state(&self, x: i32, y: i32, z: i32) -> BlockStateId {
        self.w.state(x, y, z)
    }
    fn facts(&self) -> &BlockFacts {
        self.w.facts
    }
    fn mob_data(&self) -> &MobData {
        self.w.data
    }
    fn block_tag(&self, tag: &str, block: &str) -> bool {
        self.w.block_tag(tag, block)
    }
    fn biome_tag(&self, tag: &str, x: i32, y: i32, z: i32) -> bool {
        // Level.getBiome: the zoomed biome (the port's biome cells are its
        // 4x4x4 quarts already)
        self.w.biome_tag(tag, x, y, z)
    }
    fn sky_light(&self, x: i32, y: i32, z: i32) -> i32 {
        self.w.sky_light(x, y, z)
    }
    fn block_light(&self, x: i32, y: i32, z: i32) -> i32 {
        self.w.block_light(x, y, z)
    }
    fn sky_darken(&self) -> i32 {
        SpawnLevel::sky_darken(&self.w)
    }
    fn thundering(&self) -> bool {
        self.w.thundering
    }
    fn sea_level(&self) -> i32 {
        self.w.sea_level()
    }
    fn world_surface(&self, x: i32, z: i32) -> i32 {
        self.w.world_surface(x, z)
    }
    fn peaceful(&self) -> bool {
        self.w.peaceful()
    }
    fn dimension(&self) -> Dimension {
        self.w.dimension()
    }
    fn surface_slime_chance(&self, x: i32, y: i32, z: i32) -> f32 {
        self.w.surface_slime_chance(x, y, z)
    }
    fn world_seed(&self) -> i64 {
        self.w.world_seed
    }
    fn player_near(&self, x: f64, y: f64, z: f64, distance: f64) -> bool {
        self.player.is_some_and(|(p, _, alive, creative)| {
            alive && !creative && (p.x - x).powi(2) + (p.y - y).powi(2) + (p.z - z).powi(2) < distance * distance
        })
    }
}
impl NaturalLevel for SpawnWorld<'_> {
    fn min_y(&self) -> i32 {
        self.w.world.bottom_y()
    }
    fn max_y(&self) -> i32 {
        self.w.world.top_y() - 1
    }
    fn ambient_light(&self) -> f32 {
        0.0
    }
    fn has_ceiling(&self) -> bool {
        false
    }
    fn mob_type(&self, entity: &str) -> Option<(Species, f32, f32, Category)> {
        let t = self.types.entry(entity)?;
        let name = entity.strip_prefix("minecraft:").unwrap_or(entity);
        let species = horizon_motion_core::mobs::species::ALL.iter().find(|d| d.name == name)?.species;
        Some((species, t.width as f32, t.height as f32, Category::from_name(&t.category)))
    }
    fn biome_spawns(&self, x: i32, y: i32, z: i32) -> Option<&HashMap<String, Vec<horizon_motion_core::biome::SpawnEntry>>> {
        let chunk = self.w.world.chunks.get(&(x >> 4, z >> 4))?;
        Some(&self.w.biomes.get(chunk.biome(x, y, z)).spawns)
    }
    fn spawn_cost(&self, entity: &str, x: i32, y: i32, z: i32) -> Option<SpawnCost> {
        let chunk = self.w.world.chunks.get(&(x >> 4, z >> 4))?;
        self.w.biomes.get(chunk.biome(x, y, z)).spawn_costs.get(entity).copied()
    }
    fn creature_probability(&self, x: i32, y: i32, z: i32) -> f32 {
        self.w.world.chunks.get(&(x >> 4, z >> 4)).map_or(0.1, |c| self.w.biomes.get(c.biome(x, y, z)).creature_probability)
    }
    fn structures_at(&self, _: i32, _: i32, _: i32, _: &dyn Fn(&str) -> bool) -> Vec<StructureAt> {
        // the port's worlds have no structures
        Vec::new()
    }
    fn structure_spawns(&self) -> &StructureSpawns {
        &self.structures
    }
    fn nearest_player_positions(&self) -> &[[f64; 3]] {
        &self.nearest
    }
    fn respawn(&self) -> Option<[i32; 3]> {
        None
    }
    fn can_spawn_in_chunk(&self, cx: i32, cz: i32) -> bool {
        self.w.world.chunks.contains_key(&(cx, cz))
    }
    fn no_collision(&self, bounds: Aabb) -> bool {
        let mut scene = horizon_render_core::collisions::SceneCollisions { world: self.w.world, binding: self.w.collision, subject: None };
        // getEntityCollisions(null, box): living shulkers are solid
        let grown = bounds.inflate(Vec3::new(1e-7, 1e-7, 1e-7));
        horizon_render_core::collisions::no_collision_empty(&mut scene, bounds)
            && !self.mobs.iter().any(|m| !m.removed && m.alive() && m.species() == Species::Shulker && m.bounds().intersects(grown))
    }
    fn unobstructed(&self, bounds: Aabb) -> bool {
        let player = self.player.is_some_and(|(_, b, alive, _)| alive && b.intersects(bounds));
        !player && !self.pending.borrow().iter().any(|b| b.intersects(bounds)) && !self.mobs.iter().any(|m| !m.removed && m.alive() && m.bounds().intersects(bounds))
    }
    fn spawn_mobs(&self) -> bool {
        true
    }
    fn heightmap(&self, kind: Heightmap, x: i32, z: i32) -> i32 {
        let world = self.w.world;
        if kind == Heightmap::WorldSurface {
            return self.w.world_surface(x, z);
        }
        world
            .chunks
            .get(&(x >> 4, z >> 4))
            .and_then(|chunk| chunk.highest(world.air.0, |y| spawn_selection::heightmap_blocks(self, kind, x, y, z)))
            .map_or(world.bottom_y(), |y| y + 1)
    }
    fn pathfindable_land(&self, x: i32, y: i32, z: i32) -> bool {
        self.w.data.state(self.state(x, y, z)).flags & horizon_motion_core::mobs::data::LAND != 0
    }
}

impl Mobs {
    /// `Game::player_view`: the player as the mobs see them.
    fn player_view(&self, env: &Env) -> PlayerView {
        let p = &env.player.motion;
        let w = f64::from(p.dimensions.width) / 2.0;
        let bounds = Aabb::new(
            Vec3::new(p.position.x - w, p.position.y, p.position.z - w),
            Vec3::new(p.position.x + w, p.position.y + f64::from(p.dimensions.height), p.position.z + w),
        );
        PlayerView {
            position: p.position,
            bounds,
            eye: env.player.eye(),
            alive: !p.health.dead_or_dying(),
            creative: env.creative,
            sneaking: p.local_crouching,
            swimming: p.swimming,
            look: env.player.look(),
            main_hand: env.held.clone(),
            off_hand: None,
            head: None,
            armor_cover: 0.0,
            invisible: env.effects.contains(&"invisibility"),
            spectator: false,
            gold_armor: env.gold_armor,
            hurt_by: self.player_hurt_by,
            last_hurt: self.player_last_hurt.map(|(id, at)| (Who::Mob(id), at)),
            velocity: p.velocity,
            yaw: p.yaw,
            sprinting: p.sprinting,
            riding: false,
            hero: env.effects.contains(&"hero_of_the_village"),
            effects: env.effects.clone(),
            uuid: PLAYER_UUID,
            allies: Arc::new(HashSet::new()),
            remote: false,
            sleeping: false,
            sleep_timer: 0,
            passenger: false,
            vehicle: None,
        }
    }

    /// `Game::mob_world_base`: the level as every mob sees it this tick.
    fn mob_world<'s>(&'s self, env: &'s Env, tables: &'s crate::player::MobTables<'s>, view: Option<PlayerView>) -> MobWorld<'s> {
        mob_world(&self.data, &self.block_tags, &self.lid_openers, self.game_time, self.seed, self.local_difficulty(), env, tables, view)
    }
}

/// `Game::mob_world_base` over the fields of `Mobs` it reads.
#[allow(clippy::too_many_arguments)]
fn mob_world<'s>(
    data: &'s MobData,
    block_tags: &'s HashMap<String, HashSet<String>>,
    lid_openers: &'s HashMap<(i32, i32, i32), i32>,
    game_time: i64,
    seed: i64,
    difficulty: LocalDifficulty,
    env: &'s Env,
    tables: &'s crate::player::MobTables<'s>,
    view: Option<PlayerView>,
) -> MobWorld<'s> {
    {
        let nearest = view.as_ref().map(|p| p.position);
        MobWorld {
            world: tables.world,
            registry: tables.registry,
            facts: env.facts,
            fluid_tables: tables.fluids,
            movement: tables.movement,
            collision: tables.collision,
            data,
            nearest_player: nearest,
            player: view,
            others: &[],
            leash_boats: &[],
            others_grid: None,
            others_index: None,
            // the port's day stands still at noon (no day cycle); the Nether
            // has no daylight, and no monster burns there
            daylight: !env.nether,
            monsters_burn: !env.nether,
            game_time,
            day_time: NOON,
            raining: false,
            thundering: false,
            nether: env.nether,
            block_tags,
            biomes: env.biomes,
            mob_griefing: true,
            universal_anger: false,
            mob_drops: true,
            max_entity_cramming: 24,
            difficulty,
            end: false,
            world_seed: seed,
            sea_level: if env.nether { 32 } else { 63 },
            teams: Arc::new(Teams::default()),
            items: None,
            lid_openers,
            mod_effects: None,
        }
    }
}

impl Mobs {

    /// One game tick of every mob (`tick_creatures`: natural spawning, then
    /// `tick_creature_entities`), and what they did into `out`.
    pub fn tick(&mut self, env: &mut Env, out: &mut Outcome) {
        self.game_time += 1;
        self.player_hurt_by = self.player_hurt_by.filter(|(_, at)| self.game_time - at < 100);
        let view = self.player_view(env);
        let uuid = Some(PLAYER_UUID);
        let simulation = env.simulation.max(1);
        let pc = ((view.position.x.floor() as i32) >> 4, (view.position.z.floor() as i32) >> 4);
        let ticking = move |x: i32, z: i32| ((x >> 4) - pc.0).abs() <= simulation && ((z >> 4) - pc.1).abs() <= simulation;
        let mut events = Vec::new();
        let mut dead = Vec::new();
        {
            let tables = env.player.mob_tables();
            if self.spawning {
                let mut pending = Vec::new();
                self.spawn_natural(env, &tables, &view, &mut pending);
                for m in pending {
                    if !self.full() {
                        self.list.push(m);
                    }
                }
            }
            let mut mobs = std::mem::take(&mut self.list);
            self.ticking = mobs.len();
            let mut snapshot: Vec<Seen> = mobs.iter().map(|m| m.seen(uuid)).collect();
            let mut pushes = PendingPushes::default();
            let mut keep = Vec::with_capacity(mobs.len());
            let mut grid = SeenGrid::new(snapshot.iter().map(|s| s.bounds));
            let base = mob_world(&self.data, &self.block_tags, &self.lid_openers, self.game_time, self.seed, self.local_difficulty(), env, &tables, Some(view.clone()));
            let mut index = horizon_render_core::fast_hash::FxHashMap::<u32, u32>::default();
            for (i, s) in snapshot.iter().enumerate() {
                index.entry(s.id).or_insert(i as u32);
            }
            let mut random = std::mem::replace(&mut self.random, LegacyRandom::new(0));
            for i in 0..mobs.len() {
                let w = MobWorld { others: &snapshot, others_grid: Some(&grid), others_index: Some(&index), ..base.clone() };
                let m = &mut mobs[i];
                if !w.world.loaded(m.position.x.floor() as i32, m.position.z.floor() as i32) {
                    keep.push(!m.hostile() || m.persistent);
                    continue;
                }
                // ServerLevel.tick: entities out of the simulation distance
                // only check despawning
                if !ticking(m.position.x.floor() as i32, m.position.z.floor() as i32) {
                    let kept = horizon_motion_core::mobs::ai::despawn_check(m, &w);
                    if !kept {
                        self.died.remove(&m.id);
                        snapshot[i].alive = false;
                    }
                    keep.push(kept);
                    continue;
                }
                horizon_motion_core::mobs::apply_mob_pushes(m, &mut pushes);
                let from = events.len();
                let kept = m.tick(&w, &mut random, &mut events);
                horizon_motion_core::mobs::take_mob_pushes(&mut events, from, &mut pushes);
                // what the port can't play (sounds, game events, vibrations)
                // dropped at once: every mob pushes some each tick, and a
                // list of them all grew to 192 KB in a fight
                if events.len() > from {
                    let mut i = from;
                    while i < events.len() {
                        if matches!(events[i], MobEvent::Sound(..) | MobEvent::SoundId(..) | MobEvent::LocalSound(..) | MobEvent::LevelEventSound { .. } | MobEvent::GameEvent { .. } | MobEvent::Vibration { .. }) {
                            events.remove(i);
                        } else {
                            i += 1;
                        }
                    }
                }
                // killed during its own tick (drowning, burning, falling...)
                if !m.alive() && !m.removed && self.died.insert(m.id) {
                    dead.push(m.clone());
                }
                if !kept {
                    if !m.alive() && !m.removed && m.death_time >= 20 {
                        out.particles.extend(poof(&mut random, m));
                    }
                    self.died.remove(&m.id);
                }
                keep.push(kept);
                snapshot[i] = m.seen(uuid);
                snapshot[i].alive &= kept;
                grid.update(i, snapshot[i].bounds);
                horizon_motion_core::mobs::apply_brain_events(&mut mobs, &mut events, from);
            }
            self.random = random;
            let mut flags = keep.into_iter();
            mobs.retain(|_| flags.next().unwrap_or(true));
            for m in &mut mobs {
                horizon_motion_core::mobs::apply_mob_pushes(m, &mut pushes);
            }
            // mobs the events add join after the ticks
            mobs.append(&mut self.list);
            self.list = mobs;
            self.ticking = 0;
        }
        for m in dead {
            self.mob_died(&m, env, out);
        }
        // hurt and death sounds of damage dealt outside the ticks
        for m in &mut self.list {
            events.append(&mut m.outbox);
        }
        self.handle_events(events, env, out);
        // `ServerLevel.tick`'s projectiles, after the creatures
        self.tick_projectiles(env, out);
        self.tick_fangs(env);
        for (t, _, _) in &out.particles {
            *self.particle_counts.entry(format!("{t:?}")).or_insert(0) += 1;
        }
        self.types.release_unused();
        if let Some(l) = self.loot.as_mut() {
            l.tick();
        }
    }

    /// game/creatures.rs `tick_projectiles` for what is not an arrow: each
    /// projectile's own tick (`Projectile::tick`) against the blocks, the
    /// mobs and the player, then `projectile_hit` for what it struck.
    fn tick_projectiles(&mut self, env: &mut Env, out: &mut Outcome) {
        use horizon_motion_core::projectiles::Hit;
        if self.projectiles.is_empty() {
            return;
        }
        let mut list = std::mem::take(&mut self.projectiles);
        let mut hits = Vec::new();
        {
            let tables = env.player.mob_tables();
            let view = self.player_view(env);
            let w = self.mob_world(env, &tables, Some(view.clone()));
            let mut targets: Vec<(Who, Aabb)> = self.list.iter().filter(|m| m.alive()).map(|m| (Who::Mob(m.id), m.bounds())).collect();
            if view.alive {
                targets.push((Who::Player, view.bounds));
            }
            let pw = ProjWorld { w: &w, targets };
            list.retain_mut(|p| {
                let (keep, hit) = p.tick(&pw);
                if hit != Hit::None {
                    hits.push((p.clone(), hit));
                }
                keep
            });
        }
        // ProjectileUtil: what flew out of the loaded land is gone
        list.retain(|p| env.player.world.loaded(p.position.x.floor() as i32, p.position.z.floor() as i32));
        self.projectiles.append(&mut list);
        for (p, hit) in hits {
            self.projectile_hit(env, &p, hit, out);
        }
    }

    /// game/fangs.rs `add_fangs`.
    pub fn add_fangs(&mut self, at: [f64; 3], yaw: f32, delay: i32, owner: u32) {
        self.fangs.push(Fangs { pos: at, yaw, warmup: delay, life: 22, owner, started: false });
    }

    /// game/fangs.rs `tick_fangs` (`EvokerFangs.tick`).
    fn tick_fangs(&mut self, env: &mut Env) {
        let mut list = std::mem::take(&mut self.fangs);
        list.retain_mut(|f| {
            f.warmup -= 1;
            if f.warmup >= 0 {
                return true;
            }
            if f.warmup == -8 {
                self.fangs_bite(env, f);
            }
            f.started = true;
            f.life -= 1;
            f.life >= 0
        });
        self.fangs = list;
    }
    /// `EvokerFangs.dealDamageTo` everything alive in the fangs' box (0.5 x
    /// 0.8, grown 0.2 sideways) but the evoker's allies: 6, indirect magic
    /// while the evoker lives (plain magic after).
    fn fangs_bite(&mut self, env: &mut Env, f: &Fangs) {
        let half = 0.25 + 0.2;
        let b = Aabb::new(Vec3::new(f.pos[0] - half, f.pos[1], f.pos[2] - half), Vec3::new(f.pos[0] + half, f.pos[1] + 0.8, f.pos[2] + half));
        let owner = self.list.iter().any(|m| m.id == f.owner && m.alive()).then_some(f.owner);
        let view = self.player_view(env);
        if view.alive && view.bounds.intersects(b) && !env.creative {
            self.hurt_player(env, 6.0, Some(f.pos), if owner.is_some() { "minecraft:indirect_magic" } else { "minecraft:magic" });
        }
        let illager = |s: Species| matches!(s, Species::Evoker | Species::Illusioner | Species::Pillager | Species::Vindicator);
        let illagers: Vec<u32> = self.list.iter().filter(|m| illager(m.species())).map(|m| m.id).collect();
        let owner_known = illagers.contains(&f.owner);
        for m in &mut self.list {
            let ally = owner_known && (illager(m.species()) || m.species() == Species::Vex && illagers.contains(&(m.extra.counter2 as u32)));
            if m.id != f.owner && !ally && m.alive() && m.bounds().intersects(b) {
                m.damage(6.0, Damage { kind: horizon_motion_core::mobs::DamageKind::Magic, attacker: owner.map(Who::Mob), from: Some(f.pos) });
            }
        }
    }

    /// game/creatures.rs `projectile_hit` for the mobs' projectiles the port
    /// has (`Snowball`, `ThrownEgg`, `SmallFireball`, `LargeFireball`,
    /// `ThrownSplashPotion`, `LlamaSpit`, `ShulkerBullet`, `WitherSkull`,
    /// the wind charges).
    fn projectile_hit(&mut self, env: &mut Env, p: &horizon_motion_core::projectiles::Projectile, hit: horizon_motion_core::projectiles::Hit, out: &mut Outcome) {
        use horizon_motion_core::mobs::{Aim, DamageKind};
        use horizon_motion_core::projectiles::{Hit, ProjectileKind};
        let at = match hit {
            Hit::Entity { at, .. } | Hit::Block { at, .. } => at,
            Hit::None => return,
        };
        let atp = [at.x, at.y, at.z];
        let from = [p.previous.x, p.previous.y, p.previous.z];
        let source_kind = match p.kind {
            ProjectileKind::Arrow { .. } | ProjectileKind::Trident => DamageKind::Arrow,
            ProjectileKind::SmallFireball | ProjectileKind::LargeFireball { .. } => DamageKind::Fireball,
            _ => DamageKind::Thrown,
        };
        let source = Damage { kind: source_kind, attacker: p.owner, from: Some(from) };
        // `attacker_aim`
        let aim = match p.owner {
            Some(Who::Mob(id)) => self.list.iter().find(|m| m.id == id).map(|m| Aim { eye: [m.position.x, m.eye_y(), m.position.z], look: m.look_angle(), feet: [m.position.x, m.position.y, m.position.z] }),
            _ => None,
        };
        let push = [p.velocity.x, p.velocity.z];
        // a burst of the item's crumbs (`ThrowableItemProjectile.handleEntityEvent` 3)
        let crumbs = |out: &mut Outcome, random: &mut LegacyRandom| {
            for _ in 0..8 {
                let v = [(random.next_float() as f64 - 0.5) * 0.08, (random.next_float() as f64 - 0.5) * 0.08, (random.next_float() as f64 - 0.5) * 0.08];
                out.particles.push((horizon_render_core::particles::ParticleType::Poof, atp, v));
            }
        };
        match (&p.kind, hit) {
            (ProjectileKind::Snowball, hit) => {
                if let Hit::Entity { who: Who::Mob(id), .. } = hit
                    && let Some(m) = self.list.iter_mut().find(|m| m.id == id)
                {
                    // Snowball.onHitEntity: 3 damage to blazes, 0 otherwise
                    let amount = if m.species() == Species::Blaze { 3.0 } else { 0.0 };
                    m.damage_projectile(amount, source, aim, push);
                }
                crumbs(out, &mut self.random);
            }
            (ProjectileKind::Thrown(t), hit) => {
                match hit {
                    Hit::Entity { who: Who::Mob(id), .. } => {
                        if let Some(m) = self.list.iter_mut().find(|m| m.id == id) {
                            m.damage_projectile(t.damage, source, aim, push);
                        }
                    }
                    Hit::Entity { who: Who::Player, .. } if t.damage > 0.0 => {
                        self.hurt_player(env, t.damage, Some(from), "minecraft:thrown");
                    }
                    _ => {}
                }
                crumbs(out, &mut self.random);
            }
            // ThrownEnderpearl.onHit: the thrower there (5 fall damage, a 5%
            // endermite), unless it is gone
            (ProjectileKind::EnderPearl, _) => {
                if p.owner == Some(Who::Player) && !env.player.motion.health.dead_or_dying() {
                    if self.random.next_float() < 0.05 {
                        let facts = self.biome_facts(&env.player.world, env.biomes, atp[0].floor() as i32, atp[1].floor() as i32, atp[2].floor() as i32);
                        let _ = self.spawn("minecraft:endermite", atp, false, &facts);
                    }
                    let m = &mut env.player.motion;
                    m.position = horizon_core::geometry::Vec3::new(atp[0], atp[1], atp[2]);
                    m.velocity = horizon_core::geometry::Vec3::ZERO;
                    m.fall_distance = 0.0;
                    if !env.creative {
                        let _ = env.player.hurt_caused_by("minecraft:ender_pearl", 5.0, false, 0);
                    }
                }
                for _ in 0..32 {
                    let v = [0.0, self.random.next_gaussian(), 0.0];
                    out.particles.push((horizon_render_core::particles::ParticleType::Portal, [atp[0], atp[1] + self.random.next_double() * 2.0, atp[2]], v));
                }
            }
            (ProjectileKind::Egg, hit) => {
                if let Hit::Entity { who: Who::Mob(id), .. } = hit
                    && let Some(m) = self.list.iter_mut().find(|m| m.id == id)
                {
                    m.damage_projectile(0.0, source, aim, push);
                }
                // ThrownEgg.onHit: 1/8 chance of a chick, 1/32 of four
                if self.random.next_int_bound(8).unwrap_or(1) == 0 {
                    let n = if self.random.next_int_bound(32).unwrap_or(1) == 0 { 4 } else { 1 };
                    let facts = self.biome_facts(&env.player.world, env.biomes, atp[0].floor() as i32, atp[1].floor() as i32, atp[2].floor() as i32);
                    for _ in 0..n {
                        if let Some(id) = self.spawn("minecraft:chicken", atp, true, &facts)
                            && let Some(c) = self.list.iter_mut().find(|m| m.id == id)
                        {
                            c.extra.age = -24000;
                        }
                    }
                }
                crumbs(out, &mut self.random);
            }
            (ProjectileKind::SmallFireball, hit) => match hit {
                Hit::Entity { who: Who::Player, .. } => {
                    if !env.creative {
                        // SmallFireball.onHitEntity: alight, and the fire as
                        // it was when the hurt is refused
                        let remaining = env.player.motion.fire_ticks;
                        env.player.motion.fire_ticks = env.player.motion.fire_ticks.max(100);
                        if !self.hurt_player(env, 5.0, Some(from), "minecraft:fireball") {
                            env.player.motion.fire_ticks = remaining;
                        }
                    }
                }
                Hit::Entity { who: Who::Mob(id), .. } => {
                    if let Some(m) = self.list.iter_mut().find(|m| m.id == id) {
                        let remaining = m.fire_ticks;
                        if !m.kind.flags.fire_immune {
                            m.ignite_for_ticks(100);
                        }
                        if !m.damage_projectile(5.0, source, aim, push) {
                            m.fire_ticks = remaining;
                        }
                    }
                }
                Hit::Block { pos, face, .. } => {
                    // SmallFireball.onHitBlock: fire on the face's side (mobGriefing is on)
                    let fire = [pos[0] + face[0], pos[1] + face[1], pos[2] + face[2]];
                    if env.facts.is_air(env.player.world.block(fire[0], fire[1], fire[2])) {
                        out.names.push((fire, "minecraft:fire"));
                    }
                }
                Hit::None => {}
            },
            (ProjectileKind::LargeFireball { power }, hit) => {
                if let Hit::Entity { who, .. } = hit {
                    match who {
                        Who::Player => {
                            self.hurt_player(env, 6.0, Some(from), "minecraft:fireball");
                        }
                        Who::Mob(id) => {
                            if let Some(m) = self.list.iter_mut().find(|m| m.id == id) {
                                m.damage_projectile(6.0, source, aim, push);
                            }
                        }
                    }
                }
                out.explosions.push((atp, *power as f32));
            }
            (ProjectileKind::Potion { effect, ticks, amplifier, .. }, _) => {
                // AbstractThrownPotion.applySplash: within 4 blocks, by distance
                let pp = env.player.motion.position;
                let d2 = (pp.x - at.x).powi(2) + (pp.y - at.y).powi(2) + (pp.z - at.z).powi(2);
                if d2 < 16.0 && !env.creative {
                    let scale = 1.0 - d2.sqrt() / 4.0;
                    let t = (f64::from(*ticks) * scale + 0.5) as i32;
                    match *effect {
                        "minecraft:instant_damage" => {
                            let amount = 6.0 * (1 << *amplifier) as f32 * scale as f32;
                            if let Some(o) = env.player.hurt_caused_by("minecraft:indirect_magic", amount, false, 0) {
                                let _ = o;
                            }
                        }
                        e if t > 20 => out.effects.push((e, t, *amplifier)),
                        _ => {}
                    }
                }
                // a witch's healing potions reach the raiders about the splash
                if matches!(*effect, "minecraft:instant_health" | "minecraft:regeneration") {
                    for m in &mut self.list {
                        let d2 = m.position.distance_squared(at);
                        if !m.alive() || d2 >= 16.0 || !horizon_motion_core::mobs::raider::is_raider(m.species()) {
                            continue;
                        }
                        let scale = 1.0 - d2.sqrt() / 4.0;
                        if *effect == "minecraft:instant_health" {
                            let heal = (4 << *amplifier) as f64 * scale;
                            m.health = (m.health + heal as f32).min(m.attrs.max_health);
                        } else {
                            let t = (f64::from(*ticks) * scale + 0.5) as i32;
                            if t > 20 {
                                m.add_effect(effect, t, *amplifier);
                            }
                        }
                    }
                }
                // the splash (`LevelEvent.PARTICLES_SPELL_POTION_SPLASH`)
                for _ in 0..8 {
                    let r = &mut self.random;
                    let v = [r.next_gaussian() * 0.1, r.next_double() * 0.2, r.next_gaussian() * 0.1];
                    out.particles.push((horizon_render_core::particles::ParticleType::Effect, atp, v));
                }
            }
            (ProjectileKind::LlamaSpit, Hit::Entity { who, .. }) => match who {
                Who::Player => {
                    self.hurt_player(env, 1.0, Some(from), "minecraft:spit");
                }
                Who::Mob(id) => {
                    if let Some(m) = self.list.iter_mut().find(|m| m.id == id) {
                        m.damage_projectile(1.0, source, aim, push);
                    }
                }
            },
            // ShulkerBullet.onHitEntity: 4 damage, then levitation for 10 s
            (ProjectileKind::ShulkerBullet { .. }, Hit::Entity { who, .. }) => match who {
                Who::Player => {
                    if !env.creative && self.hurt_player(env, 4.0, Some(from), "minecraft:mob_projectile") {
                        out.effects.push(("minecraft:levitation", 200, 0));
                    }
                }
                Who::Mob(id) => {
                    if let Some(m) = self.list.iter_mut().find(|m| m.id == id)
                        && m.damage_projectile(4.0, source, aim, push)
                    {
                        m.add_effect("minecraft:levitation", 200, 0);
                        horizon_motion_core::mobs::shulker::hit_by_bullet(m);
                    }
                }
            },
            (ProjectileKind::ShulkerBullet { .. }, Hit::Block { .. }) => {
                for _ in 0..2 {
                    let r = &mut self.random;
                    let p = [atp[0] + r.next_gaussian() * 0.2, atp[1] + r.next_gaussian() * 0.2, atp[2] + r.next_gaussian() * 0.2];
                    out.particles.push((horizon_render_core::particles::ParticleType::Explosion, p, [0.0; 3]));
                }
            }
            (ProjectileKind::WitherSkull { .. }, hit) => {
                // game/wither.rs `wither_skull_hit`: 8 damage from a live
                // wither (5 magic once it is gone), withering on normal and
                // hard, the wither healed by a kill; a blast of 1
                let live_owner = match p.owner {
                    Some(Who::Mob(id)) if self.list.iter().any(|m| m.id == id && !m.removed) => Some(id),
                    _ => None,
                };
                let (amount, kind) = if live_owner.is_some() { (8.0, DamageKind::WitherSkull) } else { (5.0, DamageKind::Magic) };
                let wither_ticks = match self.difficulty {
                    2 => 200,
                    3 => 800,
                    _ => 0,
                };
                let mut killed = false;
                match hit {
                    Hit::Entity { who: Who::Player, .. } => {
                        if !env.creative {
                            let hurt = self.hurt_player(env, amount, live_owner.map(|_| from), if live_owner.is_some() { "minecraft:wither_skull" } else { "minecraft:magic" });
                            if hurt && wither_ticks > 0 {
                                out.effects.push(("minecraft:wither", wither_ticks, 1));
                            }
                            killed = hurt && env.player.motion.health.dead_or_dying();
                        }
                    }
                    Hit::Entity { who: Who::Mob(id), .. } => {
                        let owner_species = live_owner.and_then(|o| self.list.iter().find(|m| m.id == o)).map(|m| m.species());
                        if let Some(m) = self.list.iter_mut().find(|m| m.id == id)
                            && !owner_species.is_some_and(|o| horizon_motion_core::mobs::wither::shielded_from(m.species(), o))
                        {
                            let source = Damage { kind, attacker: live_owner.map(Who::Mob), from: live_owner.map(|_| from) };
                            let hurt = m.damage(amount, source);
                            if hurt && m.alive() && m.species() != Species::Wither && wither_ticks > 0 {
                                m.add_effect("minecraft:wither", wither_ticks, 1);
                            }
                            killed = hurt && !m.alive();
                        }
                    }
                    _ => {}
                }
                // WitherSkull.onHitEntity: a kill heals the wither 5
                if killed
                    && let Some(o) = live_owner
                    && let Some(w) = self.list.iter_mut().find(|m| m.id == o)
                {
                    w.health = (w.health + 5.0).min(w.attrs.max_health);
                }
                out.explosions.push((atp, 1.0));
            }
            (ProjectileKind::WindCharge | ProjectileKind::BreezeWindCharge, hit) => {
                // game/wind.rs `wind_charge_hit`: the struck one hurt (1 from
                // a breeze's), then a burst that only pushes
                let breeze = p.kind == ProjectileKind::BreezeWindCharge;
                let owner_breeze = matches!(p.owner, Some(Who::Mob(id)) if self.list.iter().any(|m| m.id == id && m.species() == Species::Breeze));
                let centre = match hit {
                    Hit::Entity { who, at } => {
                        match who {
                            Who::Player => {
                                if !env.creative {
                                    self.hurt_player(env, 1.0, Some(from), "minecraft:wind_charge");
                                }
                            }
                            Who::Mob(id) => {
                                let source = Damage { kind: DamageKind::Thrown, attacker: p.owner, from: Some(from) };
                                // Breeze.isInvulnerableTo: its own kind's charges
                                if let Some(m) = self.list.iter_mut().find(|m| m.id == id)
                                    && !(owner_breeze && m.species() == Species::Breeze)
                                {
                                    m.damage(1.0, source);
                                }
                            }
                        }
                        [at.x, at.y, at.z]
                    }
                    Hit::Block { at, face, .. } => [at.x + f64::from(face[0]) * 0.25, at.y + f64::from(face[1]) * 0.25, at.z + f64::from(face[2]) * 0.25],
                    Hit::None => return,
                };
                let (radius, knockback) = if breeze { (3.0, 1.0) } else { (1.2, 1.22) };
                out.winds.push((centre, radius, knockback));
                for _ in 0..6 {
                    let r = &mut self.random;
                    out.particles.push((horizon_render_core::particles::ParticleType::Poof, centre, [r.next_gaussian() * 0.1, r.next_gaussian() * 0.1, r.next_gaussian() * 0.1]));
                }
            }
            _ => {}
        }
    }

    /// game/wind.rs `wind_knockback` on the mobs and their projectiles: no
    /// damage; pushed from the centre by (1 - distance / diameter), how much
    /// of the body the burst sees, and `multiplier`. Returns the push for a
    /// body at `feet` with its eyes at `eye` (the player's, by the caller).
    pub fn wind_burst(&mut self, centre: [f64; 3], radius: f32, multiplier: f32, occludes: &dyn Fn([i32; 3]) -> bool) {
        let diameter = f64::from(radius * 2.0);
        for m in self.list.iter_mut().filter(|m| m.alive()) {
            let feet = [m.position.x, m.position.y, m.position.z];
            let (w, h) = (m.kind.width / 2.0, f64::from(m.height()));
            let eye = [feet[0], m.eye_y(), feet[2]];
            if let Some(v) = wind_push(centre, diameter, multiplier, feet, eye, [feet[0] - w, feet[1], feet[2] - w], [feet[0] + w, feet[1] + h, feet[2] + w], occludes) {
                m.velocity = Vec3::new(m.velocity.x + v[0], m.velocity.y + v[1], m.velocity.z + v[2]);
            }
        }
        // projectiles (the charges themselves ignore it)
        for p in self.projectiles.iter_mut().filter(|p| !p.stuck && !matches!(p.kind, horizon_motion_core::projectiles::ProjectileKind::WindCharge | horizon_motion_core::projectiles::ProjectileKind::BreezeWindCharge)) {
            let feet = [p.position.x, p.position.y, p.position.z];
            if let Some(v) = wind_push(centre, diameter, multiplier, feet, feet, [feet[0] - 0.125, feet[1], feet[2] - 0.125], [feet[0] + 0.125, feet[1] + 0.25, feet[2] + 0.125], occludes) {
                p.velocity = Vec3::new(p.velocity.x + v[0], p.velocity.y + v[1], p.velocity.z + v[2]);
            }
        }
    }

    /// The projectiles drawn as models (game/creatures.rs `projectile_geometry`):
    /// `WitherSkullRenderer` (the skull turned to its flight, blue while
    /// dangerous), `ShulkerBulletRenderer` (tumbling, a larger translucent
    /// shell, always lit), `LlamaSpitRenderer`, `WindChargeRenderer` (turning,
    /// its texture scrolling), `ThrownTridentRenderer`.
    fn draw_projectiles(&mut self, r: &mut Raster, cam: &Camera, world: &World, partial: f32) {
        use horizon_motion_core::mobs::{anim::Poses, render};
        use horizon_motion_core::projectiles::ProjectileKind as K;
        let camera = glam::DVec3::new(f64::from(cam.x) / 256.0, f64::from(cam.y) / 256.0, f64::from(cam.z) / 256.0);
        let models = self.models.get(crate::mobs::PROJECTILE_MODEL..).unwrap_or(&[]);
        let view = f64::from(r.view);
        for p in &self.projectiles {
            let (k, tex) = match p.kind {
                K::WitherSkull { dangerous } => (0, if dangerous { "entity/wither/wither_invulnerable" } else { "entity/wither/wither" }),
                K::ShulkerBullet { .. } => (1, "entity/shulker/spark"),
                K::LlamaSpit => (2, "entity/llama/spit"),
                K::WindCharge | K::BreezeWindCharge => (3, "entity/projectiles/wind_charge"),
                K::Trident => (4, "entity/trident/trident"),
                _ => continue,
            };
            let (Some(model), Some(uv)) = (models.get(k), self.textures.rect(tex)) else { continue };
            let at = p.previous.lerp(p.position, f64::from(partial));
            let rel = glam::DVec3::new(at.x, at.y, at.z) - camera;
            if rel.length_squared() > view * view || !r.sphere_in_view(cam, [at.x, at.y, at.z], 1.0) {
                continue;
            }
            let c = rel.as_vec3();
            let light = world.light(at.x.floor() as i32, at.y.floor() as i32, at.z.floor() as i32);
            let packed = (u32::from(light >> 4) * 16) | ((u32::from(light & 15) * 16) << 8);
            let mut quads = std::mem::take(&mut self.quads);
            quads.clear();
            let age = p.age as f32 + partial;
            let mut poses = Poses::new(model);
            match k {
                0 => {
                    poses.yrot("head", p.yaw.to_radians());
                    poses.xrot("head", p.pitch.to_radians());
                    let base = glam::Mat4::from_translation(c) * glam::Mat4::from_scale(glam::Vec3::new(-1.0, -1.0, 1.0));
                    render::draw(model, base, &poses, uv, 0xFFFF_FFFF, packed, 0, &mut quads);
                }
                1 => {
                    use horizon_core::geometry::trig;
                    poses.yrot("main", p.yaw.to_radians());
                    poses.xrot("main", p.pitch.to_radians());
                    let lit = (packed & 0xFF) | ((15 * 16) << 8);
                    let base = glam::Mat4::from_translation(c)
                        * glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.15, 0.0))
                        * glam::Mat4::from_rotation_y((trig::sin(f64::from(age * 0.1)) * 180.0).to_radians())
                        * glam::Mat4::from_rotation_x((trig::cos(f64::from(age * 0.1)) * 180.0).to_radians())
                        * glam::Mat4::from_rotation_z((trig::sin(f64::from(age * 0.15)) * 360.0).to_radians())
                        * glam::Mat4::from_scale(glam::Vec3::new(-0.5, -0.5, 0.5));
                    render::draw(model, base, &poses, uv, 0xFFFF_FFFF, lit, 0, &mut quads);
                }
                2 => {
                    let base = glam::Mat4::from_translation(c + glam::Vec3::new(0.0, 0.15, 0.0))
                        * glam::Mat4::from_rotation_y((p.yaw - 90.0).to_radians())
                        * glam::Mat4::from_rotation_z(p.pitch.to_radians());
                    render::draw(model, base, &poses, uv, 0xFFFF_FFFF, packed, 0, &mut quads);
                }
                3 => {
                    poses.yrot("wind_charge", -age * 16.0_f32.to_radians());
                    poses.yrot("wind", age * 16.0_f32.to_radians());
                    let base = glam::Mat4::from_translation(c) * glam::Mat4::from_scale(glam::Vec3::new(-1.0, -1.0, 1.0));
                    render::draw_scrolled(model, base, &poses, uv, render::scroll_offset(age, render::WIND_CHARGE_SCROLL), 0xFFFF_FFFF, packed, 0, &mut quads);
                }
                _ => {
                    let base = glam::Mat4::from_translation(c)
                        * glam::Mat4::from_rotation_y((p.yaw - 90.0).to_radians())
                        * glam::Mat4::from_rotation_z((p.pitch + 90.0).to_radians());
                    render::draw(model, base, &poses, uv, 0xFFFF_FFFF, packed, 0, &mut quads);
                }
            }
            let mut ids = Vec::new();
            crate::mobs::texture_ids(&quads, &mut ids);
            self.textures.load(&ids);
            r.mob_quads(cam, &quads, &self.textures, false);
            self.quads = quads;
        }
    }

    /// Whether the mobs fill the list's room (`LIMIT`).
    fn full(&self) -> bool {
        self.list.len() + self.ticking >= LIMIT
    }

    /// `LivingEntity.die` of a mob killed since the last tick: its loot,
    /// a slime's or magma cube's smaller ones.
    fn mob_died(&mut self, m: &Mob, env: &mut Env, out: &mut Outcome) {
        // `mob_drops` off: no loot (`LivingEntity.dropAllDeathLoot`)
        let by_player = self.player_hurt_mob.remove(&m.id);
        if by_player.is_some() {
            self.player_kills.push((m.kind.id.clone(), [m.position.x, m.position.y, m.position.z]));
        }
        if self.mob_drops
            && let Some(loot) = self.loot.as_mut()
        {
            loot.drop(m, by_player, env.held.as_deref(), &env.held_enchants, out);
        }
        // LivingEntity.createWitherRose: getKillCredit is a wither (no player
        // hurt it lately, the wither hurt it within 100 ticks)
        let by_wither = m.ai.last_hurt_by_player <= 0
            && m.age as i32 - m.ai.last_hurt_by_time <= 100
            && matches!(m.ai.last_hurt_by, Some(Who::Mob(id)) if self.list.iter().any(|o| o.id == id && o.alive() && o.species() == Species::Wither));
        if by_wither {
            out.roses.push([m.position.x, m.position.y, m.position.z]);
        }
        if matches!(m.species(), Species::Slime | Species::MagmaCube) {
            // Slime.remove: 2-4 smaller slimes
            let size = m.extra.size;
            if size > 1 {
                let n = 2 + self.random.next_int_bound(3).unwrap_or(0);
                let facts = self.biome_facts(&env.player.world, env.biomes, m.position.x.floor() as i32, m.position.y.floor() as i32, m.position.z.floor() as i32);
                for k in 0..n {
                    let off = |kk: i32| (f64::from(kk % 2) - 0.5) * f64::from(size) / 4.0;
                    let at = [m.position.x + off(k), m.position.y + 0.5, m.position.z + off(k / 2)];
                    if let Some(id) = self.spawn(&m.kind.id, at, m.persistent, &facts)
                        && let Some(c) = self.list.iter_mut().find(|c| c.id == id)
                    {
                        horizon_motion_core::mobs::cube::set_size(c, size / 2);
                    }
                }
            }
        }
    }

    /// `handle_mob_events` for what the port has: the player hurt, poisoned,
    /// pushed and set alight; mobs hurt, pushed, born, converted; blocks set
    /// and broken; explosions, projectiles, dropped items and particles.
    /// (Sounds, statistics, advancements and the rest have nowhere to go.)
    fn handle_events(&mut self, events: Vec<MobEvent>, env: &mut Env, out: &mut Outcome) {
        for e in events {
            match e {
                MobEvent::AttackPlayer(amount, from) => {
                    self.hurt_player(env, amount, Some(from), "minecraft:mob_attack");
                }
                MobEvent::StingPlayer { amount, from, poison_ticks } => {
                    if self.hurt_player(env, amount, Some(from), "minecraft:sting") && poison_ticks > 0 {
                        out.effects.push(("poison", poison_ticks, 0));
                    }
                }
                MobEvent::AttackPlayerWithEffect { amount, from, effect, ticks, amplifier } => {
                    if self.hurt_player(env, amount, Some(from), "minecraft:mob_attack") {
                        out.effects.push((effect.trim_start_matches("minecraft:"), ticks, amplifier));
                    }
                }
                MobEvent::DamagePlayer { amount, from, kind } => {
                    self.hurt_player(env, amount, Some(from), kind);
                }
                MobEvent::CubeHurtPlayer { amount, from, .. } => {
                    self.hurt_player(env, amount, Some(from), "minecraft:mob_attack");
                }
                MobEvent::EffectPlayer { effect, ticks, amplifier } => {
                    if !env.creative {
                        out.effects.push((effect.trim_start_matches("minecraft:"), ticks, amplifier));
                    }
                }
                MobEvent::Knockback { target, power, x, z } => match target {
                    Who::Player => self.knock_back_player(env, power, x, z),
                    Who::Mob(id) => {
                        if let Some(m) = self.list.iter_mut().find(|m| m.id == id) {
                            m.knockback(power, x, z);
                        }
                    }
                },
                MobEvent::Push { target, velocity } => match target {
                    Who::Player => {
                        let v = &mut env.player.motion.velocity;
                        *v = Vec3::new(v.x + velocity[0], v.y + velocity[1], v.z + velocity[2]);
                    }
                    Who::Mob(id) => {
                        if let Some(m) = self.list.iter_mut().find(|m| m.id == id) {
                            m.velocity = Vec3::new(m.velocity.x + velocity[0], m.velocity.y + velocity[1], m.velocity.z + velocity[2]);
                            m.needs_sync = true;
                        }
                    }
                },
                MobEvent::Launch { target, up } => match target {
                    Who::Player => env.player.motion.velocity.y += up,
                    Who::Mob(id) => {
                        if let Some(m) = self.list.iter_mut().find(|m| m.id == id) {
                            m.velocity.y += up;
                        }
                    }
                },
                MobEvent::Ignite { target, seconds } => match target {
                    Who::Player => {
                        if !env.creative {
                            let p = &mut env.player.motion;
                            p.fire_ticks = p.fire_ticks.max(seconds * 20);
                        }
                    }
                    Who::Mob(id) => {
                        if let Some(m) = self.list.iter_mut().find(|m| m.id == id) {
                            m.ignite_for_ticks(seconds * 20);
                        }
                    }
                },
                MobEvent::AttackMob { target, amount, source } | MobEvent::CubeHurtMob { target, amount, source, .. } => {
                    if let Some(m) = self.list.iter_mut().find(|m| m.id == target) {
                        m.damage(amount, source);
                    }
                }
                MobEvent::HurtSelf { mob, kind, amount } => {
                    if let Some(m) = self.list.iter_mut().find(|m| m.id == mob) {
                        m.damage(amount, Damage::of(kind));
                    }
                }
                MobEvent::Explode(at, radius, _) => out.explosions.push((at, radius)),
                MobEvent::Fangs { at, yaw, delay, owner } => self.fangs.push(Fangs { pos: at, yaw, warmup: delay, life: 22, owner, started: false }),
                // sculk.rs `apply_darkness`, creatures.rs `elder_curse` (the
                // player's effects decide: the caller's)
                MobEvent::Darkness { at, radius } => out.darkness.push((at, radius)),
                MobEvent::ElderCurse { at } => out.curses.push(at),
                // the evoker's spell: the sheep turns red (DyeColor.RED)
                MobEvent::Breed { parent, partner, .. } => self.breed(parent, partner, env, out),
                MobEvent::Wololo { mob } => {
                    if let Some(m) = self.list.iter_mut().find(|m| m.id == mob) {
                        m.extra.color = 14;
                    }
                }
                MobEvent::Shift { target, delta } => {
                    let d = Vec3::new(delta[0], delta[1], delta[2]);
                    match target {
                        Who::Player => env.player.motion.position = env.player.motion.position.add_vector(d),
                        Who::Mob(id) => {
                            if let Some(m) = self.list.iter_mut().find(|m| m.id == id) {
                                m.position = m.position.add_vector(d);
                            }
                        }
                    }
                }
                // game/creatures.rs: 10 damage; the push (2.5 across, 0.5 up,
                // less the knockback resistance) only after a hit that landed
                MobEvent::SonicBoom { target, attacker, from, direction } => {
                    let (hurt, resistance) = match target {
                        Who::Player => {
                            let hurt = !env.creative && self.hurt_player(env, 10.0, Some(from), "minecraft:sonic_boom");
                            (hurt, env.player.motion.attribute("minecraft:knockback_resistance").unwrap_or(0.0))
                        }
                        Who::Mob(id) => {
                            let source = Damage { kind: horizon_motion_core::mobs::DamageKind::SonicBoom, attacker: Some(Who::Mob(attacker)), from: Some(from) };
                            match self.list.iter_mut().find(|m| m.id == id) {
                                Some(m) => (m.damage(10.0, source), m.attrs.knockback_resistance),
                                None => (false, 0.0),
                            }
                        }
                    };
                    if hurt {
                        let (horizontal, vertical) = (2.5 * (1.0 - resistance), 0.5 * (1.0 - resistance));
                        let velocity = [direction[0] * horizontal, direction[1] * vertical, direction[2] * horizontal];
                        self.handle_events(vec![MobEvent::Push { target, velocity }], env, out);
                    }
                }
                // arrows to the game's arrows; the rest are the mobs' own
                MobEvent::Projectile(p) if p.arrow.is_some() => out.projectiles.push(p),
                MobEvent::Projectile(p) => self.projectiles.push(p),
                MobEvent::Spawn(_) if self.full() => {}
                MobEvent::Spawn(mut m) => {
                    self.next_id += 1;
                    m.id = self.next_id;
                    self.list.push(*m);
                }
                MobEvent::SpawnKind { kind, at, .. } => {
                    let facts = self.biome_facts(&env.player.world, env.biomes, at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
                    self.spawn(&kind, at, false, &facts);
                }
                MobEvent::Convert { from, kind, params } => {
                    if let Some(t) = self.types.get(kind) {
                        self.next_id += 1;
                        let mut mob = Mob::new(self.next_id, t, from.position, from.yaw);
                        horizon_motion_core::mobs::conversion::single(&from, &mut mob, params);
                        if matches!(from.species(), Species::Zombie | Species::Husk) {
                            let special = self.local_difficulty().special();
                            horizon_motion_core::mobs::finalize::zombie_attributes(&mut mob, special, horizon_motion_core::mobs::finalize::Reason::Conversion);
                        }
                        if matches!(kind, "minecraft:zombified_piglin" | "minecraft:zoglin") {
                            mob.add_effect("minecraft:nausea", 200, 0);
                        }
                        self.list.push(mob);
                    }
                }
                MobEvent::DropItem { item, count, at } => out.items.push((item, count, at)),
                MobEvent::FinishAdmiring { mob } => self.finish_admiring(mob, env, out),
                MobEvent::SetBlock { pos, state } => out.sets.push((pos, state.0)),
                MobEvent::SetBlockName { pos, name, .. } => out.names.push((pos, name)),
                MobEvent::BreakBlock { pos, drop } => out.breaks.push((pos, drop)),
                MobEvent::ParticleAt { kind, at, velocity } => {
                    if let Some(t) = particle(kind) {
                        out.particles.push((t, at, velocity));
                    }
                }
                MobEvent::Particles { kind, at, count } => {
                    if let Some(t) = particle(kind) {
                        // `sendParticles` with a count of 0: one, standing (the
                        // warden's sonic boom draws its line so)
                        if count == 0 {
                            out.particles.push((t, at, [0.0; 3]));
                        }
                        for _ in 0..count.min(16) {
                            let r = &mut self.random;
                            let v = [r.next_gaussian() * 0.02, r.next_gaussian() * 0.02, r.next_gaussian() * 0.02];
                            out.particles.push((t, at, v));
                        }
                    }
                }
                MobEvent::LevelParticles { kind, at, spread, speed, count } => {
                    if let Some(t) = particle(kind) {
                        for _ in 0..count.min(16) {
                            let r = &mut self.random;
                            let p = [at[0] + r.next_gaussian() * spread[0], at[1] + r.next_gaussian() * spread[1], at[2] + r.next_gaussian() * spread[2]];
                            let v = [r.next_gaussian() * speed, r.next_gaussian() * speed, r.next_gaussian() * speed];
                            out.particles.push((t, p, v));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// `PiglinAi.stopHoldingOffHandItem` after admiring (game/piglins.rs
    /// `finish_admiring`): a gold ingot buys a roll of the bartering table
    /// (a baby's gives the ingot back), thrown toward the player when within
    /// 16, else somewhere nearby (`BehaviorUtils.throwItem`); any other loved
    /// item it took is kept (into its inventory, or dropped when full).
    fn finish_admiring(&mut self, mob: u32, env: &mut Env, out: &mut Outcome) {
        use horizon_motion_core::items::ItemStack;
        let Some(i) = self.list.iter().position(|m| m.id == mob) else { return };
        let Some(item) = self.list[i].extra.off_hand.take() else { return };
        let m = &self.list[i];
        let from = [m.position.x, m.position.y + 1.3, m.position.z];
        if &*item != "minecraft:gold_ingot" {
            let m = &mut self.list[i];
            if m.extra.inventory.len() < 8 {
                m.extra.inventory.push(ItemStack::new(&item, 1));
            } else {
                out.thrown.push((ItemStack::new(&item, 1), from, [0.0, 0.1, 0.0]));
            }
            return;
        }
        let baby = m.is_baby();
        let at = m.position;
        let items = if baby {
            vec![ItemStack::new(&item, 1)]
        } else {
            let mut level = std::mem::replace(&mut self.random, LegacyRandom::new(0));
            let rolled = self.loot.as_mut().map(|l| l.roll_stacks("minecraft:gameplay/piglin_bartering", &mut level)).unwrap_or_default();
            self.random = level;
            rolled
        };
        let p = env.player.motion.position;
        let near = !env.player.motion.health.dead_or_dying() && at.distance_squared(p) < 256.0;
        for stack in items {
            let to = if near {
                [p.x, p.y + 1.0, p.z]
            } else {
                let r = &mut self.random;
                [from[0] + f64::from(r.next_float() * 8.0 - 4.0), from[1], from[2] + f64::from(r.next_float() * 8.0 - 4.0)]
            };
            let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
            let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-6);
            out.thrown.push((stack, from, [d[0] / len * 0.3, d[1] / len * 0.3 + 0.1, d[2] / len * 0.3]));
        }
    }

    /// `PiglinAi.mobInteract` / game/piglins.rs `give_piglin`: an adult piglin
    /// not busy admiring takes a gold ingot from the hand and admires it.
    pub fn give_piglin(&mut self, index: usize, item: &str) -> bool {
        let m = &self.list[index];
        if m.species() != Species::Piglin || m.is_baby() || m.extra.using_item > 0 || m.extra.piglin.seen_admire > 0 || m.extra.piglin.admire_disabled > 0 || item != "minecraft:gold_ingot" {
            return false;
        }
        self.start_admiring(index, item);
        true
    }
    fn start_admiring(&mut self, index: usize, item: &str) {
        let m = &mut self.list[index];
        m.extra.piglin.seen_admire = 0;
        m.extra.off_hand = Some(item.into());
        m.extra.using_item = horizon_motion_core::mobs::piglin::ADMIRE;
        m.extra.point = None;
        m.nav_stop();
    }

    /// game/piglins.rs `piglin_pickups` over the dropped items `items` (id,
    /// position, pickup delay): an adult piglin not admiring sees the nearest
    /// wanted one within 32 (`StartAdmiringItemIfSeen`), walks to one within
    /// 9 and, beside it, takes it: a loved item (gold) is admired. Here only
    /// the loved items count (the gear and food rules are left out). Returns
    /// the items taken (their index, how many).
    pub fn piglin_pickups(&mut self, items: &[(Arc<str>, [f64; 3], i32, u32)]) -> Vec<(usize, u32)> {
        let mut taken = Vec::new();
        let loved = |id: &str| self.uses.tags.get("minecraft:piglin_loved").is_some_and(|t| t.contains(id));
        let wanted: Vec<bool> = items.iter().map(|(id, ..)| loved(id)).collect();
        for i in 0..self.list.len() {
            let m = &self.list[i];
            if m.species() != Species::Piglin || !m.alive() || m.is_baby() || m.extra.using_item > 0 {
                continue;
            }
            let pos = m.position;
            let nearest = items
                .iter()
                .enumerate()
                .filter(|(j, _)| wanted[*j] && !taken.iter().any(|(t, _)| t == j))
                .map(|(j, (_, at, _, _))| (j, (at[0] - pos.x).powi(2) + (at[1] - pos.y).powi(2) + (at[2] - pos.z).powi(2)))
                .filter(|(_, d)| *d < 32.0 * 32.0)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            let holding = self.list[i].extra.off_hand.is_some();
            self.list[i].extra.piglin.admire_seen(holding, nearest.map(|n| n.1), nearest.is_some());
            let Some((j, d)) = nearest.filter(|n| n.1 <= 81.0) else {
                self.list[i].extra.point = None;
                continue;
            };
            let (id, at, delay, count) = &items[j];
            let close = (at[0] - pos.x).abs() <= 1.3 && (at[2] - pos.z).abs() <= 1.3 && (at[1] - pos.y).abs() <= 1.0;
            let _ = d;
            if !close || *delay > 0 {
                self.list[i].extra.point = Some(*at);
                continue;
            }
            // nuggets come whole, anything else one at a time
            let n = if &**id == "minecraft:gold_nugget" { *count } else { 1 };
            taken.push((j, n));
            self.list[i].nav_stop();
            self.start_admiring(i, id);
        }
        taken
    }

    /// `hurt_player_from`: the player hurt by a mob at `from` (knocked back
    /// away from it, 0.4); whether it hurt.
    fn hurt_player(&mut self, env: &mut Env, amount: f32, from: Option<[f64; 3]>, damage_type: &str) -> bool {
        if env.creative {
            return false;
        }
        let attacker = from.and_then(|from| {
            self.list
                .iter()
                .filter(|m| m.alive())
                .min_by(|a, b| {
                    let d = |m: &Mob| (m.position.x - from[0]).powi(2) + (m.position.z - from[2]).powi(2);
                    d(a).total_cmp(&d(b))
                })
                .map(|m| m.id)
        });
        // the death message's killer (`CombatEntry.attacker`)
        env.player.attacker = attacker.and_then(|a| self.list.iter().find(|m| m.id == a)).map(|m| m.kind.id.clone());
        let Some(outcome) = env.player.hurt_caused_by(damage_type, amount, attacker.is_some(), attacker.map_or(0, |a| a as i32)) else {
            return false;
        };
        if outcome.hurt {
            if let Some(a) = attacker {
                self.player_hurt_by = Some((Who::Mob(a), self.game_time));
            }
            if outcome.knockback {
                let p = &env.player.motion;
                let (xd, zd) = from.map_or((0.0, 0.0), |f| (f[0] - p.position.x, f[2] - p.position.z));
                let yaw = p.yaw;
                env.player.motion.health.indicate_damage(xd, zd, yaw);
                self.knock_back_player(env, f64::from(0.4_f32), xd, zd);
            }
        }
        outcome.hurt
    }
    /// `knock_back_player`: pushed `power` away from (`xd`, `zd`), less the
    /// knockback resistance, and up only from the ground.
    fn knock_back_player(&mut self, env: &mut Env, power: f64, mut xd: f64, mut zd: f64) {
        let p = &mut env.player.motion;
        let resistance = p.attribute("minecraft:knockback_resistance").unwrap_or(0.0);
        let power = power * (1.0 - resistance);
        if power <= 0.0 {
            return;
        }
        while xd * xd + zd * zd < f64::from(1.0e-5_f32) {
            let r = &mut self.random;
            xd = (r.next_double() - r.next_double()) * 0.01;
            zd = (r.next_double() - r.next_double()) * 0.01;
        }
        let l = (xd * xd + zd * zd).sqrt();
        let v = p.velocity;
        p.velocity = Vec3::new(v.x / 2.0 - xd / l * power, if p.ground.on_ground { (v.y / 2.0 + power).min(0.4) } else { v.y }, v.z / 2.0 - zd / l * power);
    }

    /// `spawn_natural` (game/natural_spawning.rs): the spawn state over the
    /// mobs, the categories under their caps (creatures every 400 ticks),
    /// then `spawnForChunk` in the shuffled chunks around the player.
    fn spawn_natural(&mut self, env: &Env, tables: &crate::player::MobTables, view: &PlayerView, pending: &mut Vec<Mob>) {
        let mut random = std::mem::replace(&mut self.random, LegacyRandom::new(0));
        let w = self.mob_world(env, tables, Some(view.clone()));
        let (pcx, pcz) = ((view.position.x.floor() as i32) >> 4, (view.position.z.floor() as i32) >> 4);
        // ChunkMap.collectSpawningChunks: within 8 chunks, ticking and
        // within 128 blocks of the player
        let mut candidates = Vec::new();
        let mut count = 0;
        let simulation = env.simulation.max(1);
        for dx in -8..=8 {
            for dz in -8..=8 {
                let (cx, cz) = (pcx + dx, pcz + dz);
                // the spawn tracker's chunks (`getNaturalSpawnChunkCount`): those
                // loaded within 8 of the player. Vanilla holds most of the 289
                // there; here a few dozen, and the caps (70 monsters per 289)
                // shrink with them: the same density, not 70 in a small area
                if tables.world.chunks.contains_key(&(cx, cz)) {
                    count += 1;
                }
                let (x, z) = (f64::from(cx * 16 + 8) - view.position.x, f64::from(cz * 16 + 8) - view.position.z);
                if dx.abs() <= simulation && dz.abs() <= simulation && tables.world.chunks.contains_key(&(cx, cz)) && x * x + z * z < 16384.0 {
                    candidates.push((cx, cz));
                }
            }
        }
        // Performance's Mobs: the caps' chunk count scaled (fewer of each kind)
        let count = count * self.cap_quarters as i32 / 4;
        let level = SpawnWorld {
            w,
            mobs: &self.list,
            types: &self.types,
            player: Some((view.position, view.bounds, view.alive, view.creative)),
            nearest: vec![[view.position.x, view.position.y, view.position.z]],
            pending: Default::default(),
            structures: StructureSpawns::default(),
        };
        let counted: Vec<Counted> = self
            .list
            .iter()
            .map(|m| Counted {
                entity: &m.kind.id,
                category: Category::from_name(&m.kind.category),
                block: [m.position.x.floor() as i32, m.position.y.floor() as i32, m.position.z.floor() as i32],
                is_mob: true,
                persistent: m.persistent || horizon_motion_core::mobs::ai::requires_custom_persistence(m),
            })
            .collect();
        let players = vec![SpawnPlayer { position: [view.position.x, view.position.y, view.position.z], spectator: false }];
        let mut state = SpawnState::new(&level, count, players, &counted, |cx, cz| tables.world.chunks.contains_key(&(cx, cz)));
        let categories = state.filtered_categories(self.difficulty > 0 && self.spawn_monsters, self.game_time % 400 == 0);
        // Util.shuffle
        for i in (1..candidates.len()).rev() {
            let j = random.next_int_bound(i as i32 + 1).unwrap_or(0) as usize;
            candidates.swap(i, j);
        }
        if !categories.is_empty() {
            let mut made: Vec<(String, [f64; 3], f32)> = Vec::new();
            for chunk in candidates {
                let mut spawn = |l: &SpawnWorld, r: &SpawnRequest| {
                    let (_, width, height, _) = l.mob_type(r.entity)?;
                    let [x, y, z] = r.position;
                    let bounds = spawn_selection::spawn_box(x, y, z, width, height);
                    l.pending.borrow_mut().push(bounds);
                    made.push((r.entity.to_string(), r.position, r.yaw));
                    Some(Spawned { bounds, school: true })
                };
                spawn_selection::spawn_for_chunk(&level, &mut random, &mut state, &categories, chunk, &mut spawn, &mut |_| {});
            }
            drop(level);
            // straight into the list's reserved room, as many as fit (each
            // is ~4.3 KB: a list of a big round once doubled to 139 KB)
            let _ = &pending;
            for (entity, at, yaw) in made {
                if self.full() {
                    break;
                }
                let facts = self.biome_facts(tables.world, env.biomes, at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
                if let Some(m) = self.make_mob(&entity, at, yaw, false, &facts) {
                    self.list.push(m);
                }
            }
        }
        self.random = random;
    }

    /// `spawn_generation_creatures`: the animals a newly made chunk starts
    /// with (`spawnMobsForChunkGeneration`, from the biome at its corner
    /// column's top, with the chunk's decoration-seeded random).
    pub fn spawn_generation_creatures(&mut self, env: &Env, cx: i32, cz: i32) {
        let tables = env.player.mob_tables();
        if !tables.world.chunks.contains_key(&(cx, cz)) {
            return;
        }
        let view = self.player_view(env);
        let w = self.mob_world(env, &tables, Some(view.clone()));
        let level = SpawnWorld {
            w,
            mobs: &self.list,
            types: &self.types,
            player: Some((view.position, view.bounds, view.alive, view.creative)),
            nearest: vec![[view.position.x, view.position.y, view.position.z]],
            pending: Default::default(),
            structures: StructureSpawns::default(),
        };
        let mut random = horizon_core::random::WorldgenRandom::new(LegacyRandom::new(0));
        random.set_decoration_seed(self.seed, cx * 16, cz * 16);
        let mut region = LegacyRandom::new(self.seed ^ (i64::from(cx) * 341_873_128_712 + i64::from(cz) * 132_897_987_541));
        let source = [cx * 16, level.max_y(), cz * 16];
        let mut made: Vec<(String, [f64; 3], f32)> = Vec::new();
        let mut spawn = |l: &SpawnWorld, r: &SpawnRequest, _: &mut LegacyRandom| {
            let Some((_, width, height, _)) = l.mob_type(r.entity) else { return false };
            let [x, y, z] = r.position;
            l.pending.borrow_mut().push(spawn_selection::spawn_box(x, y, z, width, height));
            made.push((r.entity.to_string(), r.position, r.yaw));
            true
        };
        spawn_selection::spawn_mobs_for_chunk_generation(&level, source, (cx, cz), &mut random, &mut region, &mut spawn, &mut |_| {});
        drop(level);
        for (entity, at, yaw) in made {
            let facts = self.biome_facts(tables.world, env.biomes, at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
            // generation's mobs are kept (`setPersistenceRequired`)
            if let Some(m) = self.make_mob(&entity, at, yaw, true, &facts) {
                self.list.push(m);
            }
        }
    }

    /// A mob of `kind`, finalized (`finalize_spawned`), not yet in the list.
    fn make_mob(&mut self, kind: &str, at: [f64; 3], yaw: f32, persistent: bool, facts: &BiomeFacts) -> Option<Mob> {
        let t = self.types.get(kind)?;
        self.next_id += 1;
        let mut mob = Mob::new(self.next_id, t, Vec3::new(at[0], at[1], at[2]), yaw);
        mob.persistent = persistent;
        let difficulty = self.local_difficulty();
        spawning::finalize(&mut mob, facts, &difficulty);
        horizon_motion_core::mobs::raider::finalize(&mut mob, horizon_motion_core::mobs::raider::Reason::Natural);
        let halloween = horizon_motion_core::mobs::finalize::is_halloween();
        let mut random = mob.random.clone();
        horizon_motion_core::mobs::finalize::halloween_head(&mut mob, &mut random, halloween);
        mob.random = random;
        Some(mob)
    }

    /// The mob the player's crosshair is on (`mob_hit`): index and distance.
    pub fn picked(&self, eye: [f64; 3], dir: [f64; 3], reach: f64) -> Option<(usize, f64)> {
        let mut best: Option<(usize, f64)> = None;
        for (i, m) in self.list.iter().enumerate() {
            if m.removed {
                continue;
            }
            if let Some(t) = ray_box(eye, dir, reach, m.bounds())
                && best.is_none_or(|b| t < b.1)
            {
                best = Some((i, t));
            }
        }
        best
    }

    /// `Player.attack` on the mob at `index` (`attack_mob`): the held weapon's
    /// damage scaled by the attack strength, the critical hit, the hurt and
    /// the knockback. `ticks`: ticks since the last attack.
    pub fn attack(&mut self, index: usize, env: &mut Env, ticks: i32) -> bool {
        let (damage, speed) = self.weapon(env.held.as_deref());
        // Player.getAttackStrengthScale(0.5)
        let delay = horizon_motion_core::attack_strength::delay(speed);
        let scale = ((ticks as f32 + 0.5) / delay).clamp(0.0, 1.0);
        let mut amount = damage * (0.2 + scale * scale * 0.8);
        let p = &env.player.motion;
        // Player.canCriticalAttack
        let crit = scale > 0.9 && !p.ground.on_ground && p.fall_distance > 0.0 && !p.fluids.was_touching_water && !p.sprinting;
        if crit {
            amount *= 1.5;
        }
        // the weapon's enchantments (`minecraft:damage` effects, scaled by the
        // attack strength): Sharpness 0.5 a level + 0.5; Smite and Bane of
        // Arthropods 2.5 a level on `#sensitive_to_smite` /
        // `#sensitive_to_bane_of_arthropods`
        let level = |id: &str| env.held_enchants.iter().find(|(e, _)| &**e == id).map_or(0, |(_, l)| *l);
        let kind = self.list[index].kind.id.to_string();
        let tagged = |tag: &str| self.data.entity_tags.get(tag).is_some_and(|t| t.contains(&kind));
        let mut bonus = 0.0f32;
        let sharpness = level("minecraft:sharpness");
        if sharpness > 0 {
            bonus += 0.5 * sharpness as f32 + 0.5;
        }
        let smite = level("minecraft:smite");
        if smite > 0 && tagged("minecraft:sensitive_to_smite") {
            bonus += 2.5 * smite as f32;
        }
        let bane = level("minecraft:bane_of_arthropods");
        if bane > 0 && tagged("minecraft:sensitive_to_bane_of_arthropods") {
            bonus += 2.5 * bane as f32;
        }
        amount += bonus * scale;
        let (knockback_level, fire_aspect) = (level("minecraft:knockback"), level("minecraft:fire_aspect"));
        let from = [p.position.x, p.position.y, p.position.z];
        let sprinting = p.sprinting;
        let (yaw, pitch) = (p.yaw, p.pitch);
        let eye = env.player.eye();
        let look = horizon_world::view_direction::view_vector(pitch, yaw);
        let m = &mut self.list[index];
        let old = m.health;
        m.attacker_aim = Some(horizon_motion_core::mobs::Aim { eye, look: [look.x, look.y, look.z], feet: from });
        let landed = m.damage_with(amount, Damage::player(from), None);
        if landed {
            self.damage_dealt += amount;
        }
        m.attacker_aim = None;
        self.player_last_hurt = Some((m.id, self.game_time));
        if landed {
            // Fire Aspect: alight 4 seconds a level
            if fire_aspect > 0 {
                m.ignite_for_ticks(80 * fire_aspect as i32);
            }
            let (knockback, _) = horizon_motion_core::attack_strength::extra_knockback(knockback_level as f32, scale, sprinting);
            if knockback > 0.0 {
                use horizon_core::geometry::trig;
                let y = f64::from(yaw * trig::DEG_TO_RAD);
                m.knockback(f64::from(knockback), f64::from(trig::sin(y)), -f64::from(trig::cos(y)));
                let _ = env.player.set_sprinting(false);
            }
            self.player_hurt_mob.insert(m.id, ());
            let _ = old;
        }
        landed
    }
    /// The held item's attack damage and attack speed attributes (the
    /// player's bases, 1 and 4, plus the item's modifiers).
    pub(crate) fn weapon(&self, held: Option<&str>) -> (f32, f64) {
        let (d, s) = held.and_then(|h| self.weapons.get(h)).copied().unwrap_or((0.0, 0.0));
        (1.0 + d, horizon_motion_core::attack_strength::BASE_ATTACK_SPEED + f64::from(s))
    }
}

/// `LivingEntity.makePoofParticles`: twenty poofs about the body.
fn poof(r: &mut LegacyRandom, m: &Mob) -> Vec<(horizon_render_core::particles::ParticleType, [f64; 3], [f64; 3])> {
    let (w, h) = (f64::from(m.width()), f64::from(m.height()));
    (0..20)
        .map(|_| {
            let (xa, ya, za) = (r.next_gaussian() * 0.02, r.next_gaussian() * 0.02, r.next_gaussian() * 0.02);
            let x = m.position.x + w * (2.0 * r.next_double() - 1.0) - xa * 10.0;
            let y = m.position.y + h * r.next_double() - ya * 10.0;
            let z = m.position.z + w * (2.0 * r.next_double() - 1.0) - za * 10.0;
            (horizon_render_core::particles::ParticleType::Poof, [x, y, z], [xa, ya, za])
        })
        .collect()
}
/// A particle type by its id (`minecraft:smoke`).
fn particle(kind: &str) -> Option<horizon_render_core::particles::ParticleType> {
    horizon_render_core::particles::ParticleType::from_name(kind)
}
/// Where the ray from `eye` along `dir` first enters `b`, within `reach`.
fn ray_box(eye: [f64; 3], dir: [f64; 3], reach: f64, b: Aabb) -> Option<f64> {
    let (lo, hi) = (b.min_position(), b.max_position());
    let (lo, hi) = ([lo.x, lo.y, lo.z], [hi.x, hi.y, hi.z]);
    let (mut t0, mut t1) = (0.0f64, reach);
    for a in 0..3 {
        if dir[a].abs() < 1e-12 {
            if eye[a] < lo[a] || eye[a] > hi[a] {
                return None;
            }
            continue;
        }
        let (mut ta, mut tb) = ((lo[a] - eye[a]) / dir[a], (hi[a] - eye[a]) / dir[a]);
        if ta > tb {
            std::mem::swap(&mut ta, &mut tb);
        }
        t0 = t0.max(ta);
        t1 = t1.min(tb);
        if t0 > t1 {
            return None;
        }
    }
    Some(t0)
}

/// The world's mobs on disk: a chunk store (`store.rs`) in the save folder
/// whose records are each chunk's entities as vanilla's NBT (`entity_nbt`'s
/// `mob_to_nbt`), written when the chunk is let go or the world saved. A
/// chunk with a record has been seen (its animals made once, as
/// `spawnOriginalMobs` makes them only for a new chunk).
pub const ENTITIES_FILE: &str = "entities.tns";

impl Mobs {
    /// The save folder's entity store (made when there is none).
    pub fn open_store(&mut self, dir: &Path) {
        let path = dir.join(ENTITIES_FILE);
        self.store = if crate::store::is_store(&path) { crate::store::Store::open(&path).ok() } else { crate::store::Store::create(&path, [0, 0], Vec::new()).ok() };
    }

    /// A chunk came in: its mobs read back, or for a chunk never seen the
    /// animals it starts with (`spawn_generation_creatures`).
    pub fn chunk_loaded(&mut self, env: &Env, x: i32, z: i32) {
        if let Some(h) = self.heads.as_mut() {
            h.chunk_loaded(&env.player.world, x, z);
        }
        let bytes = match self.store.as_ref() {
            Some(s) if s.has(x, z) => s.get_bytes(x, z).ok().flatten(),
            Some(_) => None,
            None => return,
        };
        match bytes {
            Some(b) => self.read_chunk(&b, Some(env.player.registry())),
            None => {
                self.spawn_generation_creatures(env, x, z);
                // seen now: a record, so the animals are not made again
                self.write_chunk(x, z, false, Some(env.player.registry()));
            }
        }
    }

    /// A chunk let go: its mobs written to the store and dropped.
    pub fn chunk_unloaded(&mut self, x: i32, z: i32, registry: Option<&horizon_world::registry::BlockRegistry>) {
        if let Some(h) = self.heads.as_mut() {
            h.chunk_unloaded(x, z);
        }
        self.write_chunk(x, z, true, registry);
        self.types.release_unused();
    }

    /// Every loaded chunk's mobs written (saving the world).
    pub fn save_all(&mut self, chunks: impl Iterator<Item = (i32, i32)>, registry: Option<&horizon_world::registry::BlockRegistry>) {
        for (x, z) in chunks {
            self.write_chunk(x, z, false, registry);
        }
        if let Some(s) = self.store.as_mut() {
            let _ = s.compact();
        }
    }

    /// The chunk's mobs (those standing in it) as its record; `remove`:
    /// out of the list too.
    fn write_chunk(&mut self, x: i32, z: i32, remove: bool, registry: Option<&horizon_world::registry::BlockRegistry>) {
        use horizon_world::nbt::{Compound, NamedTag, Tag};
        if self.store.is_none() {
            return;
        }
        let inside = |m: &Mob| (m.position.x.floor() as i32).div_euclid(16) == x && (m.position.z.floor() as i32).div_euclid(16) == z;
        let mut list = Vec::new();
        for m in self.list.iter().filter(|m| inside(m) && m.alive() && !m.removed) {
            let uuid = [self.seed as i32, (self.seed >> 32) as i32, 0x4D4F_4253, m.id as i32];
            list.push(horizon_motion_core::entity_nbt::mob_to_nbt(m, uuid, None, registry));
        }
        if remove {
            self.list.retain(|m| !inside(m));
        }
        let mut root = Compound::new();
        root.insert("Entities".into(), Tag::List(list));
        let named = NamedTag { name: Default::default(), tag: Tag::Compound(root) };
        if let Ok(bytes) = horizon_world::nbt::write_named(&named, Default::default())
            && let Some(s) = self.store.as_mut()
        {
            let _ = s.put_bytes(x, z, 0, &bytes);
        }
    }

    /// A chunk record's mobs into the list (each with a new id).
    fn read_chunk(&mut self, bytes: &[u8], registry: Option<&horizon_world::registry::BlockRegistry>) {
        use horizon_world::nbt::Tag;
        let Ok((named, _)) = horizon_world::nbt::read_named(bytes, Default::default()) else { return };
        let Some(Tag::List(list)) = named.tag.get("Entities").cloned() else { return };
        for tag in list {
            let Some(id) = tag.get("id").and_then(|t| match t {
                Tag::String(s) => Some(s.to_string_lossy().to_string()),
                _ => None,
            }) else {
                continue;
            };
            let Some(kind) = self.types.get(&id) else { continue };
            let mut types = HashMap::with_capacity(1);
            types.insert(id, kind);
            self.next_id += 1;
            if let Some(m) = horizon_motion_core::entity_nbt::mob_from_nbt(&tag, &types, self.next_id, registry) {
                self.list.push(m);
            }
        }
    }
}

impl Mobs {
    /// `SpawnEggItem`: a mob of `kind` (`minecraft:pig` from `pig_spawn_egg`)
    /// that is not persistent (`spawn_mob_spawned`).
    pub fn spawn_from_egg(&mut self, kind: &str, at: [f64; 3], facts: &BiomeFacts) -> Option<u32> {
        let id = self.spawn(kind, at, true, facts)?;
        if let Some(m) = self.list.iter_mut().find(|m| m.id == id) {
            m.persistent = false;
        }
        Some(id)
    }

    /// An arrow's hit on `who` (`projectile_hit`'s arrow branch): the
    /// arrow's damage to the mob or the player; whether it hurt.
    pub fn arrow_hit(&mut self, a: &mut horizon_motion_core::projectiles::Projectile, who: Who, player: &mut crate::player::Player, creative: bool) -> bool {
        let mut state = a.arrow.take();
        let amount = match state.as_mut() {
            Some(s) => a.arrow_damage(&mut s.random),
            None => a.arrow_damage(&mut self.random),
        } + a.bonus.damage;
        a.arrow = state;
        let from = [a.previous.x, a.previous.y, a.previous.z];
        match who {
            Who::Player => {
                if creative {
                    return false;
                }
                let attacker = match a.owner {
                    Some(Who::Mob(id)) => Some(id),
                    _ => None,
                };
                let Some(o) = player.hurt_caused_by("minecraft:arrow", amount, attacker.is_some(), attacker.map_or(0, |i| i as i32)) else { return false };
                if o.hurt && o.knockback {
                    let p = &player.motion;
                    let (xd, zd) = (from[0] - p.position.x, from[2] - p.position.z);
                    let l = (xd * xd + zd * zd).sqrt().max(1e-4);
                    let v = p.velocity;
                    let ground = p.ground.on_ground;
                    player.motion.velocity = Vec3::new(v.x / 2.0 - xd / l * 0.4, if ground { (v.y / 2.0 + 0.4).min(0.4) } else { v.y }, v.z / 2.0 - zd / l * 0.4);
                }
                o.hurt
            }
            Who::Mob(id) => {
                let source = Damage { kind: horizon_motion_core::mobs::DamageKind::Arrow, attacker: a.owner, from: Some(from) };
                let Some(m) = self.list.iter_mut().find(|m| m.id == id) else { return false };
                let hurt = m.damage_projectile(amount, source, None, [a.velocity.x, a.velocity.z]);
                if a.owner == Some(Who::Player) {
                    self.player_hurt_mob.insert(id, ());
                }
                hurt
            }
        }
    }

    /// `ServerExplosion.hurtEntities` on the mobs: within twice the radius,
    /// the damage by distance and how much of the body the blast sees, and
    /// the push away from the centre.
    pub fn explosion(&mut self, centre: [f64; 3], radius: f32, occludes: &dyn Fn([i32; 3]) -> bool) {
        let r2 = f64::from(radius) * 2.0;
        for m in &mut self.list {
            if !m.alive() {
                continue;
            }
            let dist = m.distance_to(centre) / r2;
            if dist > 1.0 {
                continue;
            }
            let (dx, dy, dz) = (m.position.x - centre[0], m.position.y + m.eye_height() - centre[1], m.position.z - centre[2]);
            let len = (dx * dx + dy * dy + dz * dz).sqrt();
            if len == 0.0 {
                continue;
            }
            let b = m.bounds();
            let (lo, hi) = (b.min_position(), b.max_position());
            let seen = f64::from(crate::tnt::seen_percent(centre, [lo.x, lo.y, lo.z], [hi.x, hi.y, hi.z], occludes));
            let impact = (1.0 - dist) * seen;
            let damage = ((impact * impact + impact) / 2.0 * 7.0 * r2 + 1.0) as f32;
            m.damage(damage, Damage::of(horizon_motion_core::mobs::DamageKind::Explosion));
            let push = impact * (1.0 - m.attrs.knockback_resistance);
            m.velocity = Vec3::new(m.velocity.x + dx / len * push, m.velocity.y + dy / len * push, m.velocity.z + dz / len * push);
        }
    }
}

impl Mobs {
    /// The particles the mobs have asked for so far, by type (tests).
    pub fn particle_counts(&self) -> std::collections::BTreeMap<String, u32> {
        self.particle_counts.clone()
    }
}
