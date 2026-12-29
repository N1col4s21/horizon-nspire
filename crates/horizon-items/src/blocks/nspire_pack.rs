//! horizon-nspire: BlockFacts to and from a pack (horizon_core::pack). The
//! calculator can't parse the 54 MB gameplay-facts.json (~200 MiB at peak),
//! so the PC loads it and writes the table: its distinct rows and the row of
//! each state. Strings, class chains and box lists are written once each and
//! rows refer to them by index, so they are shared again on load as the JSON
//! loader shares them.
use super::{BlockFacts, FactsTable, Fluid, RenderShape, Sounds, StateFacts};
use horizon_core::pack::{PackError, Reader, Result, Writer};
use horizon_world::registry::BlockStateId;
use std::{collections::HashMap, sync::Arc};

/// Distinct values in first-use order, with their index.
struct Table<K> {
    index: HashMap<K, u32>,
    order: Vec<K>,
}
impl<K: std::hash::Hash + Eq + Clone> Table<K> {
    fn new() -> Self {
        Self {
            index: HashMap::new(),
            order: Vec::new(),
        }
    }
    fn id(&mut self, k: K) -> u32 {
        if let Some(&i) = self.index.get(&k) {
            return i;
        }
        let i = self.order.len() as u32;
        self.index.insert(k.clone(), i);
        self.order.push(k);
        i
    }
}

fn box_key(b: &[[f64; 6]]) -> Vec<u64> {
    b.iter().flatten().map(|v| v.to_bits()).collect()
}

impl BlockFacts {
    pub fn nspire_pack(&self, w: &mut Writer) {
        w.tag("block-facts");
        let rows = &self.states.rows;
        let mut strings: Table<Arc<str>> = Table::new();
        let mut chains: Table<Vec<u32>> = Table::new();
        let mut shapes: Table<Vec<u64>> = Table::new();
        let mut shape_values: Vec<Arc<[[f64; 6]]>> = Vec::new();
        let mut shape = |b: &Arc<[[f64; 6]]>, shapes: &mut Table<Vec<u64>>| {
            let before = shapes.order.len();
            let id = shapes.id(box_key(b));
            if shapes.order.len() > before {
                shape_values.push(b.clone());
            }
            id
        };
        // index every shared value first, then write the tables and the rows
        let mut refs = Vec::with_capacity(rows.len());
        for s in rows {
            let names = [
                &s.name,
                &s.item,
                &s.sounds.break_sound,
                &s.sounds.step,
                &s.sounds.place,
                &s.sounds.hit,
                &s.sounds.fall,
            ]
            .map(|n| strings.id(n.clone()));
            let chain: Vec<u32> = s.classes.iter().map(|c| strings.id(c.clone())).collect();
            let chain = chains.id(chain);
            let outline = shape(&s.outline, &mut shapes);
            let edges = shape(&s.outline_edges, &mut shapes);
            refs.push((names, chain, outline, edges));
        }
        w.seq(&strings.order, |w, s| w.str(s));
        w.seq(&chains.order, |w, c| w.seq(c, |w, i| w.u32(*i)));
        w.seq(&shape_values, |w, b| w.seq(b, |w, b| b.iter().for_each(|v| w.f64(*v))));
        w.u32(self.air.0);
        w.seq(&self.states.index, |w, i| w.u16(*i));
        w.len(rows.len());
        for (s, (names, chain, outline, edges)) in rows.iter().zip(refs) {
            names.iter().for_each(|n| w.u32(*n));
            w.u32(chain);
            w.u32(outline);
            w.u32(edges);
            w.u8(s.emission);
            w.u8(s.dampening);
            for b in [s.skylight_down, s.shape_occlusion, s.can_occlude, s.solid_render] {
                w.bool(b);
            }
            w.f32(s.hardness);
            for b in [s.requires_tool, s.replaceable, s.random_ticks, s.block_entity] {
                w.bool(b);
            }
            w.u8(match s.render_shape {
                RenderShape::Model => 0,
                RenderShape::Invisible => 1,
                RenderShape::Animated => 2,
            });
            w.bool(s.full_collision);
            w.f32(s.friction);
            w.f32(s.explosion_resistance);
            w.f32(s.sounds.volume);
            w.f32(s.sounds.pitch);
            w.u8(match s.fluid {
                Fluid::None => 0,
                Fluid::Water => 1,
                Fluid::Lava => 2,
            });
            w.u8(s.fluid_level);
            for b in [s.fluid_falling, s.waterlogged, s.random_offset, s.outline_offset, s.legacy_solid] {
                w.bool(b);
            }
            w.u8(s.sturdy_full);
            w.u8(s.map_color);
        }
    }

    pub fn nspire_unpack(r: &mut Reader) -> Result<Self> {
        r.tag("block-facts")?;
        let strings: Vec<Arc<str>> = r.seq(|r| Ok(Arc::from(r.str()?)))?;
        let string = |i: u32| -> Result<Arc<str>> {
            strings
                .get(i as usize)
                .cloned()
                .ok_or_else(|| PackError("string index out of range".into()))
        };
        let chains: Vec<Arc<[Arc<str>]>> = r.seq(|r| {
            let ids = r.seq(|r| r.u32())?;
            Ok(ids.into_iter().map(string).collect::<Result<Vec<_>>>()?.into())
        })?;
        let shapes: Vec<Arc<[[f64; 6]]>> = r.seq(|r| {
            Ok(r.seq(|r| {
                let mut v = [0.0; 6];
                for x in &mut v {
                    *x = r.f64()?;
                }
                Ok(v)
            })?
            .into())
        })?;
        let pick = |list: &[Arc<[[f64; 6]]>], i: u32| {
            list.get(i as usize)
                .cloned()
                .ok_or_else(|| PackError("shape index out of range".into()))
        };
        let air = BlockStateId(r.u32()?);
        let index = r.seq(|r| r.u16())?;
        let rows = r.seq(|r| {
            let mut names = [0u32; 7];
            for n in &mut names {
                *n = r.u32()?;
            }
            let [name, item, break_sound, step, place, hit, fall] = names.map(string);
            let chain = r.u32()?;
            let classes = chains
                .get(chain as usize)
                .cloned()
                .ok_or_else(|| PackError("class chain index out of range".into()))?;
            let outline = pick(&shapes, r.u32()?)?;
            let outline_edges = pick(&shapes, r.u32()?)?;
            let emission = r.u8()?;
            let dampening = r.u8()?;
            let (skylight_down, shape_occlusion, can_occlude, solid_render) =
                (r.bool()?, r.bool()?, r.bool()?, r.bool()?);
            let hardness = r.f32()?;
            let (requires_tool, replaceable, random_ticks, block_entity) =
                (r.bool()?, r.bool()?, r.bool()?, r.bool()?);
            let render_shape = match r.u8()? {
                0 => RenderShape::Model,
                1 => RenderShape::Invisible,
                2 => RenderShape::Animated,
                b => return Err(PackError(format!("bad render shape {b}"))),
            };
            let full_collision = r.bool()?;
            let friction = r.f32()?;
            let explosion_resistance = r.f32()?;
            let volume = r.f32()?;
            let pitch = r.f32()?;
            let fluid = match r.u8()? {
                0 => Fluid::None,
                1 => Fluid::Water,
                2 => Fluid::Lava,
                b => return Err(PackError(format!("bad fluid {b}"))),
            };
            let fluid_level = r.u8()?;
            let (fluid_falling, waterlogged, random_offset, outline_offset, legacy_solid) =
                (r.bool()?, r.bool()?, r.bool()?, r.bool()?, r.bool()?);
            let sturdy_full = r.u8()?;
            let map_color = r.u8()?;
            Ok(StateFacts {
                name: name?,
                emission,
                dampening,
                skylight_down,
                shape_occlusion,
                can_occlude,
                solid_render,
                hardness,
                requires_tool,
                replaceable,
                random_ticks,
                block_entity,
                render_shape,
                full_collision,
                friction,
                explosion_resistance,
                item: item?,
                sounds: Sounds {
                    volume,
                    pitch,
                    break_sound: break_sound?,
                    step: step?,
                    place: place?,
                    hit: hit?,
                    fall: fall?,
                },
                fluid,
                fluid_level,
                fluid_falling,
                waterlogged,
                random_offset,
                outline_offset,
                legacy_solid,
                sturdy_full,
                classes,
                outline,
                outline_edges,
                map_color,
            })
        })?;
        if index.iter().any(|&i| i as usize >= rows.len()) {
            return Err(PackError("block facts row out of range".into()));
        }
        Ok(Self {
            states: FactsTable { rows, index },
            air,
        })
    }
}
