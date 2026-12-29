//! Using the held item on a mob: game/creatures.rs `interact_mob` (and
//! `interact_shear_mob`, `entity_event_particles`, `breed`) for what the
//! port has. Taming (wolves with bones, cats with fish, parrots with seeds),
//! sitting, healing and dyeing pets; breeding and growing animals with
//! their food; milking cows and goats, a mooshroom's stew and shearing it;
//! shearing sheep, snow golems and bogged; dyeing sheep; repairing iron
//! golems; lighting creepers; feeding dolphins, tadpoles, bees and ocelots.
//! (Name tags, leads, buckets of fish, trading, riding and the other
//! special mobs' own uses are not in the port.)
use crate::mobs::{Env, Mobs, Outcome};
use horizon_core::random::{LegacyRandom, RandomSource};
use horizon_motion_core::mobs::{Damage, Species, ai, tame};

/// What a use did, for the caller to carry out on the inventory.
#[derive(Default, Debug)]
pub struct Used {
    /// the mob took the click (no block or item use after it)
    pub handled: bool,
    /// one of the held stack used up (not in creative)
    pub consume: bool,
    /// an item given back for it (a bucket of milk, a bowl of stew)
    pub give: Option<&'static str>,
    /// the held tool takes a point of wear
    pub wear: bool,
    /// the arm swings
    pub swing: bool,
}

/// `DyeColor`'s names by id.
const DYES: [&str; 16] = ["white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "light_gray", "cyan", "purple", "blue", "brown", "green", "red", "black"];
fn dye_of(item: &str) -> Option<u8> {
    let name = item.strip_prefix("minecraft:")?.strip_suffix("_dye")?;
    DYES.iter().position(|d| *d == name).map(|c| c as u8)
}

impl Mobs {
    /// The particles an entity event shows (`entity_event_particles`:
    /// event 6 smoke, 7 and 18 hearts, 40/41 an ocelot's trust).
    pub fn event_particles(&mut self, id: u32, event: u8, out: &mut Outcome) {
        let Some(m) = self.list.iter().find(|m| m.id == id) else { return };
        let Some((kind, burst)) = horizon_render_core::particles::entity_event_burst(&m.kind.id, event) else { return };
        let Some(ty) = horizon_render_core::particles::ParticleType::from_name(kind) else { return };
        let (feet, w, h) = ([m.position.x, m.position.y, m.position.z], f64::from(m.width()), f64::from(m.height()));
        horizon_render_core::particles::around_self(&mut self.random, feet, w, h, burst, |p, v| out.particles.push((ty, p, v)));
    }

    /// `interact_mob` with `item` held on the mob at `index`.
    pub fn interact(&mut self, index: usize, item: &str, env: &mut Env, out: &mut Outcome, sneaking: bool) -> Used {
        let mut used = Used::default();
        if index >= self.list.len() || !self.list[index].alive() {
            return used;
        }
        // PiglinAi.mobInteract: a gold ingot handed to an adult piglin
        if self.give_piglin(index, item) {
            used.handled = true;
            used.consume = true;
            used.swing = true;
            return used;
        }
        // interact_shear_mob: a snow golem's pumpkin, a bogged's mushrooms
        if item == "minecraft:shears" && !self.list[index].extra.sheared && matches!(self.list[index].species(), Species::SnowGolem | Species::Bogged) {
            let m = &self.list[index];
            let (table, height) = if m.species() == Species::SnowGolem { ("minecraft:shearing/snow_golem", m.eye_height()) } else { ("minecraft:shearing/bogged", f64::from(m.height())) };
            let at = [m.position.x, m.position.y + height, m.position.z];
            self.list[index].extra.sheared = true;
            for (item, count) in self.roll_loot(table) {
                out.items.push((item, count, at));
            }
            used.handled = true;
            used.wear = true;
            used.swing = true;
            return used;
        }
        let tagged = |tag: &str| self.uses.tags.get(tag).is_some_and(|t| t.contains(item));
        let creeper_igniter = tagged("minecraft:creeper_igniters");
        let fish = tagged("minecraft:fishes");
        let parrot_poisonous = tagged("minecraft:parrot_poisonous_food");
        let damageable = self.uses.durability.contains_key(item);
        let nutrition = self.uses.nutrition.get(item).copied();
        let player_feet = [env.player.motion.position.x, env.player.motion.position.y, env.player.motion.position.z];
        let player_eye = env.player.eye();
        let acting = Some(crate::mobs::PLAYER_UUID);
        let mut level = std::mem::replace(&mut self.random, LegacyRandom::new(0));
        let mut particles: Vec<u8> = Vec::new();
        let mut drops: Vec<(String, u32)> = Vec::new();
        let mut spawn_cow: Option<([f64; 3], f32)> = None;
        let m = &mut self.list[index];
        let species = m.species();
        let id = m.id;
        let is_food = m.kind.food.iter().any(|f| &**f == item);
        let feet = [m.position.x, m.position.y, m.position.z];
        let mut handled = true;
        match species {
            Species::Cow | Species::Mooshroom if item == "minecraft:bucket" && !m.is_baby() => {
                used.give = Some("minecraft:milk_bucket");
                used.consume = true;
            }
            // Goat.mobInteract: a bucket on an adult gives milk
            Species::Goat if item == "minecraft:bucket" && !m.is_baby() => {
                used.give = Some("minecraft:milk_bucket");
                used.consume = true;
            }
            // MushroomCow.mobInteract: a bowl gives stew (its flower's
            // suspicious stew is not in the port: plain stew)
            Species::Mooshroom if item == "minecraft:bowl" && !m.is_baby() => {
                used.consume = true;
                used.give = Some(if m.extra.stew_effects.take().is_some() { "minecraft:suspicious_stew" } else { "minecraft:mushroom_stew" });
            }
            Species::Mooshroom if item == "minecraft:shears" && !m.is_baby() => {
                // MushroomCow.shear: becomes a cow and drops five mushrooms
                let mushroom = if m.extra.variant == 1 { "minecraft:brown_mushroom" } else { "minecraft:red_mushroom" };
                drops.push((mushroom.into(), 5));
                m.removed = true;
                spawn_cow = Some((feet, m.yaw));
                used.wear = true;
            }
            Species::Sheep if item == "minecraft:shears" && !m.extra.sheared && !m.is_baby() => {
                m.extra.sheared = true;
                let color = DYES[m.extra.color as usize & 15];
                drops.push((format!("@minecraft:shearing/sheep/{color}"), 0));
                used.wear = true;
            }
            Species::Sheep if dye_of(item).is_some() => {
                if let Some(c) = dye_of(item)
                    && m.extra.color != c
                    && !m.extra.sheared
                {
                    m.extra.color = c;
                    used.consume = true;
                } else {
                    handled = false;
                }
            }
            // Wolf.mobInteract: heal, dye the collar or sit/stand when tame;
            // a bone tames a wild one a third of the time
            Species::Wolf if m.extra.tame && is_food && m.health < m.attrs.max_health => {
                // TamableAnimal.feed(.., 2.0F, 2.0F): twice the nutrition
                let heal = nutrition.map_or(2.0, |n| n as f32 * 2.0);
                m.health = (m.health + heal).min(m.attrs.max_health);
                used.consume = true;
            }
            Species::Wolf if m.extra.tame && m.extra.owner == acting && dye_of(item).is_some_and(|c| c != m.extra.color) => {
                m.extra.color = dye_of(item).unwrap_or(m.extra.color);
                used.consume = true;
            }
            Species::Wolf if m.extra.tame && m.extra.owner == acting && !(is_food && ai::takes_food(m)) => {
                m.extra.sitting = !m.extra.sitting;
                m.ai.jumping = false;
                m.nav_stop();
                m.ai.target = None;
            }
            Species::Wolf if !m.extra.tame && item == "minecraft:bone" && !tame::angry(m) => {
                used.consume = true;
                let tamed = m.random.next_int_bound(3).unwrap_or(1) == 0;
                if tamed {
                    tame::set_tame(m, true);
                    m.extra.owner = acting;
                    m.persistent = true;
                    m.nav_stop();
                    m.ai.target = None;
                    m.extra.sitting = true;
                }
                particles.push(if tamed { 7 } else { 6 });
            }
            // Cat.mobInteract: dye, heal or sit when tame; fish may tame a wild one
            Species::Cat if m.extra.tame && m.extra.owner == acting && dye_of(item).is_some_and(|c| c != m.extra.color) => {
                m.extra.color = dye_of(item).unwrap_or(m.extra.color);
                m.persistent = true;
                used.consume = true;
            }
            Species::Cat if m.extra.tame && m.extra.owner == acting && is_food && m.health < m.attrs.max_health => {
                let heal = nutrition.map_or(1.0, |n| n as f32);
                m.health = (m.health + heal).min(m.attrs.max_health);
                used.consume = true;
            }
            Species::Cat if m.extra.tame && m.extra.owner == acting && !(is_food && ai::takes_food(m)) => {
                m.extra.sitting = !m.extra.sitting;
            }
            // Parrot.mobInteract: the owner makes a tame parrot on the ground sit or stand
            Species::Parrot if m.extra.tame && m.extra.owner == acting && m.on_ground && !parrot_poisonous => {
                m.extra.sitting = !m.extra.sitting;
            }
            Species::Cat if !m.extra.tame && is_food => {
                used.consume = true;
                m.persistent = true;
                let tamed = m.random.next_int_bound(3).unwrap_or(1) == 0;
                if tamed {
                    m.extra.tame = true;
                    m.extra.owner = acting;
                    m.extra.sitting = true;
                }
                particles.push(if tamed { 7 } else { 6 });
            }
            // IronGolem.mobInteract: an iron ingot repairs 25 health
            Species::IronGolem if item == "minecraft:iron_ingot" && m.health < m.attrs.max_health => {
                m.health = (m.health + 25.0).min(m.attrs.max_health);
                used.consume = true;
            }
            Species::Creeper if creeper_igniter => {
                m.extra.flag = true;
                if damageable {
                    used.wear = true;
                } else {
                    used.consume = true;
                }
            }
            // Parrot.mobInteract: a cookie poisons it, then a player attack
            // of Float.MAX_VALUE
            Species::Parrot if parrot_poisonous => {
                used.consume = true;
                m.add_effect("minecraft:poison", 900, 0);
                m.damage(f32::MAX, Damage::player(player_eye));
            }
            // Parrot.mobInteract: its food may tame a wild one (one in ten)
            Species::Parrot if !m.extra.tame && is_food => {
                used.consume = true;
                let tamed = m.random.next_int_bound(10).unwrap_or(1) == 0;
                if tamed {
                    m.extra.tame = true;
                    m.extra.owner = acting;
                }
                particles.push(if tamed { 7 } else { 6 });
            }
            // Dolphin.mobInteract: a fish grows a baby by a tenth, an adult remembers it
            Species::Dolphin if fish => {
                if ai::can_age_up(m) {
                    let secs = ((-m.extra.age / 20) as f32 * 0.1) as i32;
                    ai::age_up(m, secs, true);
                } else {
                    m.extra.flag = true;
                }
                used.consume = true;
            }
            // Tadpole.feed: ages it by a tenth of the time left to be a frog
            Species::Tadpole if is_food && !m.extra.age_locked => {
                used.consume = true;
                let left = 24_000 - m.extra.age;
                m.extra.age += ((left / 20) as f32 * 0.1) as i32 * 20;
            }
            // Bee.mobInteract: a wither rose or an open eyeblossom is eaten for its effect
            Species::Bee if is_food && matches!(item, "minecraft:wither_rose" | "minecraft:open_eyeblossom") => {
                if item == "minecraft:wither_rose" {
                    m.add_effect("minecraft:wither", 40, 0);
                } else {
                    m.add_effect("minecraft:poison", 25, 0);
                }
                used.consume = true;
            }
            // Ocelot.mobInteract: raw fish from within 3 blocks while it comes
            // for the food: one time in three it trusts the player
            Species::Ocelot
                if is_food && !m.extra.trusting && m.ai.goals.is_running("OcelotTemptGoal") && {
                    let d = [player_feet[0] - m.position.x, player_feet[1] - m.position.y, player_feet[2] - m.position.z];
                    d[0] * d[0] + d[1] * d[1] + d[2] * d[2] < 9.0
                } =>
            {
                used.consume = true;
                let trusts = m.random.next_int_bound(3).unwrap_or(1) == 0;
                if trusts {
                    m.extra.trusting = true;
                }
                particles.push(if trusts { 41 } else { 40 });
            }
            // HappyGhast.canFallInLove: never, so only a ghastling takes food
            _ if is_food && m.kind.flags.animal && species != Species::Parrot && (species != Species::HappyGhast || m.is_baby()) => {
                // Animal.mobInteract: breed adults, speed up babies
                match ai::feed_animal(m, &mut level) {
                    Some(_) => {
                        used.consume = true;
                        if species == Species::Axolotl && item == "minecraft:tropical_fish_bucket" {
                            used.give = Some("minecraft:water_bucket");
                        }
                        // Animal.setInLove: entity event 18
                        if m.extra.in_love > 0 {
                            particles.push(18);
                        }
                    }
                    // an adult that cannot breed: the click is taken, nothing else
                    None => {
                        self.random = level;
                        used.handled = true;
                        return used;
                    }
                }
            }
            _ => handled = false,
        }
        let _ = sneaking;
        self.random = level;
        if !handled {
            return used;
        }
        used.handled = true;
        used.swing = true;
        for e in particles {
            self.event_particles(id, e, out);
        }
        for (item, count) in drops {
            match item.strip_prefix('@') {
                // a loot table's roll (Sheep.shear)
                Some(table) => {
                    for (i, c) in self.roll_loot(table) {
                        out.items.push((i, c, [feet[0], feet[1] + 1.0, feet[2]]));
                    }
                }
                None => out.items.push((item.as_str().into(), count, [feet[0], feet[1] + 1.0, feet[2]])),
            }
        }
        if let Some((at, yaw)) = spawn_cow {
            let facts = self.biome_facts(&env.player.world, env.biomes, at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
            if let Some(cow) = self.spawn("minecraft:cow", at, true, &facts)
                && let Some(c) = self.list.iter_mut().find(|m| m.id == cow)
            {
                c.yaw = yaw;
            }
        }
        used
    }

    /// game/creatures.rs `breed`: the partner rests 5 minutes, hearts over
    /// the parent, and their baby (a mule from a horse and a donkey) with
    /// what it takes after them.
    pub fn breed(&mut self, parent: u32, partner: u32, env: &mut Env, out: &mut Outcome) {
        let Some(p) = self.list.iter().find(|m| m.id == parent).cloned() else { return };
        if let Some(q) = self.list.iter_mut().find(|m| m.id == partner) {
            q.extra.age = 6000;
            q.extra.in_love = 0;
        }
        let q = self.list.iter().find(|m| m.id == partner).cloned();
        self.event_particles(parent, 18, out);
        // a sniffer lays an egg, a turtle and a frog their own way: not in the port
        if matches!(p.species(), Species::Sniffer | Species::Turtle | Species::Frog) {
            return;
        }
        let coin = p.species() != Species::Mooshroom && self.random.next_int_bound(2).unwrap_or(0) == 0;
        let axolotl = (p.species() == Species::Axolotl)
            .then(|| {
                let other = q.as_ref().map_or(p.extra.variant, |q| q.extra.variant);
                self.list.iter_mut().find(|m| m.id == parent).map(|m| {
                    if m.random.next_int_bound(1200).unwrap_or(1) == 0 {
                        let _ = m.random.next_int_bound(1);
                        4
                    } else if m.random.next_boolean() {
                        p.extra.variant
                    } else {
                        other
                    }
                })
            })
            .flatten();
        let mooshroom = (p.species() == Species::Mooshroom)
            .then(|| {
                let mate = q.as_ref().map_or(p.extra.variant, |q| q.extra.variant);
                let own = p.extra.variant;
                self.list.iter_mut().find(|m| m.id == parent).map(|m| {
                    if own == mate && m.random.next_int_bound(1024).unwrap_or(1) == 0 {
                        if own == 1 { 0 } else { 1 }
                    } else if m.random.next_boolean() {
                        own
                    } else {
                        mate
                    }
                })
            })
            .flatten();
        let kind = match (p.species(), q.as_ref().map(|q| q.species())) {
            (Species::Horse, Some(Species::Donkey)) | (Species::Donkey, Some(Species::Horse)) => "minecraft:mule".to_owned(),
            _ => p.kind.id.to_string(),
        };
        let facts = self.biome_facts(&env.player.world, env.biomes, p.position.x.floor() as i32, p.position.y.floor() as i32, p.position.z.floor() as i32);
        let Some(id) = self.spawn(&kind, [p.position.x, p.position.y, p.position.z], true, &facts) else { return };
        let other = q.clone().unwrap_or_else(|| p.clone());
        let mixed = self.dye_mix(p.extra.color, other.extra.color);
        let mut r = std::mem::replace(&mut self.random, LegacyRandom::new(0));
        if let Some(child) = self.list.iter_mut().find(|m| m.id == id) {
            child.extra.age = -24000;
            horizon_motion_core::mobs::spawning::bred_offspring(child);
            child.extra.sound_variant = None;
            match p.species() {
                Species::Fox => child.extra.main_hand = None,
                Species::Goat => {
                    child.extra.lost_horns = [false; 2];
                    horizon_motion_core::mobs::finalize::goat_init_memories(child, &mut r);
                    let parent_screams = if r.next_boolean() { p.extra.screaming } else { other.extra.screaming };
                    child.extra.screaming = parent_screams || r.next_double() < 0.02;
                }
                _ => {}
            }
            if horizon_motion_core::mobs::equine::is_equine(p.species()) {
                horizon_motion_core::mobs::equine::inherit(child, &p, &other, &mut r);
                if horizon_motion_core::mobs::llama::is_llama(p.species()) {
                    horizon_motion_core::mobs::llama::offspring(child, &p, &other, &mut r);
                }
                if p.species() == Species::Horse && other.species() == Species::Horse {
                    let c = r.next_int_bound(9).unwrap_or(0);
                    child.extra.variant = if c < 4 { p.extra.variant } else if c < 8 { other.extra.variant } else { r.next_int_bound(7).unwrap_or(0) as u8 };
                    let mk = r.next_int_bound(5).unwrap_or(0);
                    child.extra.variant2 = if mk < 2 { p.extra.variant2 } else if mk < 4 { other.extra.variant2 } else { r.next_int_bound(5).unwrap_or(0) as u8 };
                }
            } else if p.species() == Species::Cat || p.species() == Species::Wolf {
                // a parent's variant; tame parents give a tame baby, collars mixed
                child.extra.variant = if coin { p.extra.variant } else { other.extra.variant };
                if p.extra.tame {
                    if p.species() == Species::Wolf {
                        tame::set_tame(child, true);
                    } else {
                        child.extra.tame = true;
                    }
                    child.extra.owner = p.extra.owner;
                    child.extra.color = mixed;
                }
            } else if p.species() == Species::Panda {
                horizon_motion_core::mobs::panda::inherit(child, &p, &other);
            } else if let Some(variant) = axolotl {
                child.extra.variant = variant;
                child.persistent = true;
            } else {
                if p.species() == Species::Nautilus && p.extra.tame {
                    child.extra.tame = true;
                    child.extra.owner = p.extra.owner;
                    child.persistent = true;
                }
                child.extra.variant = p.extra.variant;
                if matches!(p.species(), Species::Fox | Species::Pig | Species::Cow | Species::Chicken) && !coin {
                    child.extra.variant = other.extra.variant;
                }
                if let Some(v) = mooshroom {
                    child.extra.variant = v;
                }
                if p.species() == Species::Sheep {
                    child.extra.color = mixed;
                }
            }
        }
        self.random = r;
        // the breeding's experience: one orb of 1 to 7
        let xp = 1 + self.random.next_int_bound(7).unwrap_or(0) as u32;
        out.orbs.push(([p.position.x, p.position.y, p.position.z], xp));
    }

    /// `dye_mix`: the dye a crafting recipe makes of the two (`dye_mixes`,
    /// from the game's recipes), else either at random.
    fn dye_mix(&mut self, a: u8, b: u8) -> u8 {
        if let Some(&c) = self.dye_mixes.get(&(a, b)) {
            return c;
        }
        if self.random.next_boolean() { a } else { b }
    }

    /// A loot table rolled (a shearing table), its random sequence's draws.
    pub fn roll_loot(&mut self, table: &str) -> Vec<(std::sync::Arc<str>, u32)> {
        match self.loot.as_mut() {
            Some(l) => l.roll(table, &mut self.random),
            None => Vec::new(),
        }
    }
}

