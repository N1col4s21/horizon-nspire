//! Vanilla's structures on the endless world: Horizon's own structure code
//! (`StructureRegistry`, `create_starts`, `place_in_chunk`: villages,
//! outposts, trial chambers, strongholds, mineshafts, temples, shipwrecks,
//! ruins, portals... with the game's templates and processors) driven by
//! the port's terrain instead of vanilla's noise: the start's checks read
//! the endless generator's columns (`StartContext`), the pieces are written
//! into the chunk's blocks as it is made (`FeatureWorld`).
//!
//! The light part (the structure sets and definitions, which chunks start
//! one) is kept; the heavy part (template pools, state transforms, the
//! templates read) only while a structure is being made near the player,
//! then let go, as the mob loot is.
use horizon_core::position::ChunkPos;
use horizon_core::random::{LegacyRandom, RandomSource, WorldgenRandom, XoroshiroRandom};
use horizon_world::heightmap::HeightmapType;
use horizon_world::nbt::{Compound, Tag};
use horizon_world::registry::{BlockRegistry, BlockStateId};
use horizon_world::worldgen::anchor::WorldGenerationContext;
use horizon_world::worldgen::biome::BiomeId;
use horizon_world::worldgen::block_feature::FeatureBlockBindings;
use horizon_world::worldgen::feature::FeatureWorld;
use horizon_world::worldgen::placement::{PlacementContext, PlacementQueryError};
use horizon_world::worldgen::structure::jigsaw::JigsawContext;
use horizon_world::worldgen::structure::legacy::SolidRender;
use horizon_world::worldgen::structure::start::{self, NoiseBlock, NoiseColumn, Rings, StartContext, StructureRegistry, StructureStart};
use horizon_world::worldgen::structure::{BoundingBox, StateTransforms, StructureResources};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The folder (under the data) with the structures' data: the bundles
/// (`structures.json`, `structure_sets.json`, `template_pools.json`,
/// `processor_lists.json`, `biome_tags.json`, `block_tags.json`), the
/// state transforms (`structure-blocks.json`) and the templates
/// (`templates/minecraft/...nbt`).
pub const DIR: &str = "structures";
const MIN_Y: i32 = -64;
const HEIGHT: i32 = 384;
/// vanilla's sea level (the endless world's water reaches y 62)
const SEA_LEVEL: i32 = 63;
/// `ChunkGenerator`'s structure references: the starts of the chunks this
/// far around one may reach into it
const REACH: i32 = 8;
/// Ticks of world making without a structure before the heavy part goes.
const KEPT: u32 = 600;
/// Starts kept (by chunk) before the cache is emptied.
const STARTS_KEPT: usize = 1600;
/// How far the land is blended into a rigid piece's ground (blocks).
pub const BEARD: i32 = 6;

thread_local! {
    static TRACE: std::cell::RefCell<Option<&'static mut dyn FnMut(&str)>> = const { std::cell::RefCell::new(None) };
}
fn trace(s: &str) {
    TRACE.with(|t| {
        if let Some(f) = t.borrow_mut().as_mut() {
            f(s)
        }
    });
}

/// The world's Generate Structures (`WorldGenSettings.generate_features`):
/// set before its land is made.
pub static ENABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// The terrain the structures stand on: a column's top block and biome
/// (an index into the generator's biome names).
pub trait Terrain {
    fn column(&self, x: i32, z: i32) -> (i32, usize);
}

/// What the structures left in a chunk besides blocks.
#[derive(Default, Debug)]
pub struct Placed {
    /// containers with a loot table, rolled when first opened (`RandomizableContainer`)
    pub loot: Vec<([i32; 3], String, i64)>,
    /// spawners and the mob each makes
    pub spawners: Vec<([i32; 3], String)>,
    /// entities from templates (villagers, iron golems, cats, armour stands...)
    pub entities: Vec<Compound>,
    /// how many pieces were placed
    pub pieces: usize,
    /// the highest block the structures may have placed
    pub top: Option<i32>,
}

/// A start as the cache keeps it: a jigsaw structure's pieces as their
/// saved form and box (their templates are read again, piece by piece, for
/// the chunks they reach: a village's all decoded held ~6 MB), other
/// structures' pieces as made.
pub struct Kept {
    pub structure: usize,
    chunk: ChunkPos,
    /// each piece's box
    pub boxes: Vec<BoundingBox>,
    /// a jigsaw structure's pieces, saved (`PoolElementStructurePiece`'s tag as JSON)
    saved: Vec<Box<str>>,
    /// the start, when it isn't a jigsaw structure
    made: Option<StructureStart>,
    /// a rigid piece's ground level delta (None: a piece that follows the
    /// land), for the terrain made to meet it (`Beardifier`)
    rigid: Vec<Option<i32>>,
    /// the structure's terrain adaptation is a beard (`beard_thin`, `beard_box`)
    beard: bool,
}

/// `tag_json` (generator_structures.rs): NBT as the JSON `PoolPiece::from_saved` reads.
fn tag_json(tag: &Tag) -> serde_json::Value {
    use serde_json::Value;
    match tag {
        Tag::Byte(v) => Value::from(i64::from(*v)),
        Tag::Short(v) => Value::from(i64::from(*v)),
        Tag::Int(v) => Value::from(i64::from(*v)),
        Tag::Long(v) => Value::from(*v),
        Tag::Float(bits) => Value::from(f64::from(f32::from_bits(*bits))),
        Tag::Double(bits) => Value::from(f64::from_bits(*bits)),
        Tag::String(s) => Value::from(s.to_string_lossy()),
        Tag::List(items) => Value::Array(items.iter().map(tag_json).collect()),
        Tag::ByteArray(v) => Value::Array(v.iter().map(|b| Value::from(i64::from(*b))).collect()),
        Tag::IntArray(v) => Value::Array(v.iter().map(|i| Value::from(i64::from(*i))).collect()),
        Tag::LongArray(v) => Value::Array(v.iter().map(|i| Value::from(*i)).collect()),
        Tag::Compound(map) => Value::Object(map.iter().map(|(k, v)| (k.to_string_lossy(), tag_json(v))).collect()),
        Tag::End => Value::Null,
    }
}

impl Kept {
    fn of(start: StructureStart, beard: bool) -> Self {
        let boxes: Vec<BoundingBox> = start.pieces.iter().map(|p| p.bounding_box()).collect();
        let rigid = start
            .pieces
            .iter()
            .map(|p| match p {
                start::Piece::Pool(pp) if pp.element.projection() == horizon_world::worldgen::structure::jigsaw::Projection::Rigid => Some(pp.ground_level_delta),
                _ => None,
            })
            .collect();
        let jigsaw = !start.pieces.is_empty() && start.pieces.iter().all(|p| matches!(p, start::Piece::Pool(_)));
        if jigsaw {
            let saved = start
                .pieces
                .iter()
                .filter_map(|p| match p {
                    start::Piece::Pool(pp) => Some(tag_json(&Tag::Compound(pp.save())).to_string().into_boxed_str()),
                    _ => None,
                })
                .collect();
            Self { structure: start.structure, chunk: start.chunk, boxes, saved, made: None, rigid, beard }
        } else {
            Self { structure: start.structure, chunk: start.chunk, boxes, saved: Vec::new(), made: Some(start), rigid, beard }
        }
    }
}

struct Heavy {
    registry: StructureRegistry,
    resources: Arc<StructureResources>,
    bindings: FeatureBlockBindings<'static>,
}

pub struct Structures {
    root: PathBuf,
    seed: i64,
    blocks: &'static BlockRegistry,
    light: StructureRegistry,
    possible: Vec<usize>,
    rings: Rings,
    by_step: Vec<Vec<usize>>,
    heavy: Option<Heavy>,
    idle: u32,
    starts: HashMap<(i32, i32), Arc<Vec<Arc<Kept>>>>,
    biomes: Vec<String>,
    /// structures made so far (the log)
    pub made: Vec<String>,
}

fn bundle(path: &Path) -> std::io::Result<BTreeMap<String, String>> {
    let text = horizon_core::nspire_fs::read_to_string(path)?;
    serde_json::from_str(&text).map_err(|e| std::io::Error::other(format!("{}: {e}", path.display())))
}

/// A tag bundle's tags, each with its entries (other tags' too).
fn resolve_tags(raw: &BTreeMap<String, String>) -> BTreeMap<String, Vec<String>> {
    fn walk(name: &str, raw: &BTreeMap<String, String>, seen: &mut BTreeSet<String>, out: &mut Vec<String>) {
        if !seen.insert(name.to_string()) {
            return;
        }
        let Some(v) = raw.get(name).and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok()) else { return };
        for e in v["values"].as_array().into_iter().flatten() {
            let id = e.as_str().or_else(|| e["id"].as_str()).unwrap_or_default();
            match id.strip_prefix('#') {
                Some(t) => walk(t, raw, seen, out),
                None => out.push(id.to_string()),
            }
        }
    }
    raw.keys()
        .map(|k| {
            let mut out = Vec::new();
            walk(k, raw, &mut BTreeSet::new(), &mut out);
            (k.clone(), out)
        })
        .collect()
}

impl Structures {
    /// The light part from `root/structures`; `biomes` are the generator's
    /// biome names (their index is the `Terrain`'s).
    pub fn open(root: &Path, seed: i64, blocks: &'static BlockRegistry, biomes: &[&str]) -> std::io::Result<Self> {
        if !ENABLED.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(std::io::Error::other("Generate Structures is off"));
        }
        let dir = root.join(DIR);
        let structures = bundle(&dir.join("structures.json"))?;
        let sets = bundle(&dir.join("structure_sets.json"))?;
        let biome_names: Vec<String> = biomes.iter().map(|s| s.to_string()).collect();
        let light = Self::registry(&dir, &structures, &sets, BTreeMap::new(), &biome_names)?;
        // the sets a structure of them can stand in one of these biomes
        let possible: Vec<usize> = (0..light.sets.len()).filter(|&i| light.sets[i].structures.iter().any(|(s, _)| !light.structures[*s].biomes.is_empty())).collect();
        if std::env::var_os("HZ_SDEBUG").is_some() {
            for (i, set) in light.sets.iter().enumerate() {
                let names: Vec<String> = set.structures.iter().map(|(st, _)| format!("{}({} biomes)", light.structures[*st].name, light.structures[*st].biomes.len())).collect();
                eprintln!("structures: set {} {} possible {}: {}", i, set.name, possible.contains(&i), names.join(", "));
            }
        }
        let mut by_step = vec![Vec::new(); start::STEPS.len()];
        for (i, def) in light.structures.iter().enumerate() {
            by_step[def.step].push(i);
        }
        // the strongholds' rings: as the ender eyes find them (ender.rs)
        let mut rings = Rings::new();
        for set in &light.sets {
            if set.name == "minecraft:strongholds" {
                rings.insert(set.name.clone(), crate::ender::stronghold_chunks(seed).into_iter().map(|[x, z]| ChunkPos::new(x, z)).collect());
            }
        }
        Ok(Self {
            root: dir,
            seed,
            blocks,
            light,
            possible,
            rings,
            by_step,
            heavy: None,
            idle: 0,
            starts: HashMap::new(),
            biomes: biome_names,
            made: Vec::new(),
        })
    }

    fn registry(dir: &Path, structures: &BTreeMap<String, String>, sets: &BTreeMap<String, String>, pools: BTreeMap<String, String>, biomes: &[String]) -> std::io::Result<StructureRegistry> {
        let tags = resolve_tags(&bundle(&dir.join("biome_tags.json"))?);
        let index = |name: &str| biomes.iter().position(|b| b == name).map(|i| BiomeId(i as u32));
        let biome_set = |v: &serde_json::Value| -> Result<BTreeSet<BiomeId>, horizon_world::worldgen::DecodeError> {
            let mut out = BTreeSet::new();
            let mut one = |s: &str| match s.strip_prefix('#') {
                Some(t) => out.extend(tags.get(t).into_iter().flatten().filter_map(|n| index(n))),
                None => out.extend(index(s)),
            };
            match v {
                serde_json::Value::String(s) => one(s),
                serde_json::Value::Array(a) => a.iter().filter_map(|e| e.as_str()).for_each(&mut one),
                _ => {}
            }
            Ok(out)
        };
        StructureRegistry::new(structures, sets, pools, &biome_set).map_err(|e| std::io::Error::other(format!("structures: {e}")))
    }

    /// The heavy part, read when a structure is to be made.
    fn heavy(&mut self) -> std::io::Result<&Heavy> {
        self.load_heavy()?;
        Ok(self.heavy.as_ref().unwrap())
    }
    /// (memory tests) the heavy part read now, its stages reported to `mark`
    pub fn load_heavy_traced(&mut self, mark: &mut dyn FnMut(&str)) -> std::io::Result<()> {
        TRACE.with(|t| *t.borrow_mut() = Some(unsafe { std::mem::transmute::<&mut dyn FnMut(&str), &'static mut dyn FnMut(&str)>(mark) }));
        let r = self.load_heavy();
        TRACE.with(|t| *t.borrow_mut() = None);
        r
    }
    fn load_heavy(&mut self) -> std::io::Result<()> {
        self.idle = 0;
        if self.heavy.is_none() {
            let dir = &self.root;
            let structures = bundle(&dir.join("structures.json"))?;
            let sets = bundle(&dir.join("structure_sets.json"))?;
            let pools = bundle(&dir.join("template_pools.json"))?;
            let registry = Self::registry(dir, &structures, &sets, pools, &self.biomes)?;
            trace("registry with pools");
            let block_tags = resolve_tags(&bundle(&dir.join("block_tags.json"))?);
            // the packed table (its JSON's value tree alone is several MB)
            let transforms = match horizon_core::nspire_fs::read(&dir.join("structure-blocks.pack")) {
                Ok(bytes) => StateTransforms::nspire_unpack(&mut horizon_core::pack::Reader::new(&bytes)).map_err(|e| std::io::Error::other(format!("structure-blocks.pack: {e}")))?,
                Err(_) => StateTransforms::from_json(&horizon_core::nspire_fs::read_to_string(&dir.join("structure-blocks.json"))?, self.blocks.len())
                    .map_err(|e| std::io::Error::other(format!("structure-blocks: {e}")))?,
            };
            trace("transforms");
            let lists = bundle(&dir.join("processor_lists.json"))?;
            let resources = Arc::new(StructureResources::new(self.blocks, transforms, &dir.join("templates"), lists, &block_tags));
            trace("resources");
            // the integer properties (`age`, `level`...): the codec reads their values as numbers
            // (block, property) pairs whose every value is a number, as `GeneratorData` makes them
            let mut values = BTreeMap::<(String, String), bool>::new();
            for id in 0..self.blocks.len() {
                if let Some(st) = self.blocks.state(BlockStateId(id as u32)) {
                    for (k, v) in &st.properties {
                        let integer = !v.is_empty() && v.trim_start_matches('-').bytes().all(|b| b.is_ascii_digit());
                        *values.entry((st.name.to_string(), k.to_string())).or_insert(true) &= integer;
                    }
                }
            }
            let integers: BTreeSet<(String, String)> = values.into_iter().filter_map(|(k, i)| i.then_some(k)).collect();
            let bindings = FeatureBlockBindings::with_tags(self.blocks, integers, &block_tags).map_err(|e| std::io::Error::other(format!("bindings: {e}")))?;
            let bindings = bindings.with_structures(resources.clone());
            trace("bindings");
            self.heavy = Some(Heavy { registry, resources, bindings });
        }
        Ok(())
    }

    /// Called a tick: the heavy part goes when unused for a while.
    pub fn tick(&mut self) {
        self.idle += 1;
        if self.idle > KEPT && self.heavy.is_some() {
            self.heavy = None;
        }
    }

    /// The starts chunk `x z` owns (vanilla's `createStructures`), cached.
    fn starts_at(&mut self, terrain: &dyn Terrain, x: i32, z: i32) -> Arc<Vec<Arc<Kept>>> {
        if let Some(s) = self.starts.get(&(x, z)) {
            return s.clone();
        }
        // which sets place a start here: cheap, without the heavy part
        let sets: Vec<usize> = self.possible.iter().copied().filter(|&i| self.light.is_structure_chunk(&self.light.sets[i], self.seed, x, z, &self.rings)).collect();
        let starts = if sets.is_empty() {
            Vec::new()
        } else {
            let seed = self.seed;
            match self.load_heavy().map(|_| self.heavy.as_ref().unwrap()) {
                Ok(h) => {
                    let mut ctx = Ctx { terrain, seed, valid: None };
                    let made = start::create_starts(&h.registry, &h.resources, &h.bindings, &mut ctx, &sets, &self.rings, ChunkPos::new(x, z));
                    // the pools and templates tried let go: the start keeps those it uses
                    h.registry.pools.nspire_forget();
                    h.resources.nspire_forget_templates();
                    made.into_iter()
                        .map(|s| {
                            use horizon_core::density::TerrainAdjustment as T;
                            let beard = matches!(h.registry.structures[s.structure].terrain, T::BeardThin | T::BeardBox);
                            Arc::new(Kept::of(s, beard))
                        })
                        .collect()
                }
                Err(e) => {
                    if std::env::var_os("HZ_SDEBUG").is_some() {
                        eprintln!("structures: heavy part failed: {e}");
                    }
                    Vec::new()
                }
            }
        };
        if !sets.is_empty() && std::env::var_os("HZ_SDEBUG").is_some() {
            eprintln!("structures: chunk {x} {z}: sets {:?} -> {} starts", sets.iter().map(|&i| self.light.sets[i].name.as_str()).collect::<Vec<_>>(), starts.len());
        }
        if self.starts.len() > STARTS_KEPT {
            // those far from here go (with the templates their pieces hold)
            self.starts.retain(|&(sx, sz), _| (sx - x).abs() <= 3 * REACH && (sz - z).abs() <= 3 * REACH);
        }
        let starts = Arc::new(starts);
        self.starts.insert((x, z), starts.clone());
        starts
    }

    /// The starts reaching into chunk `cx cz` and the highest block they
    /// may place there (None: no structure here).
    pub fn references(&mut self, terrain: &dyn Terrain, cx: i32, cz: i32) -> (Vec<Arc<Kept>>, Option<i32>) {
        let chunk_box = chunk_box(cx, cz);
        let mut out = Vec::new();
        let mut top: Option<i32> = None;
        for z in cz - REACH..=cz + REACH {
            for x in cx - REACH..=cx + REACH {
                for s in self.starts_at(terrain, x, z).iter() {
                    let mut hit = false;
                    for b in &s.boxes {
                        if b.intersects(&chunk_box) {
                            hit = true;
                            top = Some(top.map_or(b.max[1], |t| t.max(b.max[1])));
                        }
                    }
                    if hit {
                        out.push(s.clone());
                    }
                }
            }
        }
        (out, top)
    }

    /// The starts' pieces written into chunk `cx cz`'s blocks (`cells`,
    /// y from -64 to `cap`), in vanilla's step order with its decoration
    /// random (`ChunkGenerator.applyBiomeDecoration`).
    pub fn place(&mut self, terrain: &dyn Terrain, cx: i32, cz: i32, refs: &[Arc<Kept>], cells: &mut [u16], cap: i32, out: &mut Placed) {
        if refs.is_empty() {
            return;
        }
        let seed = self.seed;
        let by_step = self.by_step.clone();
        let Ok(h) = self.heavy() else { return };
        let blocks = h.resources.registry;
        let air = blocks.default_state("minecraft:air").map_or(0, |s| s.0);
        let mut world = Cells { cx, cz, cells, cap, terrain, air, water: blocks.default_state("minecraft:water").map_or(0, |s| s.0), stone: blocks.default_state("minecraft:stone").map_or(0, |s| s.0), resources: &h.resources, seed, out, random: LegacyRandom::new(seed ^ ((cx as i64) << 32) ^ cz as i64) };
        let solid = Solid(&h.resources);
        let mut random = WorldgenRandom::new(XoroshiroRandom::new(0));
        let decoration = random.set_decoration_seed(seed, cx * 16, cz * 16);
        let chunk_box = chunk_box(cx, cz);
        for (step, list) in by_step.iter().enumerate() {
            for (index, &structure) in list.iter().enumerate() {
                random.set_feature_seed(decoration, index as i32, step as i32);
                for k in refs.iter().filter(|s| s.structure == structure) {
                    // a jigsaw start made again from its first piece (the
                    // reference `place_in_chunk` measures from) and those reaching here
                    let rebuilt;
                    let s = match &k.made {
                        Some(s) => s,
                        None => {
                            let pieces: Vec<start::Piece> = k
                                .saved
                                .iter()
                                .zip(&k.boxes)
                                .enumerate()
                                .filter(|(i, (_, b))| *i == 0 || b.intersects(&chunk_box))
                                .filter_map(|(_, (v, _))| {
                                    let v: serde_json::Value = serde_json::from_str(v).ok()?;
                                    horizon_world::worldgen::structure::jigsaw::PoolPiece::from_saved(&v, &h.resources, &h.bindings).ok().map(start::Piece::Pool)
                                })
                                .collect();
                            if pieces.is_empty() {
                                continue;
                            }
                            rebuilt = StructureStart::new(k.structure, &h.registry.structures[k.structure], k.chunk, pieces);
                            &rebuilt
                        }
                    };
                    // features a piece places (a village's hay piles): not made here
                    let mut feature = |_: &mut Cells<'_>, _: &mut WorldgenRandom<XoroshiroRandom>, _: &str, _: [i32; 3]| Ok(false);
                    let _ = start::place_in_chunk(s, &mut world, &h.resources, &solid, &mut random, chunk_box, &mut feature);
                    // (templates a legacy piece read: an igloo's, a shipwreck's)
                    h.resources.nspire_forget_templates();
                    world.out.pieces += k.boxes.iter().filter(|b| b.intersects(&chunk_box)).count();
                }
            }
        }
    }

    /// (memory tests) per structure: starts, pieces, saved JSON bytes
    pub fn stats(&self) -> Vec<(String, usize, usize, usize)> {
        let mut by: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
        for v in self.starts.values() {
            for k in v.iter() {
                let e = by.entry(self.light.structures[k.structure].name.clone()).or_default();
                e.0 += 1;
                e.1 += k.boxes.len();
                e.2 += k.saved.iter().map(|j| j.len()).sum::<usize>();
            }
        }
        by.into_iter().map(|(n, (a, b, c))| (n, a, b, c)).collect()
    }

    /// (memory tests) the heavy part let go, the starts kept
    pub fn forget_heavy_only(&mut self) {
        self.heavy = None;
    }

    /// (memory tests) the starts and templates let go
    pub fn forget(&mut self, templates: bool) {
        self.starts.clear();
        if templates {
            self.heavy = None;
        }
    }

    /// The rigid pieces of bearded structures near chunk `cx cz`: their
    /// footprint (x0 z0 x1 z1) and the y the land should reach under them.
    pub fn beards(refs: &[Arc<Kept>], cx: i32, cz: i32) -> Vec<([i32; 4], i32)> {
        let reach = BoundingBox::new([cx * 16 - BEARD, MIN_Y, cz * 16 - BEARD], [cx * 16 + 15 + BEARD, MIN_Y + HEIGHT - 1, cz * 16 + 15 + BEARD]);
        let mut out = Vec::new();
        for k in refs.iter().filter(|k| k.beard) {
            for (b, r) in k.boxes.iter().zip(&k.rigid) {
                if let Some(delta) = r
                    && b.intersects(&reach)
                {
                    out.push(([b.min[0], b.min[2], b.max[0], b.max[2]], b.min[1] + delta - 1));
                }
            }
        }
        out
    }

    /// The structure names of the starts (the log).
    pub fn names(&self, refs: &[Arc<Kept>]) -> Vec<String> {
        refs.iter().map(|s| self.light.structures.get(s.structure).map_or(String::new(), |d| d.name.clone())).collect()
    }
}

fn chunk_box(cx: i32, cz: i32) -> BoundingBox {
    BoundingBox::new([cx * 16, MIN_Y, cz * 16], [cx * 16 + 15, MIN_Y + HEIGHT - 1, cz * 16 + 15])
}

struct Solid<'a>(&'a StructureResources);
impl SolidRender for Solid<'_> {
    fn solid_render(&self, state: BlockStateId) -> bool {
        self.0.transforms.full_block(state)
    }
}

/// A structure attempt's view of the terrain.
struct Ctx<'a> {
    terrain: &'a dyn Terrain,
    seed: i64,
    valid: Option<BTreeSet<BiomeId>>,
}
impl Ctx<'_> {
    fn column(&self, x: i32, z: i32) -> (i32, usize) {
        self.terrain.column(x, z)
    }
}
impl JigsawContext for Ctx<'_> {
    fn min_y(&self) -> i32 {
        MIN_Y
    }
    fn max_y(&self) -> i32 {
        MIN_Y + HEIGHT - 1
    }
    fn base_height(&mut self, x: i32, z: i32, kind: HeightmapType) -> i32 {
        let (top, _) = self.column(x, z);
        match kind {
            HeightmapType::OceanFloor | HeightmapType::OceanFloorWg => top + 1,
            _ => top.max(SEA_LEVEL - 1) + 1,
        }
    }
    fn column_has_valid_biome(&mut self, x: i32, z: i32, _min_y: i32, _max_y: i32) -> bool {
        let b = BiomeId(self.column(x, z).1 as u32);
        self.valid.as_ref().is_none_or(|v| v.contains(&b))
    }
}
impl StartContext for Ctx<'_> {
    fn seed(&self) -> i64 {
        self.seed
    }
    fn sea_level(&self) -> i32 {
        SEA_LEVEL
    }
    fn base_column(&mut self, x: i32, z: i32, kind: HeightmapType) -> Vec<bool> {
        let (top, _) = self.column(x, z);
        let wet = !matches!(kind, HeightmapType::OceanFloor | HeightmapType::OceanFloorWg);
        (0..HEIGHT).map(|i| {
            let y = MIN_Y + i;
            y <= top || (wet && y < SEA_LEVEL)
        }).collect()
    }
    fn base_columns(&mut self, x: i32, z: i32, kinds: &[HeightmapType]) -> Vec<Vec<bool>> {
        kinds.iter().map(|&k| self.base_column(x, z, k)).collect()
    }
    fn noise_column(&mut self, x: i32, z: i32) -> NoiseColumn {
        let (top, _) = self.column(x, z);
        NoiseColumn {
            min: MIN_Y,
            blocks: (0..HEIGHT).map(|i| {
                let y = MIN_Y + i;
                if y <= top { NoiseBlock::Solid } else if y < SEA_LEVEL { NoiseBlock::Water } else { NoiseBlock::Air }
            }).collect(),
        }
    }
    fn cold_enough_to_snow(&mut self, biome: BiomeId, pos: [i32; 3]) -> bool {
        // snowy plains; stony peaks up high
        biome.0 == 5 || (biome.0 == 8 && pos[1] > 140)
    }
    fn generation(&self) -> WorldGenerationContext {
        WorldGenerationContext::new(MIN_Y, HEIGHT, SEA_LEVEL)
    }
    fn noise_biome(&mut self, q: [i32; 3]) -> BiomeId {
        BiomeId(self.column(q[0] * 4, q[2] * 4).1 as u32)
    }
    fn noise_biomes(&mut self, quarts: &[[i32; 3]]) -> Vec<BiomeId> {
        quarts.iter().map(|&q| self.noise_biome(q)).collect()
    }
    fn set_valid_biomes(&mut self, biomes: Option<&BTreeSet<BiomeId>>) {
        self.valid = biomes.cloned();
    }
}

/// A chunk being made, as the structures write it: its blocks from y -64
/// to `cap`; around it the terrain's columns (read only).
pub struct Cells<'a> {
    cx: i32,
    cz: i32,
    cells: &'a mut [u16],
    cap: i32,
    terrain: &'a dyn Terrain,
    air: u32,
    water: u32,
    stone: u32,
    resources: &'a StructureResources,
    seed: i64,
    out: &'a mut Placed,
    random: LegacyRandom,
}
impl Cells<'_> {
    fn index(&self, [x, y, z]: [i32; 3]) -> Option<usize> {
        let (lx, lz) = (x - self.cx * 16, z - self.cz * 16);
        ((0..16).contains(&lx) && (0..16).contains(&lz) && y >= MIN_Y && y <= self.cap).then(|| ((y - MIN_Y) * 256 + lz * 16 + lx) as usize)
    }
    fn get(&self, p: [i32; 3]) -> u32 {
        if let Some(i) = self.index(p) {
            return u32::from(self.cells[i]);
        }
        let (lx, lz) = (p[0] - self.cx * 16, p[2] - self.cz * 16);
        if (0..16).contains(&lx) && (0..16).contains(&lz) {
            return self.air;
        }
        // beside the chunk: its terrain, roughly
        let (top, _) = self.terrain.column(p[0], p[2]);
        if p[1] <= top { self.stone } else if p[1] < SEA_LEVEL { self.water } else { self.air }
    }
    fn put(&mut self, p: [i32; 3], state: BlockStateId) -> bool {
        match self.index(p) {
            Some(i) => {
                self.cells[i] = state.0 as u16;
                true
            }
            None => false,
        }
    }
}
impl Cells<'_> {
    fn waterlogged(&self, s: BlockStateId) -> bool {
        self.resources.registry.state(s).is_some_and(|st| st.properties.get("waterlogged").map(|v| v.as_str()) == Some("true"))
    }
    /// A state's fluid (`BlockState.getFluidState`): water and lava by their
    /// level, a waterlogged block's water source; from the state, no table.
    fn fluid(&self, s: BlockStateId) -> horizon_world::fluid::FluidState {
        use horizon_world::fluid::{FluidKind, FluidState};
        let Some(st) = self.resources.registry.state(s) else { return FluidState::EMPTY };
        let level = st.properties.get("level").and_then(|v| v.parse::<u8>().ok()).unwrap_or(0);
        let kind = match st.name.as_ref() {
            "minecraft:water" | "minecraft:bubble_column" => FluidKind::Water,
            "minecraft:lava" => FluidKind::Lava,
            _ if st.properties.get("waterlogged").map(|v| v.as_str()) == Some("true") => return FluidState::new(FluidKind::Water, 8, false),
            _ => return FluidState::EMPTY,
        };
        // level 0 a source (8), 1-7 flowing (8 - level), 8+ falling
        if level == 0 {
            FluidState::new(kind, 8, false)
        } else if level >= 8 {
            FluidState::new(kind, 8, true)
        } else {
            FluidState::new(kind, 8 - level, false)
        }
    }
}
impl FeatureWorld for Cells<'_> {
    type Error = PlacementQueryError;
    fn block(&mut self, p: [i32; 3]) -> Result<BlockStateId, Self::Error> {
        Ok(BlockStateId(self.get(p)))
    }
    fn set_block(&mut self, p: [i32; 3], state: BlockStateId, _flags: i32) -> Result<bool, Self::Error> {
        Ok(self.put(p, state))
    }
}
impl PlacementContext for Cells<'_> {
    fn block_state(&mut self, p: [i32; 3]) -> Result<BlockStateId, PlacementQueryError> {
        Ok(BlockStateId(self.get(p)))
    }
    fn set_section_block(&mut self, p: [i32; 3], state: BlockStateId) -> Result<(), PlacementQueryError> {
        self.put(p, state);
        Ok(())
    }
    fn collision_full_block(&mut self, state: BlockStateId, _p: [i32; 3]) -> Result<bool, PlacementQueryError> {
        Ok(self.resources.transforms.full_block(state))
    }
    fn state_collision_empty(&mut self, state: BlockStateId, _p: [i32; 3]) -> Result<bool, PlacementQueryError> {
        Ok(state.0 == self.air || self.fluid(state).kind() != horizon_world::fluid::FluidKind::Empty && !self.waterlogged(state))
    }
    fn world_seed(&mut self) -> Result<i64, PlacementQueryError> {
        Ok(self.seed)
    }
    fn sea_level(&mut self) -> Result<i32, PlacementQueryError> {
        Ok(SEA_LEVEL)
    }
    fn fluid_state(&mut self, p: [i32; 3]) -> Result<horizon_world::fluid::FluidState, PlacementQueryError> {
        Ok(self.fluid(BlockStateId(self.get(p))))
    }
    fn schedule_fluid_tick(&mut self, _p: [i32; 3], _fluid: horizon_world::fluid::FluidKind, _delay: i32) -> Result<(), PlacementQueryError> {
        Ok(())
    }
    fn mark_postprocessing(&mut self, _p: [i32; 3]) -> Result<(), PlacementQueryError> {
        Ok(())
    }
    fn water_at(&mut self, p: [i32; 3]) -> Result<bool, PlacementQueryError> {
        let s = BlockStateId(self.get(p));
        Ok(self.fluid(s).kind() == horizon_world::fluid::FluidKind::Water)
    }
    fn next_world_boolean(&mut self) -> Result<bool, PlacementQueryError> {
        Ok(self.random.next_boolean())
    }
    fn next_world_float(&mut self) -> Result<f32, PlacementQueryError> {
        Ok(self.random.next_float())
    }
    fn next_world_int(&mut self, bound: i32) -> Result<i32, PlacementQueryError> {
        Ok(self.random.next_int_bound(bound.max(1)).unwrap_or(0))
    }
    fn set_block_entity_loot_table(&mut self, p: [i32; 3], table: &str, random: &mut impl RandomSource) -> Result<(), PlacementQueryError> {
        let seed = random.next_long();
        if self.index(p).is_some() {
            self.out.loot.push((p, table.to_string(), seed));
        }
        Ok(())
    }
    fn set_block_entity(&mut self, p: [i32; 3], nbt: Compound) -> Result<(), PlacementQueryError> {
        if self.index(p).is_none() {
            return Ok(());
        }
        if let Some(Tag::String(table)) = nbt.get(&"LootTable".into()) {
            let seed = match nbt.get(&"LootTableSeed".into()) {
                Some(Tag::Long(s)) => *s,
                _ => 0,
            };
            self.out.loot.push((p, table.to_string().unwrap_or_default(), seed));
        }
        // a spawner's mob: SpawnData.entity.id
        if let Some(Tag::Compound(data)) = nbt.get(&"SpawnData".into())
            && let Some(Tag::Compound(e)) = data.get(&"entity".into())
            && let Some(Tag::String(id)) = e.get(&"id".into())
        {
            self.out.spawners.push((p, id.to_string().unwrap_or_default()));
        }
        Ok(())
    }
    fn configure_spawner(&mut self, p: [i32; 3], entity: &str) -> Result<(), PlacementQueryError> {
        if self.index(p).is_some() {
            self.out.spawners.push((p, entity.to_string()));
        }
        Ok(())
    }
    fn add_entity(&mut self, nbt: Compound) -> Result<(), PlacementQueryError> {
        self.out.entities.push(nbt);
        Ok(())
    }
    fn generation(&self) -> WorldGenerationContext {
        WorldGenerationContext::new(MIN_Y, HEIGHT, SEA_LEVEL)
    }
    fn min_y(&mut self) -> Result<i32, PlacementQueryError> {
        Ok(MIN_Y)
    }
    /// The heightmaps: in the chunk from its blocks, beside it the terrain's
    fn height(&mut self, kind: HeightmapType, x: i32, z: i32) -> Result<i32, PlacementQueryError> {
        let floor = matches!(kind, HeightmapType::OceanFloor | HeightmapType::OceanFloorWg);
        if self.index([x, MIN_Y, z]).is_some() {
            let mut y = self.cap;
            while y >= MIN_Y {
                let s = self.get([x, y, z]);
                if s != self.air && !(floor && s == self.water) {
                    return Ok(y + 1);
                }
                y -= 1;
            }
            return Ok(MIN_Y);
        }
        let (top, _) = self.terrain.column(x, z);
        Ok(if floor { top + 1 } else { top.max(SEA_LEVEL - 1) + 1 })
    }
}

impl Terrain for crate::endless::Generator {
    fn column(&self, x: i32, z: i32) -> (i32, usize) {
        self.column_info(x, z)
    }
}
