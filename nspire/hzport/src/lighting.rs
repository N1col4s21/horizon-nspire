//! Light after an edit, as Horizon does it: its incremental relighter
//! (`horizon_render_core::light::relight`, vanilla's `checkBlock` +
//! `runLightUpdates`) over the held chunks, then the edited faces lit the way
//! its mesher lights every face (`mesher/lighting.rs`, vanilla's
//! `BlockModelLighter`: smooth light and ambient occlusion per corner, or
//! flat light from the cell a face looks into).
//!
//! The light tables and the per-state facts the corner light reads come
//! from the PC (`blocks::make`, into `nspire-light.pack`).
use crate::scene::Error;
use horizon_render_core::chunk::Section;
use horizon_render_core::light::{LightChanges, LightTables, relight};
use horizon_render_core::world::World;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

pub const LIGHT_PACK: &str = "nspire-light.pack";
const TAG: &str = "hzport-light-3";

/// The mesher's per-state facts a face's light reads (its `Info`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Info {
    /// `isSolidRender`
    pub solid: bool,
    /// `isCollisionShapeFullBlock`
    pub full: bool,
    /// `isLightPermeable`: diagonal samples are taken through it
    pub permeable: bool,
    /// `emissiveRendering`: drawn and sampled at full brightness
    pub emissive: bool,
    /// smooth light: the first model's `ambientocclusion` and no light emission
    pub ao: bool,
    pub emission: u8,
    /// `getShadeBrightness`
    pub shade: f32,
    /// `OffsetType.XZ`/`XYZ`: the most it moves sideways and down
    pub offset: Option<(f32, f32)>,
}
impl Info {
    /// Air's (and an unknown state's).
    pub const AIR: Info = Info { solid: false, full: false, permeable: true, emissive: false, ao: false, emission: 0, shade: 1.0, offset: None };

    /// Horizon's `offset` (`BlockBehaviour.getOffset`): a per-column jitter
    /// from `Mth.getSeed(x, 0, z)`, in blocks.
    pub fn offset(&self, x: i32, z: i32) -> Option<[f64; 3]> {
        let (horizontal, vertical) = self.offset?;
        let seed = horizon_core::random::position_seed(horizon_core::position::BlockPos::new(x, 0, z));
        let nibble = |shift: u32| ((seed >> shift) & 15) as f32 / 15.0;
        let h = f64::from(horizontal);
        Some([((f64::from(nibble(0)) - 0.5) * 0.5).clamp(-h, h), (f64::from(nibble(4)) - 1.0) * f64::from(vertical), ((f64::from(nibble(8)) - 0.5) * 0.5).clamp(-h, h)])
    }
}

pub struct Lighting {
    tables: LightTables,
    /// Horizon's mesher tables: an edit's fluids are tessellated by its
    /// `FluidRenderer` port (`mesher::nspire_fluids`)
    pub mesh: horizon_render_core::mesher::MeshTables,
    rows: Vec<Info>,
    /// the dimension has sky light (the Nether hasn't)
    pub sky: bool,
    row_of: Vec<u16>,
}

impl Lighting {
    /// PC side: the light tables and each state's `Info` into `out`.
    /// Returns the distinct `Info` rows.
    pub fn write(tables: &LightTables, mesh: &horizon_render_core::mesher::MeshTables, info: &[Info], out: &Path) -> std::io::Result<usize> {
        let mut rows: Vec<Info> = Vec::new();
        let mut row_of = Vec::with_capacity(info.len() * 2);
        for i in info {
            let r = rows.iter().position(|x| x == i).unwrap_or_else(|| {
                rows.push(*i);
                rows.len() - 1
            });
            row_of.extend((r as u16).to_le_bytes());
        }
        let mut w = horizon_core::pack::Writer::new();
        w.tag(TAG);
        tables.nspire_pack(&mut w);
        w.seq(&rows, |w, r| {
            let flags = u8::from(r.solid) | u8::from(r.full) << 1 | u8::from(r.permeable) << 2 | u8::from(r.emissive) << 3 | u8::from(r.ao) << 4 | u8::from(r.offset.is_some()) << 5;
            w.u8(flags);
            w.u8(r.emission);
            w.f32(r.shade);
            if let Some((h, v)) = r.offset {
                w.f32(h);
                w.f32(v);
            }
        });
        w.raw(&row_of);
        mesh.nspire_pack(&mut w);
        std::fs::write(out, &w.bytes)?;
        Ok(rows.len())
    }

    pub fn load(root: &Path) -> Result<Self, Error> {
        let file = horizon_core::nspire_fs::open(&root.join(LIGHT_PACK))?;
        let mut r = horizon_core::pack::Reader::from_read(std::io::BufReader::with_capacity(16 << 10, file));
        let bad = |e| -> Error { format!("{LIGHT_PACK}: {e:?}").into() };
        r.tag(TAG).map_err(bad)?;
        let tables = LightTables::nspire_unpack(&mut r).map_err(bad)?;
        let rows = r
            .seq(|r| {
                let flags = r.u8()?;
                let emission = r.u8()?;
                let shade = r.f32()?;
                let bit = |b: u8| flags >> b & 1 != 0;
                let offset = if bit(5) { Some((r.f32()?, r.f32()?)) } else { None };
                Ok(Info { solid: bit(0), full: bit(1), permeable: bit(2), emissive: bit(3), ao: bit(4), emission, shade, offset })
            })
            .map_err(bad)?;
        let row_of = r.raw().map_err(bad)?.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
        let mesh = horizon_render_core::mesher::MeshTables::nspire_unpack(&mut r).map_err(bad)?;
        Ok(Self { tables, mesh, rows, row_of, sky: true })
    }

    pub fn info(&self, state: u32) -> Info {
        self.row_of.get(state as usize).and_then(|&r| self.rows.get(usize::from(r))).copied().unwrap_or(Info::AIR)
    }

    /// The world's edits since the last call (`World::light_edits`, the ones
    /// that change light: `hasDifferentLightProperties`) and `extra`
    /// relit; the cells whose stored light changed. `force` as `relight`'s:
    /// for light read from a file made before the edits.
    pub fn relight(&self, world: &mut World, extra: &[[i32; 3]], force: bool) -> Vec<[i32; 3]> {
        let edits = std::mem::take(&mut world.light_edits);
        let mut positions: Vec<(i32, i32, i32)> = edits.iter().filter(|e| self.tables.differs(e.1, e.2)).map(|e| e.0).collect();
        positions.extend(extra.iter().map(|p| (p[0], p[1], p[2])));
        positions.sort_unstable();
        positions.dedup();
        if positions.is_empty() {
            return Vec::new();
        }
        // the light before: the sections held (the relighter copies a
        // section it writes when it is shared), within a chunk of the edits
        let mut columns: Vec<(i32, i32)> = positions.iter().flat_map(|p| (-1..=1).flat_map(move |dz| (-1..=1).map(move |dx| ((p.0 >> 4) + dx, (p.2 >> 4) + dz)))).collect();
        columns.sort_unstable();
        columns.dedup();
        let before: HashMap<(i32, i32), Vec<Arc<Section>>> = columns.iter().filter_map(|c| world.chunks.get(c).filter(|ch| ch.lit).map(|ch| (*c, ch.sections.clone()))).collect();
        let mut changed = LightChanges::default();
        relight(&mut world.chunks, &self.tables, self.sky, &positions, force, &mut changed);
        let mut cells = Vec::new();
        for (cx, s, cz) in changed.sections() {
            let (Some(old), Some(chunk)) = (before.get(&(cx, cz)), world.chunks.get(&(cx, cz))) else { continue };
            let (Some(old), Some(new)) = (old.get(s as usize), chunk.sections.get(s as usize)) else { continue };
            if Arc::ptr_eq(old, new) {
                continue;
            }
            let y0 = chunk.min_y() + s * 16;
            for i in 0..4096 {
                if old.light.get(i) != new.light.get(i) {
                    cells.push([cx * 16 + (i & 15) as i32, y0 + (i >> 8) as i32, cz * 16 + (i >> 4 & 15) as i32]);
                }
            }
        }
        cells
    }

    /// A chunk just put in the world, unlit (light 0, `lit`), lit by the
    /// relighter (vanilla's light engine, as an edit is): from its light
    /// sources, and its border cells, which take their neighbours' light in;
    /// its sources' light goes on into the neighbours. Rows `y0..y1` only
    /// (where the Nether has blocks).
    pub fn light_chunk(&self, world: &mut World, cx: i32, cz: i32, y0: i32, y1: i32) {
        // the sources whose light has somewhere to go (a source among the
        // same all round, the inside of a lava sea, takes its light from
        // them: listed, the sea alone grew the list to 192 KB on the
        // calculator) and the open border cells; counted first, so the list
        // is made once at its size
        let mut pass = |out: Option<&mut Vec<(i32, i32, i32)>>| -> usize {
            let mut n = 0;
            let mut out = out;
            for y in y0..y1 {
                for z in 0..16 {
                    for x in 0..16 {
                        let (wx, wz) = (cx * 16 + x, cz * 16 + z);
                        let state = world.block(wx, y, wz).0;
                        let emits = self.tables.emission(state);
                        let border = x == 0 || z == 0 || x == 15 || z == 15;
                        let same_all_round = || [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)].iter().all(|d| world.block(wx + d.0, y + d.1, wz + d.2).0 == state);
                        let wanted = if emits > 0 { !same_all_round() } else { border && self.tables.dampening(state) < 15 };
                        if wanted {
                            n += 1;
                            if let Some(o) = out.as_deref_mut() {
                                o.push((wx, y, wz));
                            }
                        }
                    }
                }
            }
            n
        };
        let n = pass(None);
        let mut positions = Vec::new();
        positions.reserve_exact(n);
        pass(Some(&mut positions));
        let mut changed = LightChanges::default();
        relight(&mut world.chunks, &self.tables, self.sky, &positions, false, &mut changed);
    }

    fn at(&self, world: &World, p: [i32; 3]) -> Info {
        self.info(world.block(p[0], p[1], p[2]).0)
    }
    /// `LightCoordsUtil.getLightCoords`: light at `p` as seen through `state`
    /// (block level << 4 | sky level << 20).
    pub fn coords(&self, world: &World, state: &Info, p: [i32; 3]) -> u32 {
        if state.emissive {
            return FULL_BRIGHT;
        }
        let packed = world.light(p[0], p[1], p[2]);
        let block = u32::from((packed & 15).max(state.emission));
        block << 4 | u32::from(packed >> 4) << 20
    }

    /// `prepareQuadAmbientOcclusion`: per-vertex AO brightness (before
    /// `ARGB.gray`) and smooth light coords, by vertex index.
    pub fn ambient_occlusion(&self, world: &World, own: &Info, pos: [i32; 3], positions: &[[f32; 3]; 4], face: usize) -> ([f32; 4], [u32; 4]) {
        let shape = shape(positions, face, own.full);
        let base = if shape.cubic { step(pos, face) } else { pos };
        let adjacency = &ADJACENCY[face];
        let corner = |i: usize| step(base, adjacency.corners[i]);
        let sample = |p: [i32; 3]| {
            let s = self.at(world, p);
            (self.coords(world, &s, p), s.shade)
        };
        let (light0, shade0) = sample(corner(0));
        let (light1, shade1) = sample(corner(1));
        let (light2, shade2) = sample(corner(2));
        let (light3, shade3) = sample(corner(3));
        let permeable = |i: usize| self.at(world, step(corner(i), face)).permeable;
        let (p0, p1, p2, p3) = (permeable(0), permeable(1), permeable(2), permeable(3));
        let diagonal = |a: usize, b: usize, open: bool| if open { sample(step(corner(a), adjacency.corners[b])) } else { (light0, shade0) };
        let (light02, shade02) = diagonal(0, 2, p2 || p0);
        let (light03, shade03) = diagonal(0, 3, p3 || p0);
        let (light12, shade12) = diagonal(1, 2, p2 || p1);
        let (light13, shade13) = diagonal(1, 3, p3 || p1);
        let next = step(pos, face);
        let next_state = self.at(world, next);
        let light_center = if shape.cubic || !next_state.solid { self.coords(world, &next_state, next) } else { self.coords(world, own, pos) };
        let shade_center = if shape.cubic { self.at(world, base).shade } else { own.shade };
        let ao = [
            (shade3 + shade0 + shade03 + shade_center) * 0.25,
            (shade2 + shade0 + shade02 + shade_center) * 0.25,
            (shade2 + shade1 + shade12 + shade_center) * 0.25,
            (shade3 + shade1 + shade13 + shade_center) * 0.25,
        ];
        let blended = [
            smooth_blend(light3, light0, light03, light_center),
            smooth_blend(light2, light0, light02, light_center),
            smooth_blend(light2, light1, light12, light_center),
            smooth_blend(light3, light1, light13, light_center),
        ];
        let mut brightness = [0f32; 4];
        let mut light = [0u32; 4];
        for (k, &vertex) in adjacency.remap.iter().enumerate() {
            if shape.partial {
                let f = |i: usize| shape.bounds[adjacency.weights[k][i] as usize];
                let w = [f(0) * f(1), f(2) * f(3), f(4) * f(5), f(6) * f(7)];
                brightness[vertex] = (ao[0] * w[0] + ao[1] * w[1] + ao[2] * w[2] + ao[3] * w[3]).clamp(0.0, 1.0);
                light[vertex] = weighted_blend(blended, w);
            } else {
                brightness[vertex] = ao[k];
                light[vertex] = blended[k];
            }
        }
        (brightness, light)
    }
}

/// `LightCoordsUtil.FULL_BRIGHT`.
pub const FULL_BRIGHT: u32 = 0x00F0_00F0;

/// The brighter of a light coords' sky and block level.
pub fn level(coords: u32) -> usize {
    ((coords >> 20 & 15).max(coords >> 4 & 15)) as usize
}

/// `ARGB.gray` channel: `Mth.floor(brightness * 255)`.
pub fn gray(brightness: f32) -> u32 {
    (brightness * 255.0).floor().clamp(0.0, 255.0) as u32
}

// Faces in `Direction` order.
pub const DOWN: usize = 0;
pub const UP: usize = 1;
pub const NORTH: usize = 2;
pub const SOUTH: usize = 3;
pub const WEST: usize = 4;
pub const EAST: usize = 5;
const NORMAL: [[i32; 3]; 6] = [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]];

pub fn step(p: [i32; 3], face: usize) -> [i32; 3] {
    let n = NORMAL[face];
    [p[0] + n[0], p[1] + n[1], p[2] + n[2]]
}

/// The face a quad looks to (`Direction.getNearest` of its normal),
/// positions in 1/1024 block, wound as Horizon's mesher winds them.
pub fn facing(p: &[[i16; 3]; 4]) -> usize {
    let e1: [i64; 3] = [0, 1, 2].map(|a| i64::from(p[1][a] - p[0][a]));
    let e2: [i64; 3] = [0, 1, 2].map(|a| i64::from(p[2][a] - p[0][a]));
    let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
    let axis = (0..3).max_by_key(|&a| n[a].abs()).unwrap();
    match (axis, n[axis] > 0) {
        (0, true) => EAST,
        (0, false) => WEST,
        (1, true) => UP,
        (1, false) => DOWN,
        (_, true) => SOUTH,
        (_, false) => NORTH,
    }
}

/// `LightCoordsUtil.smoothBlend`: zero samples take the centre; samples without
/// sky light borrow the centre's sky.
fn smooth_blend(mut a: u32, mut b: u32, mut c: u32, center: u32) -> u32 {
    if center >> 20 & 15 > 2 || center >> 4 & 15 > 2 {
        for n in [&mut a, &mut b, &mut c] {
            if *n == 0 {
                *n = center;
            } else if *n >> 20 & 15 == 0 {
                *n |= center & 0x00FF_0000;
            }
        }
    }
    (a + b + c + center) >> 2 & 0x00FF_00FF
}
/// `LightCoordsUtil.smoothWeightedBlend` (Java float sums and int narrowing).
fn weighted_blend(c: [u32; 4], w: [f32; 4]) -> u32 {
    let channel = |shift: u32| {
        let v = |i: usize| (c[i] >> shift & 0xFF) as f32 * w[i];
        (v(0) + v(1) + v(2) + v(3)) as i32 as u32 & 0xFF
    };
    channel(0) | channel(16) << 16
}

// SizeInfo indices into the face shape.
const S_DOWN: u8 = 0;
const S_UP: u8 = 1;
const S_NORTH: u8 = 2;
const S_SOUTH: u8 = 3;
const S_WEST: u8 = 4;
const S_EAST: u8 = 5;
const FLIP_DOWN: u8 = 6;
const FLIP_UP: u8 = 7;
const FLIP_NORTH: u8 = 8;
const FLIP_SOUTH: u8 = 9;
const FLIP_WEST: u8 = 10;
const FLIP_EAST: u8 = 11;
struct Adjacency {
    corners: [usize; 4],
    /// Face-shape factor pairs for each vertex's four corner weights.
    weights: [[u8; 8]; 4],
    /// Output vertex for each of the four computed corners.
    remap: [usize; 4],
}
const ADJACENCY: [Adjacency; 6] = [
    // down
    Adjacency {
        corners: [WEST, EAST, NORTH, SOUTH],
        weights: [
            [FLIP_WEST, S_SOUTH, FLIP_WEST, FLIP_SOUTH, S_WEST, FLIP_SOUTH, S_WEST, S_SOUTH],
            [FLIP_WEST, S_NORTH, FLIP_WEST, FLIP_NORTH, S_WEST, FLIP_NORTH, S_WEST, S_NORTH],
            [FLIP_EAST, S_NORTH, FLIP_EAST, FLIP_NORTH, S_EAST, FLIP_NORTH, S_EAST, S_NORTH],
            [FLIP_EAST, S_SOUTH, FLIP_EAST, FLIP_SOUTH, S_EAST, FLIP_SOUTH, S_EAST, S_SOUTH],
        ],
        remap: [0, 1, 2, 3],
    },
    // up
    Adjacency {
        corners: [EAST, WEST, NORTH, SOUTH],
        weights: [
            [S_EAST, S_SOUTH, S_EAST, FLIP_SOUTH, FLIP_EAST, FLIP_SOUTH, FLIP_EAST, S_SOUTH],
            [S_EAST, S_NORTH, S_EAST, FLIP_NORTH, FLIP_EAST, FLIP_NORTH, FLIP_EAST, S_NORTH],
            [S_WEST, S_NORTH, S_WEST, FLIP_NORTH, FLIP_WEST, FLIP_NORTH, FLIP_WEST, S_NORTH],
            [S_WEST, S_SOUTH, S_WEST, FLIP_SOUTH, FLIP_WEST, FLIP_SOUTH, FLIP_WEST, S_SOUTH],
        ],
        remap: [2, 3, 0, 1],
    },
    // north
    Adjacency {
        corners: [UP, DOWN, EAST, WEST],
        weights: [
            [S_UP, FLIP_WEST, S_UP, S_WEST, FLIP_UP, S_WEST, FLIP_UP, FLIP_WEST],
            [S_UP, FLIP_EAST, S_UP, S_EAST, FLIP_UP, S_EAST, FLIP_UP, FLIP_EAST],
            [S_DOWN, FLIP_EAST, S_DOWN, S_EAST, FLIP_DOWN, S_EAST, FLIP_DOWN, FLIP_EAST],
            [S_DOWN, FLIP_WEST, S_DOWN, S_WEST, FLIP_DOWN, S_WEST, FLIP_DOWN, FLIP_WEST],
        ],
        remap: [3, 0, 1, 2],
    },
    // south
    Adjacency {
        corners: [WEST, EAST, DOWN, UP],
        weights: [
            [S_UP, FLIP_WEST, FLIP_UP, FLIP_WEST, FLIP_UP, S_WEST, S_UP, S_WEST],
            [S_DOWN, FLIP_WEST, FLIP_DOWN, FLIP_WEST, FLIP_DOWN, S_WEST, S_DOWN, S_WEST],
            [S_DOWN, FLIP_EAST, FLIP_DOWN, FLIP_EAST, FLIP_DOWN, S_EAST, S_DOWN, S_EAST],
            [S_UP, FLIP_EAST, FLIP_UP, FLIP_EAST, FLIP_UP, S_EAST, S_UP, S_EAST],
        ],
        remap: [0, 1, 2, 3],
    },
    // west
    Adjacency {
        corners: [UP, DOWN, NORTH, SOUTH],
        weights: [
            [S_UP, S_SOUTH, S_UP, FLIP_SOUTH, FLIP_UP, FLIP_SOUTH, FLIP_UP, S_SOUTH],
            [S_UP, S_NORTH, S_UP, FLIP_NORTH, FLIP_UP, FLIP_NORTH, FLIP_UP, S_NORTH],
            [S_DOWN, S_NORTH, S_DOWN, FLIP_NORTH, FLIP_DOWN, FLIP_NORTH, FLIP_DOWN, S_NORTH],
            [S_DOWN, S_SOUTH, S_DOWN, FLIP_SOUTH, FLIP_DOWN, FLIP_SOUTH, FLIP_DOWN, S_SOUTH],
        ],
        remap: [3, 0, 1, 2],
    },
    // east
    Adjacency {
        corners: [DOWN, UP, NORTH, SOUTH],
        weights: [
            [FLIP_DOWN, S_SOUTH, FLIP_DOWN, FLIP_SOUTH, S_DOWN, FLIP_SOUTH, S_DOWN, S_SOUTH],
            [FLIP_DOWN, S_NORTH, FLIP_DOWN, FLIP_NORTH, S_DOWN, FLIP_NORTH, S_DOWN, S_NORTH],
            [FLIP_UP, S_NORTH, FLIP_UP, FLIP_NORTH, S_UP, FLIP_NORTH, S_UP, S_NORTH],
            [FLIP_UP, S_SOUTH, FLIP_UP, FLIP_SOUTH, S_UP, FLIP_SOUTH, S_UP, S_SOUTH],
        ],
        remap: [1, 2, 3, 0],
    },
];

/// `prepareQuadShape`: the quad's bounds, whether it is partial (smaller than
/// the block face) and whether it is cubic (flush with the block boundary, or
/// flat on a full collision shape).
struct Shape {
    bounds: [f32; 12],
    partial: bool,
    cubic: bool,
}
fn shape(positions: &[[f32; 3]; 4], face: usize, full: bool) -> Shape {
    let (mut min, mut max) = ([32f32; 3], [-32f32; 3]);
    for p in positions {
        for i in 0..3 {
            min[i] = min[i].min(p[i]);
            max[i] = max[i].max(p[i]);
        }
    }
    let mut bounds = [0f32; 12];
    for (index, value) in [(S_WEST, min[0]), (S_EAST, max[0]), (S_DOWN, min[1]), (S_UP, max[1]), (S_NORTH, min[2]), (S_SOUTH, max[2])] {
        bounds[index as usize] = value;
        bounds[index as usize + 6] = 1.0 - value;
    }
    let (lo, hi) = (1.0e-4f32, 0.9999f32);
    let partial = |a: usize, b: usize| min[a] >= lo || min[b] >= lo || max[a] <= hi || max[b] <= hi;
    let (partial, cubic) = match face {
        DOWN => (partial(0, 2), min[1] == max[1] && (min[1] < lo || full)),
        UP => (partial(0, 2), min[1] == max[1] && (max[1] > hi || full)),
        NORTH => (partial(0, 1), min[2] == max[2] && (min[2] < lo || full)),
        SOUTH => (partial(0, 1), min[2] == max[2] && (max[2] > hi || full)),
        WEST => (partial(1, 2), min[0] == max[0] && (min[0] < lo || full)),
        _ => (partial(1, 2), min[0] == max[0] && (max[0] > hi || full)),
    };
    Shape { bounds, partial, cubic }
}

/// Where `tesselateFlat` reads the light of a quad of a block at `pos`: the
/// neighbour on its cull face, else `prepareQuadFlat`'s choice (the neighbour
/// when the quad is cubic, else the block itself).
pub fn flat_position(pos: [i32; 3], positions: &[[f32; 3]; 4], face: usize, cull: Option<usize>, full: bool) -> [i32; 3] {
    match cull {
        Some(d) => step(pos, d),
        None if shape(positions, face, full).cubic => step(pos, face),
        None => pos,
    }
}
