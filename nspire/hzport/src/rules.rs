//! The game rules (`GameRules`, horizon-client-core's table of vanilla's 58,
//! kept in the world's `data/minecraft/game_rules.dat`), and what they
//! change in the port: the block simulation's rules (`horizon_world::level::
//! GameRules`: water/lava sources, random tick speed, block drops, mob
//! griefing, fire spread, vines), the player's damage and regeneration
//! (`health_rules`), and the port's own checks (keep inventory, drops, TNT,
//! spawners, mob spawning, immediate respawn, portal delays).
pub use horizon_client_core::gamerules::{GameRules, RULES, Rule, Value};

/// The block simulation's view of `r` (game/chat.rs `level_rules`).
pub fn level_rules(r: &GameRules) -> horizon_world::level::GameRules {
    horizon_world::level::GameRules {
        water_source_conversion: r.bool("water_source_conversion"),
        lava_source_conversion: r.bool("lava_source_conversion"),
        random_tick_speed: r.int("random_tick_speed"),
        block_drops: r.bool("block_drops"),
        mob_griefing: r.bool("mob_griefing"),
        max_snow_accumulation_height: r.int("max_snow_accumulation_height"),
        spawn_mobs: r.bool("spawn_mobs"),
        spawn_monsters: r.bool("spawn_monsters"),
        fire_spread_radius_around_player: r.int("fire_spread_radius_around_player"),
        spread_vines: r.bool("spread_vines"),
    }
}

/// The rules mirrored in the player's world (`sync_rules`): natural
/// regeneration and the damage types the player is immune to.
pub fn sync_player(r: &GameRules, player: &mut crate::player::Player) {
    let h = &mut player.world.health_rules;
    h.natural_regeneration = r.bool("natural_health_regeneration");
    h.drowning_damage = r.bool("drowning_damage");
    h.fall_damage = r.bool("fall_damage");
    h.fire_damage = r.bool("fire_damage");
    h.freeze_damage = r.bool("freeze_damage");
}

/// The translation key of a rule's name and of a category.
pub fn name_key(r: &Rule) -> String {
    format!("gamerule.minecraft.{}", r.name)
}

/// The rules the language file still names by their old (camelCase) ids.
const OLD_NAMES: [(&str, &str); 26] = [
    ("advance_time", "doDaylightCycle"),
    ("advance_weather", "doWeatherCycle"),
    ("block_drops", "doTileDrops"),
    ("command_blocks_work", "commandBlocksEnabled"),
    ("entity_drops", "doEntityDrops"),
    ("immediate_respawn", "doImmediateRespawn"),
    ("limited_crafting", "doLimitedCrafting"),
    ("max_block_modifications", "commandModificationBlockLimit"),
    ("max_command_forks", "maxCommandForkCount"),
    ("max_command_sequence_length", "maxCommandChainLength"),
    ("max_snow_accumulation_height", "snowAccumulationHeight"),
    ("mob_drops", "doMobLoot"),
    ("natural_health_regeneration", "naturalRegeneration"),
    ("respawn_radius", "spawnRadius"),
    ("show_advancement_messages", "announceAdvancements"),
    ("spawner_blocks_work", "spawnerBlocksEnabled"),
    ("spawn_mobs", "doMobSpawning"),
    ("spawn_patrols", "doPatrolSpawning"),
    ("spawn_phantoms", "doInsomnia"),
    ("spawn_wandering_traders", "doTraderSpawning"),
    ("spawn_wardens", "doWardenSpawning"),
    ("spread_vines", "doVinesSpread"),
    ("fire_spread_radius_around_player", "allowFireTicksAwayFromPlayer"),
    ("elytra_movement_check", "disableElytraMovementCheck"),
    ("player_movement_check", "disablePlayerMovementCheck"),
    ("raids", "disableRaids"),
];

/// A rule's name as the game shows it (`gamerule.minecraft.<id>`, else
/// the language file's older key, else the id).
pub fn label(r: &Rule) -> String {
    use horizon_render_core::lang;
    let key = name_key(r);
    if lang::has(&key) {
        return lang::get(&key);
    }
    let old = OLD_NAMES.iter().find(|(n, _)| *n == r.name).map(|(_, o)| o.to_string()).unwrap_or_else(|| {
        // snake_case to camelCase
        let mut out = String::new();
        let mut up = false;
        for c in r.name.chars() {
            if c == '_' {
                up = true;
            } else if up {
                out.extend(c.to_uppercase());
                up = false;
            } else {
                out.push(c);
            }
        }
        out
    });
    let key = format!("gamerule.{old}");
    if lang::has(&key) { lang::get(&key) } else { r.name.to_string() }
}
/// (the language table holds them under `gamerule.category.minecraft.<c>`)
pub fn category_key(c: &str) -> String {
    use horizon_render_core::lang;
    let key = format!("gamerule.category.minecraft.{c}");
    if lang::has(&key) { key } else { format!("gamerule.category.{c}") }
}

/// The categories in the order `AbstractGameRulesScreen` shows them.
pub const CATEGORIES: [&str; 7] = ["player", "mobs", "spawning", "drops", "updates", "chat", "misc"];
