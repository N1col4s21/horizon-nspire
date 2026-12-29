//! Bind prepared registry states to model choices; bake each transformed model
//! once and share its geometry across positions. Resource failure recovery and
//! resource-pack reloads remain separate work.
use crate::{Result, sprites::Sprites};
use horizon_assets::{
    bake::{BlockModelTransform, ModelQuad, bake_block_model},
    blockstate::{
        BlockStateDefinition, Variant, VariantSet,
        bind::{Properties, PropertySchema, PropertyValues, SelectedModels},
        choice::CompiledChoices,
    },
};
use horizon_core::{
    position::BlockPos,
    random::{LegacyRandom, position_seed},
};
use horizon_world::{
    chunk::BlockState,
    registry::{BlockRegistry, BlockStateId},
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

pub struct BakedFace {
    pub quad: ModelQuad,
    pub layer: u32,
    /// The texels under the quad's UVs are all opaque (`SpriteContents.computeTransparency`):
    /// drawn in the solid layer without an alpha test.
    pub opaque: bool,
    /// Fractional alpha: drawn in the sorted translucent pass.
    pub translucent: bool,
}
pub struct BakedModel {
    pub ambient_occlusion: bool,
    /// The model's particle slot also exists for models without block faces.
    pub particle: Option<u32>,
    pub faces: FaceList,
    pub cube: Option<[super::cube::CubeStyle; 6]>,
}
/// A model's faces: its own list, or (horizon-nspire, see
/// `StateModels::nspire_strip_baking_data`) indices into a pool of distinct
/// faces every model shares: 79,851 faces hold only 46,385 distinct ones.
pub enum FaceList {
    Owned(Vec<BakedFace>),
    Shared(std::sync::Arc<FacePool>, Box<[u32]>),
}
/// horizon-nspire: the pooled faces, in pieces of `FacePool::PIECE` (the
/// calculator's fragmented heap has no room for 46,385 faces in one block).
#[derive(Default)]
pub struct FacePool {
    pieces: Vec<Vec<BakedFace>>,
    len: usize,
}
impl FacePool {
    const PIECE: usize = 512;
    /// Adds a face; its index.
    pub fn push(&mut self, face: BakedFace) -> u32 {
        if self.pieces.last().is_none_or(|p| p.len() == Self::PIECE) {
            self.pieces.push(Vec::with_capacity(Self::PIECE));
        }
        self.pieces.last_mut().unwrap().push(face);
        self.len += 1;
        (self.len - 1) as u32
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    #[inline]
    pub fn get(&self, i: usize) -> &BakedFace {
        &self.pieces[i / Self::PIECE][i % Self::PIECE]
    }
    pub fn iter(&self) -> impl Iterator<Item = &BakedFace> {
        self.pieces.iter().flatten()
    }
    pub fn shrink_to_fit(&mut self) {
        if let Some(p) = self.pieces.last_mut() {
            p.shrink_to_fit();
        }
    }
}
impl FaceList {
    pub fn iter(&self) -> FaceIter<'_> {
        match self {
            Self::Owned(faces) => FaceIter::Owned(faces.iter()),
            Self::Shared(pool, indices) => FaceIter::Shared(pool, indices.iter()),
        }
    }
    pub fn len(&self) -> usize {
        match self {
            Self::Owned(faces) => faces.len(),
            Self::Shared(_, indices) => indices.len(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn clear(&mut self) {
        *self = Self::Owned(Vec::new());
    }
}
impl From<Vec<BakedFace>> for FaceList {
    fn from(faces: Vec<BakedFace>) -> Self {
        Self::Owned(faces)
    }
}
#[derive(Clone)]
pub enum FaceIter<'a> {
    Owned(std::slice::Iter<'a, BakedFace>),
    Shared(&'a FacePool, std::slice::Iter<'a, u32>),
}
impl<'a> Iterator for FaceIter<'a> {
    type Item = &'a BakedFace;
    #[inline]
    fn next(&mut self) -> Option<&'a BakedFace> {
        match self {
            Self::Owned(it) => it.next(),
            Self::Shared(pool, it) => it.next().map(|&i| pool.get(i as usize)),
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            Self::Owned(it) => it.size_hint(),
            Self::Shared(_, it) => it.size_hint(),
        }
    }
}
impl<'a> IntoIterator for &'a FaceList {
    type Item = &'a BakedFace;
    type IntoIter = FaceIter<'a>;
    fn into_iter(self) -> FaceIter<'a> {
        self.iter()
    }
}
type VariantKey = (String, [u8; 3], bool);
/// Empty by default: no state has a model (a dedicated server, which draws
/// nothing).
#[derive(Default)]
pub struct StateModels {
    /// Each definition's choices, a variant standing as its index in `baked`.
    choices: Vec<CompiledChoices<u32>>,
    /// By state id: its definition in `choices` and the models it selects.
    states: Vec<Option<(usize, SelectedModels)>>,
    /// Every transformed model once, with the variant it was baked from.
    baked: Vec<(Variant, BakedModel)>,
}
fn key(variant: &Variant) -> VariantKey {
    (variant.model.clone(), variant.rotations, variant.uv_lock)
}
impl StateModels {
    /// horizon-nspire: (baked models, their faces, states, definitions) for
    /// memory profiling.
    pub fn nspire_stats(&self) -> (usize, usize, usize, usize) {
        let faces = self.baked.iter().map(|(_, m)| m.faces.len()).sum();
        (self.baked.len(), faces, self.states.len(), self.choices.len())
    }
    /// horizon-nspire: the catalog to a pack (horizon_core::pack), after
    /// `nspire_strip_baking_data` (faces pooled): the pool once, then each
    /// model's indices into it.
    pub fn nspire_pack(&self, w: &mut horizon_core::pack::Writer) {
        w.tag("state-models");
        w.seq(&self.choices, |w, c| c.nspire_pack(w));
        w.seq(&self.states, |w, s| {
            w.opt(s.as_ref(), |w, (definition, selected)| {
                w.len(*definition);
                selected.nspire_pack(w);
            })
        });
        let pool = match self.baked.first().map(|(_, m)| &m.faces) {
            Some(FaceList::Shared(pool, _)) => pool.clone(),
            None => std::sync::Arc::new(FacePool::default()),
            Some(FaceList::Owned(_)) => panic!("pack a catalog after nspire_strip_baking_data"),
        };
        w.seq(&self.baked, |w, (variant, model)| {
            variant.nspire_pack(w);
            w.bool(model.ambient_occlusion);
            w.opt(model.particle, |w, p| w.u32(p));
            let FaceList::Shared(own, list) = &model.faces else {
                panic!("pack a catalog after nspire_strip_baking_data");
            };
            assert!(std::sync::Arc::ptr_eq(own, &pool), "one face pool per catalog");
            w.seq(list, |w, i| w.u32(*i));
            w.opt(model.cube.as_ref(), |w, styles| {
                for s in styles {
                    w.u32(s.layer);
                    s.uv.iter().for_each(|v| w.u8(*v as u8));
                    w.u32(s.shade_bits);
                }
            });
        });
        // the pool last: a reader keeping a few states streams past the rest
        w.len(pool.len());
        for face in pool.iter() {
            face.quad.nspire_pack(w);
            w.u32(face.layer);
            w.bool(face.opaque);
            w.bool(face.translucent);
        }
    }
    pub fn nspire_unpack(r: &mut horizon_core::pack::Reader) -> horizon_core::pack::Result<Self> {
        Self::nspire_unpack_for(r, None)
    }
    /// horizon-nspire: `keep`, by state id: the states whose models' faces are
    /// loaded (the others draw nothing). The calculator keeps those of its
    /// world, a few hundred of 35,723.
    pub fn nspire_unpack_for(
        r: &mut horizon_core::pack::Reader,
        keep: Option<&dyn Fn(usize) -> bool>,
    ) -> horizon_core::pack::Result<Self> {
        use horizon_core::pack::PackError;
        r.tag("state-models")?;
        let choices = r.seq(CompiledChoices::nspire_unpack)?;
        let states = r.seq(|r| {
            r.opt(|r| Ok((r.len()?, SelectedModels::nspire_unpack(r)?)))
        })?;
        let mut baked = r.seq(|r| {
            let variant = Variant::nspire_unpack(r)?;
            let ambient_occlusion = r.bool()?;
            let particle = r.opt(|r| r.u32())?;
            let list = r.seq(|r| r.u32())?;
            let cube = r.opt(|r| {
                let mut styles = [super::cube::CubeStyle {
                    layer: 0,
                    uv: [0; 6],
                    shade_bits: 0,
                }; 6];
                for s in &mut styles {
                    s.layer = r.u32()?;
                    for v in &mut s.uv {
                        *v = r.u8()? as i8;
                    }
                    s.shade_bits = r.u32()?;
                }
                Ok(styles)
            })?;
            Ok((variant, ambient_occlusion, particle, list, cube))
        })?;
        // the models the kept states can select, then their faces
        let mut used_model = vec![keep.is_none(); baked.len()];
        if let Some(keep) = keep {
            for (id, s) in states.iter().enumerate() {
                if let Some((choice, _)) = s
                    && keep(id)
                {
                    for m in choices[*choice].nspire_values() {
                        if let Some(u) = used_model.get_mut(m as usize) {
                            *u = true;
                        }
                    }
                }
            }
        }
        let faces = r.len()?;
        let mut used_face = vec![false; faces];
        for (i, b) in baked.iter_mut().enumerate() {
            if !used_model[i] {
                b.3.clear();
            }
            for &f in &b.3 {
                *used_face.get_mut(f as usize).ok_or_else(|| PackError("face index out of range".into()))? = true;
            }
        }
        let mut pool = FacePool::default();
        let mut remap = vec![u32::MAX; faces];
        for i in 0..faces {
            let face = BakedFace {
                quad: ModelQuad::nspire_unpack(r)?,
                layer: r.u32()?,
                opaque: r.bool()?,
                translucent: r.bool()?,
            };
            if used_face[i] {
                remap[i] = pool.push(face);
            }
        }
        pool.shrink_to_fit();
        let pool = std::sync::Arc::new(pool);
        let baked = baked
            .into_iter()
            .map(|(variant, ambient_occlusion, particle, list, cube)| {
                let list: Box<[u32]> = list.iter().map(|&f| remap[f as usize]).collect();
                (
                    variant,
                    BakedModel {
                        ambient_occlusion,
                        particle,
                        faces: FaceList::Shared(pool.clone(), list),
                        cube,
                    },
                )
            })
            .collect();
        Ok(Self {
            choices,
            states,
            baked,
        })
    }
    /// horizon-nspire: everything a face carries after baking, as a key.
    fn face_key(face: &BakedFace) -> String {
        format!(
            "{:?}{:?}{:?}{:?}{:?}{}{}{}{}",
            face.quad.positions,
            face.quad.uv,
            face.quad.facing,
            face.quad.cull,
            face.quad.shade_direction_override,
            face.quad.tint_index,
            face.quad.light_emission,
            face.quad.material.force_translucent,
            face.layer * 4 + face.opaque as u32 * 2 + face.translucent as u32
        )
    }
    /// horizon-nspire: distinct faces by value across all models.
    pub fn nspire_distinct_faces(&self) -> usize {
        let mut seen = std::collections::HashSet::new();
        for (_, model) in &self.baked {
            for face in &model.faces {
                seen.insert(Self::face_key(face));
            }
        }
        seen.len()
    }
    /// horizon-nspire: (multipart states, their part indices in all).
    pub fn nspire_multipart(&self) -> (usize, usize) {
        let mut states = 0;
        let mut parts = 0;
        for (_, selected) in self.states.iter().flatten() {
            if let SelectedModels::Multipart(p) = selected {
                states += 1;
                parts += p.len();
            }
        }
        (states, parts)
    }
    /// horizon-nspire: drop what only baking needed. Each face kept its
    /// sprite's name (a heap string per face, 79,851 of them) next to the
    /// sprite's layer, which is what meshing reads.
    /// Then every model's faces move into one pool of distinct faces.
    pub fn nspire_strip_baking_data(&mut self) {
        let mut pool = FacePool::default();
        let mut ids: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
        let mut lists: Vec<Box<[u32]>> = Vec::with_capacity(self.baked.len());
        for (_, model) in &mut self.baked {
            let faces = match std::mem::replace(&mut model.faces, FaceList::Owned(Vec::new())) {
                FaceList::Owned(faces) => faces,
                FaceList::Shared(..) => unreachable!("faces are pooled once"),
            };
            let mut list = Vec::with_capacity(faces.len());
            for mut face in faces {
                face.quad.material.sprite = String::new();
                let key = Self::face_key(&face);
                let id = *ids.entry(key).or_insert_with(|| pool.push(face));
                list.push(id);
            }
            lists.push(list.into_boxed_slice());
        }
        drop(ids);
        pool.shrink_to_fit();
        let pool = std::sync::Arc::new(pool);
        for ((_, model), list) in self.baked.iter_mut().zip(lists) {
            model.faces = FaceList::Shared(pool.clone(), list);
        }
        self.baked.shrink_to_fit();
    }
    pub fn load(
        root: &Path,
        registry: &BlockRegistry,
        blocks: &[&str],
        sprites: &mut Sprites,
    ) -> Result<Self> {
        let facts: BTreeMap<String, Value> =
            serde_json::from_slice(&fs::read(root.join("model-states.json"))?)?;
        Self::from_facts(root, registry, blocks, sprites, &facts)
    }
    /// Bind and bake models using an already parsed model-state document.
    pub fn from_facts(
        root: &Path,
        registry: &BlockRegistry,
        blocks: &[&str],
        sprites: &mut Sprites,
        facts: &BTreeMap<String, Value>,
    ) -> Result<Self> {
        Self::from_facts_with_models(
            root,
            registry,
            blocks,
            sprites,
            facts,
            &crate::model_library::ParsedModels::default(),
        )
    }
    pub(crate) fn from_facts_with_models(
        root: &Path,
        registry: &BlockRegistry,
        blocks: &[&str],
        sprites: &mut Sprites,
        facts: &BTreeMap<String, Value>,
        models: &crate::model_library::ParsedModels,
    ) -> Result<Self> {
        let mut choices = Vec::new();
        let mut states = vec![None; registry.len()];
        let mut variants = BTreeSet::new();
        let mut by_name: std::collections::HashMap<&str, Vec<BlockStateId>> =
            std::collections::HashMap::new();
        for i in 0..registry.len() {
            let id = BlockStateId(i as u32);
            if let Some(state) = registry.state(id) {
                by_name.entry(state.name.as_str()).or_default().push(id);
            }
        }
        for block in blocks.iter().copied().collect::<BTreeSet<_>>() {
            // Vanilla blocks come bare; content mods' blocks with their namespace.
            let (namespace, path) = block.split_once(':').unwrap_or(("minecraft", block));
            let name = format!("{namespace}:{path}");
            let facts = facts.get(&name).ok_or("missing block model state schema")?;
            let schema: PropertySchema = facts["schema"]
                .as_object()
                .ok_or("invalid model schema")?
                .iter()
                .map(|(key, value)| {
                    let values = if let Some(range) = value.get("integer") {
                        PropertyValues::Integer {
                            minimum: i32::try_from(
                                range[0]
                                    .as_i64()
                                    .ok_or("invalid integer property minimum")?,
                            )?,
                            maximum: i32::try_from(
                                range[1]
                                    .as_i64()
                                    .ok_or("invalid integer property maximum")?,
                            )?,
                        }
                    } else {
                        PropertyValues::Named(
                            value["named"]
                                .as_array()
                                .ok_or("missing named property values")?
                                .iter()
                                .map(|v| {
                                    v.as_str()
                                        .map(str::to_owned)
                                        .ok_or("invalid named property value")
                                })
                                .collect::<std::result::Result<_, _>>()?,
                        )
                    };
                    Ok((key.clone(), values))
                })
                .collect::<Result<_>>()?;
            let possible: Vec<Properties> = serde_json::from_value(facts["states"].clone())?;
            // Vanilla's BlockStateModelLoader: a definition that does not
            // read or bind is logged and its block gets no model; the other
            // blocks still load.
            let loaded = fs::read_to_string(
                root.join(format!("assets/{namespace}/blockstates/{path}.json")),
            )
            .map_err(|e| e.to_string())
            .and_then(|text| BlockStateDefinition::from_json(&text).map_err(|e| e.to_string()))
            .and_then(|definition| {
                let bound = definition
                    .bind(&schema, &possible)
                    .map_err(|e| e.to_string())?;
                Ok((definition, bound))
            });
            let (definition, bound) = match loaded {
                Ok(loaded) => loaded,
                Err(e) => {
                    log::warn!(
                        "Horizon: blockstate definition of {namespace}:{path} not loaded: {e}"
                    );
                    continue;
                }
            };
            let native_order: Vec<_> = by_name
                .get(name.as_str())
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .map(|&id| (id, &registry.state(id).expect("indexed state").properties))
                .collect();
            if native_order.len() != possible.len()
                || native_order
                    .iter()
                    .zip(&possible)
                    .any(|((_, a), b)| *a != b)
            {
                return Err(
                    "model state definitions disagree with the imported block registry".into(),
                );
            }
            for ((id, _), selected) in native_order.into_iter().zip(bound) {
                if let Some(selected) = selected {
                    states[id.0 as usize] = Some((choices.len(), selected));
                }
            }
            for choice in definition
                .variants
                .iter()
                .flatten()
                .map(|(_, choice)| choice)
                .chain(
                    definition
                        .multipart
                        .iter()
                        .flatten()
                        .map(|selector| &selector.variant),
                )
            {
                match choice {
                    VariantSet::Single(v) => {
                        variants.insert(key(v));
                    }
                    VariantSet::Weighted(v) => variants.extend(v.iter().map(|(v, _)| key(v))),
                }
            }
            choices.push(CompiledChoices::new(&definition)?);
        }
        let names: Vec<String> = variants.iter().map(|(name, _, _)| name.clone()).collect();
        let library = match models.block_library(root, names.clone()) {
            Ok(library) => library,
            Err(e) => {
                log::warn!("Horizon: block models incomplete ({e}); using the missing model");
                models.block_library_or_missing(root, names)?
            }
        };
        let mut baked = Vec::with_capacity(variants.len());
        let mut index = BTreeMap::new();
        for (name, turns, lock) in variants {
            let model = library.resolve(&name)?;
            let particle = model
                .material("particle")?
                .map(|material| sprites.insert(root, &material.sprite))
                .transpose()?;
            let faces: Vec<BakedFace> =
                bake_block_model(&model, BlockModelTransform::new(turns, lock))?
                    .into_iter()
                    .map(|quad| {
                        let layer = sprites.insert(root, &quad.material.sprite)?;
                        Ok(BakedFace {
                            translucent: quad.material.force_translucent
                                || sprites.translucent[layer as usize],
                            opaque: sprites.region_opaque(layer, &quad.uv),
                            quad,
                            layer,
                        })
                    })
                    .collect::<Result<_>>()?;
            let cube = super::cube::cube_styles(&faces);
            index.insert((name.clone(), turns, lock), baked.len() as u32);
            let variant = Variant {
                model: name,
                rotations: turns,
                uv_lock: lock,
            };
            let model = BakedModel {
                ambient_occlusion: model.ambient_occlusion,
                particle,
                faces: faces.into(),
                cube,
            };
            baked.push((variant, model));
        }
        // Every variant of every definition was baked above.
        let choices = choices.iter().map(|c| c.map(|v| index[&key(v)])).collect();
        Ok(Self {
            choices,
            states,
            baked,
        })
    }
    pub fn collect(
        &self,
        state: BlockStateId,
        position: BlockPos,
    ) -> Result<Vec<(&Variant, &BakedModel)>> {
        // Blocks use their position seed; contained/displayed blocks can supply one.
        self.collect_seeded(state, position_seed(position))
    }
    /// `BlockStateModel.particleMaterial`: the particle sprite layer of the
    /// state's first variant (see `CompiledChoices::particle_variant`).
    pub fn particle(&self, state: BlockStateId) -> Option<u32> {
        let (choice, selected) = self.state(state)?;
        let model = self.choices[*choice].particle_variant(selected)?;
        self.baked[*model as usize].1.particle
    }
    pub fn collect_seeded(
        &self,
        state: BlockStateId,
        seed: i64,
    ) -> Result<Vec<(&Variant, &BakedModel)>> {
        let mut models = Vec::new();
        self.each_seeded(state, seed, |(variant, model)| {
            models.push((variant, model))
        })?;
        Ok(models)
    }
    /// The models a block draws at `position`, into `out` (cleared first):
    /// `collect` for the mesher, which reuses one list for every block.
    pub fn models_at<'a>(
        &'a self,
        state: BlockStateId,
        position: BlockPos,
        out: &mut Vec<&'a BakedModel>,
    ) -> Result<()> {
        out.clear();
        self.each_seeded(state, position_seed(position), |(_, model)| out.push(model))
    }
    fn each_seeded<'a>(
        &'a self,
        state: BlockStateId,
        seed: i64,
        mut f: impl FnMut(&'a (Variant, BakedModel)),
    ) -> Result<()> {
        let (choice, selected) = self.state(state).ok_or("unbound gallery block state")?;
        let mut random = LegacyRandom::new(seed);
        self.choices[*choice].for_each(selected, &mut random, |&model| {
            f(&self.baked[model as usize]);
        })?;
        Ok(())
    }
    fn state(&self, state: BlockStateId) -> Option<&(usize, SelectedModels)> {
        self.states.get(state.0 as usize)?.as_ref()
    }
}

pub fn descriptor(name: &str, overrides: &[(&str, &str)]) -> BlockState {
    BlockState {
        name: format!("minecraft:{name}").into(),
        properties: overrides
            .iter()
            .map(|(k, v)| (*k, *v))
            .collect(),
    }
}
