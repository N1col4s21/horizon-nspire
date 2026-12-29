//! horizon-nspire: the mob tables in compact packs, made on the PC from the
//! prepared JSON (`MobTypes::load`, `MobData::load`) and read back on the
//! calculator, which cannot parse those files. Every value is written as it
//! was loaded; what a type takes from its `species::Def` (brain, animation,
//! sounds, per-class constants) is taken from the same table again.
use super::{
    Flags, MobData, MobType, Part, Polygon,
    data::{Placement, StateData},
    keyframes::{Animation, Channel, Keyframe, Target},
    path::PathType,
    species,
};
use crate::Result;
use horizon_core::pack::{Reader, Writer};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// `PathType`'s variants in declaration order (`as u8` indexes it).
const PATH_TYPES: [PathType; super::path::PATH_TYPES] = [
    PathType::Blocked,
    PathType::Open,
    PathType::Walkable,
    PathType::WalkableDoor,
    PathType::Trapdoor,
    PathType::PowderSnow,
    PathType::OnTopOfPowderSnow,
    PathType::Fence,
    PathType::Lava,
    PathType::Water,
    PathType::WaterBorder,
    PathType::Rail,
    PathType::UnpassableRail,
    PathType::FireInNeighbor,
    PathType::Fire,
    PathType::DamagingInNeighbor,
    PathType::Damaging,
    PathType::DoorOpen,
    PathType::DoorWoodClosed,
    PathType::DoorIronClosed,
    PathType::Breach,
    PathType::Leaves,
    PathType::StickyHoney,
    PathType::Cocoa,
    PathType::DamageCautious,
    PathType::OnTopOfTrapdoor,
    PathType::BigMobsCloseToDanger,
];

impl Part {
    pub fn nspire_pack(&self, w: &mut Writer) {
        w.str(&self.name);
        for v in self.pose {
            w.f32(v);
        }
        w.len(self.polygons.len());
        for p in &self.polygons {
            for v in p.normal {
                w.f32(v);
            }
            for vertex in p.vertices {
                for v in vertex {
                    w.f32(v);
                }
            }
        }
        w.seq(&self.children, |w, c| c.nspire_pack(w));
    }
    pub fn nspire_unpack(r: &mut Reader) -> horizon_core::pack::Result<Self> {
        let name = r.str()?;
        let mut pose = [0.0; 9];
        for v in &mut pose {
            *v = r.f32()?;
        }
        let n = r.len()?;
        let mut polygons = Vec::with_capacity(n);
        for _ in 0..n {
            let mut normal = [0.0; 3];
            for v in &mut normal {
                *v = r.f32()?;
            }
            let mut vertices = [[0.0; 5]; 4];
            for vertex in &mut vertices {
                for v in vertex.iter_mut() {
                    *v = r.f32()?;
                }
            }
            polygons.push(Polygon { normal, vertices });
        }
        let children = r.seq(Self::nspire_unpack)?;
        Ok(Self {
            name,
            pose,
            polygons,
            children,
        })
    }
}

fn strings(w: &mut Writer, list: &[String]) {
    w.seq(list, |w, s| w.str(s));
}

impl MobType {
    /// Everything `MobTypes::load` read for this type.
    pub fn nspire_pack(&self, w: &mut Writer) {
        w.tag("MOBTYPE1");
        w.str(&self.id);
        w.f64(self.width);
        w.f64(self.height);
        w.f64(self.eye_height);
        w.str(&self.category);
        w.f32(self.max_health);
        w.f64(self.speed);
        w.f64(self.flying_speed);
        w.f32(self.attack_damage);
        w.f64(self.attack_knockback);
        w.f64(self.follow_range);
        w.f64(self.step_height);
        w.f32(self.armor);
        w.f32(self.armor_toughness);
        w.f64(self.knockback_resistance);
        w.f64(self.jump_strength);
        let mut attributes: Vec<_> = self.attributes.iter().collect();
        attributes.sort_by(|a, b| a.0.cmp(b.0));
        w.len(attributes.len());
        for (k, v) in attributes {
            w.str(k);
            w.f64(*v);
        }
        w.f64(self.gravity);
        w.f64(self.safe_fall_distance);
        w.f64(self.fall_damage_multiplier);
        w.f64(self.water_efficiency);
        let f = &self.flags;
        for b in [
            f.aquatic_swimmer,
            f.fall_immune,
            f.flying,
            f.climber,
            f.lava_walker,
            f.omnidirectional,
            f.fire_immune,
            f.burns_in_day,
            f.undead,
            f.breathes_water,
            f.needs_water,
            f.water_sensitive,
            f.animal,
        ] {
            w.bool(b);
        }
        w.str(&self.texture);
        strings(w, &self.food);
        strings(w, &self.tempt);
        self.model.nspire_pack(w);
        let mut layers: Vec<_> = self.layers.iter().collect();
        layers.sort_by(|a, b| a.0.cmp(b.0));
        w.len(layers.len());
        for (k, part) in layers {
            w.str(k);
            part.nspire_pack(w);
        }
    }
    pub fn nspire_unpack(r: &mut Reader) -> Result<Self> {
        r.tag("MOBTYPE1")?;
        let id = r.str()?;
        let name = id.strip_prefix("minecraft:").unwrap_or(&id);
        let def = species::ALL
            .iter()
            .find(|d| d.name == name)
            .ok_or_else(|| format!("no species {id}"))?;
        let width = r.f64()?;
        let height = r.f64()?;
        let eye_height = r.f64()?;
        let category = r.str()?;
        let max_health = r.f32()?;
        let speed = r.f64()?;
        let flying_speed = r.f64()?;
        let attack_damage = r.f32()?;
        let attack_knockback = r.f64()?;
        let follow_range = r.f64()?;
        let step_height = r.f64()?;
        let armor = r.f32()?;
        let armor_toughness = r.f32()?;
        let knockback_resistance = r.f64()?;
        let jump_strength = r.f64()?;
        let n = r.len()?;
        let mut attributes = HashMap::with_capacity(n);
        for _ in 0..n {
            let k = r.str()?;
            attributes.insert(k, r.f64()?);
        }
        let gravity = r.f64()?;
        let safe_fall_distance = r.f64()?;
        let fall_damage_multiplier = r.f64()?;
        let water_efficiency = r.f64()?;
        let mut b = [false; 13];
        for v in &mut b {
            *v = r.bool()?;
        }
        let flags = Flags {
            aquatic_swimmer: b[0],
            fall_immune: b[1],
            flying: b[2],
            climber: b[3],
            lava_walker: b[4],
            omnidirectional: b[5],
            fire_immune: b[6],
            burns_in_day: b[7],
            undead: b[8],
            breathes_water: b[9],
            needs_water: b[10],
            water_sensitive: b[11],
            animal: b[12],
        };
        let texture = r.str()?;
        let food: Arc<[String]> = r.seq(|r| r.str())?.into();
        let tempt: Arc<[String]> = r.seq(|r| r.str())?.into();
        let model = Arc::new(Part::nspire_unpack(r)?);
        let n = r.len()?;
        let mut layers = HashMap::with_capacity(n);
        for _ in 0..n {
            let k = r.str()?;
            layers.insert(k, Arc::new(Part::nspire_unpack(r)?));
        }
        Ok(Self {
            species: def.species,
            width,
            height,
            eye_height,
            max_health,
            speed,
            flying_speed,
            attack_damage,
            attack_knockback,
            follow_range,
            step_height,
            armor,
            armor_toughness,
            knockback_resistance,
            jump_strength,
            attributes: Arc::new(attributes),
            gravity,
            safe_fall_distance,
            fall_damage_multiplier,
            water_efficiency,
            water_slowdown: def.water_slowdown(),
            air_speed: def.air_speed(),
            baby_scale: def.baby_scale(),
            head_rot_speed: def.head_rot_speed(),
            max_head_x_rot: def.max_head_x_rot(),
            max_head_y_rot: def.max_head_y_rot(),
            ambient_interval: def.ambient_interval(),
            flags,
            model,
            layers,
            texture,
            brain: def.brain(),
            anim: def.anim,
            sounds: def.sounds,
            step_sound: def.step_sound,
            food,
            tempt,
            category,
            id,
        })
    }
}

fn pack_tags(w: &mut Writer, tags: &HashMap<String, HashSet<String>>) {
    let mut keys: Vec<_> = tags.keys().collect();
    keys.sort();
    w.len(keys.len());
    for k in keys {
        w.str(k);
        let mut values: Vec<_> = tags[k].iter().collect();
        values.sort();
        w.len(values.len());
        for v in values {
            w.str(v);
        }
    }
}
/// A tag map (`items::load_tags`'s shape) as `nspire_pack_tags` wrote it.
pub fn nspire_unpack_tags(r: &mut Reader) -> Result<HashMap<String, HashSet<String>>> {
    let n = r.len()?;
    let mut tags = HashMap::with_capacity(n);
    for _ in 0..n {
        let k = r.str()?;
        let m = r.len()?;
        let mut set = HashSet::with_capacity(m);
        for _ in 0..m {
            set.insert(r.str()?);
        }
        tags.insert(k, set);
    }
    Ok(tags)
}
pub fn nspire_pack_tags(w: &mut Writer, tags: &HashMap<String, HashSet<String>>) {
    pack_tags(w, tags);
}

impl Animation {
    pub fn nspire_pack(&self, w: &mut Writer) {
        w.f32(self.length);
        w.bool(self.looping);
        w.len(self.bones.len());
        for (bone, channels) in &self.bones {
            w.str(bone);
            w.seq(channels, |w, c| {
                w.u8(match c.target {
                    Target::Position => 0,
                    Target::Rotation => 1,
                    Target::Scale => 2,
                });
                w.seq(&c.keyframes, |w, k| {
                    w.f32(k.time);
                    for v in k.pre.iter().chain(&k.post) {
                        w.f32(*v);
                    }
                    w.bool(k.catmull);
                });
            });
        }
    }
    pub fn nspire_unpack(r: &mut Reader) -> Result<Self> {
        let length = r.f32()?;
        let looping = r.bool()?;
        let n = r.len()?;
        let mut bones = Vec::with_capacity(n);
        for _ in 0..n {
            let bone = r.str()?;
            let channels = r.seq(|r| {
                let target = match r.u8()? {
                    0 => Target::Position,
                    1 => Target::Rotation,
                    _ => Target::Scale,
                };
                let keyframes = r.seq(|r| {
                    let time = r.f32()?;
                    let mut v = [0.0; 6];
                    for x in &mut v {
                        *x = r.f32()?;
                    }
                    Ok(Keyframe {
                        time,
                        pre: [v[0], v[1], v[2]],
                        post: [v[3], v[4], v[5]],
                        catmull: r.bool()?,
                    })
                })?;
                Ok(Channel { target, keyframes })
            })?;
            bones.push((bone, channels));
        }
        Ok(Self {
            length,
            looping,
            bones,
        })
    }
}

impl MobData {
    /// Everything `MobData::load` read (the POI table and the species
    /// placements are worked out later, as there).
    pub fn nspire_pack(&self, w: &mut Writer) {
        w.tag("MOBDATA1");
        w.len(self.states.len());
        for s in self.states.iter() {
            w.u8(s.path as u8);
            w.u16(s.flags);
            w.f32(s.top);
        }
        let mut placements: Vec<_> = self.placements.iter().collect();
        placements.sort_by(|a, b| a.0.cmp(b.0));
        w.len(placements.len());
        for (k, p) in placements {
            w.str(k);
            w.u8(match p {
                Placement::OnGround => 0,
                Placement::InWater => 1,
                Placement::InLava => 2,
                Placement::NoRestrictions => 3,
            });
        }
        let mut heightmaps: Vec<_> = self.heightmaps.iter().collect();
        heightmaps.sort();
        w.len(heightmaps.len());
        for (k, v) in heightmaps {
            w.str(k);
            w.str(v);
        }
        let mut animations: Vec<_> = self.animations.iter().collect();
        animations.sort_by(|a, b| a.0.cmp(b.0));
        w.len(animations.len());
        for (k, a) in animations {
            w.str(k);
            a.nspire_pack(w);
        }
        self.villager_hats
            .read()
            .expect("villager hats")
            .nspire_pack(w);
        pack_tags(w, &self.biome_tags);
        pack_tags(w, &self.entity_tags);
    }
    pub fn nspire_unpack(r: &mut Reader) -> Result<Self> {
        r.tag("MOBDATA1")?;
        let n = r.len()?;
        let mut states = Vec::with_capacity(n);
        for _ in 0..n {
            states.push(StateData {
                path: PATH_TYPES
                    .get(usize::from(r.u8()?))
                    .copied()
                    .unwrap_or(PathType::Blocked),
                flags: r.u16()?,
                top: r.f32()?,
            });
        }
        let n = r.len()?;
        let mut placements = HashMap::with_capacity(n);
        for _ in 0..n {
            let k = r.str()?;
            placements.insert(
                k,
                match r.u8()? {
                    0 => Placement::OnGround,
                    1 => Placement::InWater,
                    2 => Placement::InLava,
                    _ => Placement::NoRestrictions,
                },
            );
        }
        let n = r.len()?;
        let mut heightmaps = HashMap::with_capacity(n);
        for _ in 0..n {
            let k = r.str()?;
            heightmaps.insert(k, r.str()?);
        }
        let n = r.len()?;
        let mut animations = HashMap::with_capacity(n);
        for _ in 0..n {
            let k = r.str()?;
            animations.insert(k, Animation::nspire_unpack(r)?);
        }
        let villager_hats =
            std::sync::RwLock::new(super::villager_hats::VillagerHats::nspire_unpack(r)?);
        let biome_tags = nspire_unpack_tags(r)?;
        let entity_tags = nspire_unpack_tags(r)?;
        Ok(Self {
            states: states.into(),
            placements,
            heightmaps,
            animations,
            villager_hats,
            biome_tags,
            entity_tags,
            pois: Default::default(),
            species_placements: Default::default(),
        })
    }
}
