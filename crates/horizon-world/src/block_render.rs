//! Neighbor face visibility over immutable block definitions and occlusion grids.
//! This decides whether a culled model face is emitted; it does not shade it or
//! implement translucent sorting, fluid meshing, or block updates.
use crate::{
    collision::CachedCollisionRegistry,
    compression::invalid,
    fluid::{FluidKind, FluidState},
    registry::BlockStateId,
};
use horizon_core::geometry::{Direction, ShapeOp, VoxelShape};
use std::{
    collections::{BTreeMap, HashMap},
    io,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipRendering {
    Never,
    SameBlock,
    Bars,
    Leaves,
    Liquid,
    MangroveRoots,
}
#[derive(Clone, Copy, Debug)]
pub struct RenderDefinition {
    pub skip: SkipRendering,
    pub can_occlude: bool,
    pub bars_tag: bool,
}
#[derive(Clone, Copy, Debug)]
struct State {
    block: BlockStateId,
    faces: [u32; 6],
    definition: RenderDefinition,
    connections: u8,
    connection_properties: u8,
    fluid: FluidKind,
}
/// Prepared face geometry and a bounded cache shared across state pairs. Geometry
/// is deduplicated by the imported immutable shape, not copied for every state.
/// horizon-nspire: a State without its block: 35,723 states share 649 of these.
#[derive(Clone, Copy, Debug)]
struct Row {
    faces: [u32; 6],
    definition: RenderDefinition,
    connections: u8,
    connection_properties: u8,
    fluid: FluidKind,
}
#[derive(Clone)]
pub struct FaceVisibility {
    /// Per state: its block (the block's default state) and its row in `rows`.
    blocks: Vec<BlockStateId>,
    row_of: Vec<u16>,
    rows: Vec<Row>,
    faces: Vec<VoxelShape>,
    cache: HashMap<(u32, u32), bool>,
}
impl FaceVisibility {
    /// No state's faces, for a server, which draws nothing: every lookup
    /// answers "unknown render state".
    pub fn empty() -> Self {
        Self {
            blocks: Vec::new(),
            row_of: Vec::new(),
            rows: Vec::new(),
            faces: vec![VoxelShape::empty(), VoxelShape::block()],
            cache: HashMap::new(),
        }
    }
    /// horizon-nspire: the table to a pack (horizon_core::pack). Face 0 and 1
    /// are the empty and block singletons and are not written.
    pub fn nspire_pack(&self, w: &mut horizon_core::pack::Writer) {
        w.tag("face-visibility");
        w.seq(&self.blocks, |w, b| w.u32(b.0));
        w.seq(&self.row_of, |w, r| w.u16(*r));
        w.seq(&self.rows, |w, row| {
            row.faces.iter().for_each(|f| w.u32(*f));
            w.u8(match row.definition.skip {
                SkipRendering::Never => 0,
                SkipRendering::SameBlock => 1,
                SkipRendering::Bars => 2,
                SkipRendering::Leaves => 3,
                SkipRendering::Liquid => 4,
                SkipRendering::MangroveRoots => 5,
            });
            w.bool(row.definition.can_occlude);
            w.bool(row.definition.bars_tag);
            w.u8(row.connections);
            w.u8(row.connection_properties);
            w.u8(row.fluid as u8);
        });
        w.seq(&self.faces[2..], |w, f| f.nspire_pack(w));
    }
    pub fn nspire_unpack(r: &mut horizon_core::pack::Reader) -> horizon_core::pack::Result<Self> {
        use horizon_core::pack::PackError;
        r.tag("face-visibility")?;
        let blocks = r.seq(|r| Ok(BlockStateId(r.u32()?)))?;
        let row_of = r.seq(|r| r.u16())?;
        let rows = r.seq(|r| {
            let mut faces = [0; 6];
            for f in &mut faces {
                *f = r.u32()?;
            }
            let skip = match r.u8()? {
                0 => SkipRendering::Never,
                1 => SkipRendering::SameBlock,
                2 => SkipRendering::Bars,
                3 => SkipRendering::Leaves,
                4 => SkipRendering::Liquid,
                5 => SkipRendering::MangroveRoots,
                b => return Err(PackError(format!("bad skip rule {b}"))),
            };
            let definition = RenderDefinition {
                skip,
                can_occlude: r.bool()?,
                bars_tag: r.bool()?,
            };
            let connections = r.u8()?;
            let connection_properties = r.u8()?;
            let fluid = r.u8()?;
            let fluid = FluidKind::ALL
                .into_iter()
                .find(|k| *k as u8 == fluid)
                .ok_or_else(|| PackError(format!("bad fluid kind {fluid}")))?;
            Ok(Row {
                faces,
                definition,
                connections,
                connection_properties,
                fluid,
            })
        })?;
        let mut faces = vec![VoxelShape::empty(), VoxelShape::block()];
        faces.extend(r.seq(VoxelShape::nspire_unpack)?);
        if row_of.iter().any(|&i| i as usize >= rows.len())
            || rows.iter().any(|row| row.faces.iter().any(|&f| f as usize >= faces.len()))
            || blocks.len() != row_of.len()
        {
            return Err(PackError("face visibility index out of range".into()));
        }
        Ok(Self {
            blocks,
            row_of,
            rows,
            faces,
            cache: HashMap::new(),
        })
    }
    /// horizon-nspire: (distinct rows, distinct blocks) of the per-state table.
    pub fn nspire_distinct_states(&self) -> (usize, usize) {
        let blocks: std::collections::HashSet<_> = self.blocks.iter().collect();
        (self.rows.len(), blocks.len())
    }
    /// horizon-nspire: (states, distinct face shapes, cached pair answers).
    pub fn nspire_stats(&self) -> (usize, usize, usize) {
        (self.blocks.len(), self.faces.len(), self.cache.len())
    }
    /// [`Self::empty`]: no state is known.
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }
    pub fn new(
        occlusion: &CachedCollisionRegistry<'_>,
        definitions: &BTreeMap<String, RenderDefinition>,
    ) -> io::Result<Self> {
        let registry = occlusion.registry();
        let mut blocks = Vec::with_capacity(registry.len());
        let mut row_of = Vec::with_capacity(registry.len());
        let mut rows: Vec<Row> = Vec::new();
        let mut row_ids: HashMap<String, u16> = HashMap::new();
        // IDs 0 and 1 represent the canonical empty/full face singletons used
        // by BlockState.initCache; other empty-like shapes retain their identity.
        let mut faces = vec![VoxelShape::empty(), VoxelShape::block()];
        let mut shape_faces = HashMap::new();
        let mut by_value: HashMap<String, u32> = HashMap::new();
        for id in 0..registry.len() {
            let id = BlockStateId(id as u32);
            let state = registry
                .state(id)
                .ok_or_else(|| invalid("unknown render state"))?;
            let definition = *definitions
                .get(state.name.as_str())
                .ok_or_else(|| invalid("missing render definition"))?;
            let shape = occlusion
                .cached_shape(id)?
                .ok_or_else(|| invalid("missing occlusion geometry"))?;
            let face_ids = if !definition.can_occlude || shape.is_empty() {
                [0; 6]
            } else if let Some(ids) = shape_faces.get(&std::ptr::from_ref(shape)) {
                *ids
            } else {
                let mut ids = [1; 6];
                if shape
                    .join_is_not_empty(&faces[1], ShapeOp::XOR)
                    .map_err(|e| invalid(e.to_string()))?
                {
                    for direction in Direction::ALL {
                        let face = shape
                            .face_shape(direction)
                            .map_err(|e| invalid(e.to_string()))?;
                        ids[direction as usize] = if face.same_identity(&faces[0]) {
                            0
                        } else if face.same_identity(&faces[1]) {
                            1
                        } else {
                            // horizon-nspire: one shape per distinct geometry. Visibility
                            // only joins faces geometrically, so equal boxes answer alike;
                            // by identity there were 25,093 copies (~17 MiB).
                            let key = format!("{:?}{:?}", face.sizes(), face.boxes());
                            *by_value.entry(key).or_insert_with(|| {
                                let id = faces.len() as u32;
                                faces.push(face);
                                id
                            })
                        };
                    }
                }
                shape_faces.insert(std::ptr::from_ref(shape), ids);
                ids
            };
            let mut connections = 0;
            let mut connection_properties = 0;
            for (name, direction) in [
                ("north", Direction::North),
                ("south", Direction::South),
                ("west", Direction::West),
                ("east", Direction::East),
            ] {
                if let Some(value @ ("false" | "true")) =
                    state.properties.get(name).map(|v| v.as_str())
                {
                    connection_properties |= 1 << direction as u8;
                    if value == "true" {
                        connections |= 1 << direction as u8;
                    }
                }
            }
            if definition.skip == SkipRendering::Bars && connection_properties != 0b111100 {
                return Err(invalid("bars rendering requires four boolean connections"));
            }
            blocks.push(
                registry
                    .default_state(&state.name)
                    .ok_or_else(|| invalid("missing render block identity"))?,
            );
            let row = Row {
                faces: face_ids,
                definition,
                connections,
                connection_properties,
                fluid: FluidState::from_block(state)?.kind(),
            };
            let index = *row_ids.entry(format!("{row:?}")).or_insert_with(|| {
                rows.push(row);
                (rows.len() - 1) as u16
            });
            row_of.push(index);
        }
        rows.shrink_to_fit();
        Ok(Self {
            blocks,
            row_of,
            rows,
            faces,
            cache: HashMap::new(),
        })
    }
    fn state(&self, id: BlockStateId) -> io::Result<State> {
        let i = id.0 as usize;
        let (Some(&block), Some(&row)) = (self.blocks.get(i), self.row_of.get(i)) else {
            return Err(invalid("unknown render state ID"));
        };
        let row = self.rows[row as usize];
        Ok(State {
            block,
            faces: row.faces,
            definition: row.definition,
            connections: row.connections,
            connection_properties: row.connection_properties,
            fluid: row.fluid,
        })
    }
    fn skips(a: State, b: State, direction: Direction, cutout_leaves: bool) -> bool {
        let vertical = matches!(direction, Direction::Down | Direction::Up);
        let bit = 1 << direction as u8;
        let opposite = 1 << direction.opposite() as u8;
        match a.definition.skip {
            SkipRendering::Never => false,
            SkipRendering::SameBlock => a.block == b.block,
            SkipRendering::Leaves => !cutout_leaves && b.definition.skip == SkipRendering::Leaves,
            SkipRendering::Liquid => a.fluid.same_family(b.fluid),
            SkipRendering::MangroveRoots => a.block == b.block && vertical,
            SkipRendering::Bars => {
                (a.block == b.block
                    || (a.definition.bars_tag
                        && b.definition.bars_tag
                        && b.connection_properties & opposite != 0))
                    && (vertical || (a.connections & bit != 0 && b.connections & opposite != 0))
            }
        }
    }
    /// The state's occlusion face toward `direction` (`getFaceOcclusionShape`) and
    /// its shared ID: 0 is the empty singleton, 1 the full-block singleton.
    pub fn occlusion_face(
        &self,
        state: BlockStateId,
        direction: Direction,
    ) -> Option<(u32, &VoxelShape)> {
        let id = self.state(state).ok()?.faces[direction as usize];
        Some((id, &self.faces[id as usize]))
    }
    pub fn skip_rendering(
        &self,
        state: BlockStateId,
        neighbor: BlockStateId,
        direction: Direction,
        cutout_leaves: bool,
    ) -> io::Result<bool> {
        Ok(Self::skips(
            self.state(state)?,
            self.state(neighbor)?,
            direction,
            cutout_leaves,
        ))
    }
    pub fn should_render_face(
        &mut self,
        state: BlockStateId,
        neighbor: BlockStateId,
        direction: Direction,
        cutout_leaves: bool,
    ) -> io::Result<bool> {
        let a = self.state(state)?;
        let b = self.state(neighbor)?;
        let neighbor_face = b.faces[direction.opposite() as usize];
        if neighbor_face == 1 || Self::skips(a, b, direction, cutout_leaves) {
            return Ok(false);
        }
        let own_face = a.faces[direction as usize];
        if neighbor_face == 0 || own_face == 0 {
            return Ok(true);
        }
        let key = (own_face, neighbor_face);
        if let Some(value) = self.cache.get(&key) {
            return Ok(*value);
        }
        let visible = self.faces[own_face as usize]
            .join_is_not_empty(&self.faces[neighbor_face as usize], ShapeOp::ONLY_FIRST)
            .map_err(|e| invalid(e.to_string()))?;
        // Cache policy affects speed only. Keep bounded memory while retaining
        // more shared face pairs than the native 256-entry per-thread cache.
        if self.cache.len() == 4096 {
            self.cache.clear();
        }
        self.cache.insert(key, visible);
        Ok(visible)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server's empty visibility knows no state: lookups fail instead of
    /// panicking.
    #[test]
    fn empty_visibility_knows_no_state() {
        let mut visibility = FaceVisibility::empty();
        assert!(visibility.is_empty());
        let stone = BlockStateId(1);
        assert!(visibility.occlusion_face(stone, Direction::Up).is_none());
        assert!(
            visibility
                .skip_rendering(stone, stone, Direction::Up, true)
                .is_err()
        );
        assert!(
            visibility
                .should_render_face(stone, stone, Direction::Up, true)
                .is_err()
        );
    }
}
