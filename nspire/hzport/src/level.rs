//! Horizon's block simulation (`horizon_world::level`) over the port's world:
//! `BlockItem.place` (both halves of a door, a torch on a wall, stairs and
//! slabs by where they are clicked), `useItemOn`/`useWithoutItem` (doors,
//! trapdoors, gates, buttons, levers), neighbour shape updates, survival
//! (a torch pops off when its wall goes) and scheduled ticks. The tables are
//! resolved on the PC (`Behaviours::nspire_pack`, see make-calc-data.sh).
//!
//! The library writes blocks through `LevelAccess::set_raw`; the written
//! positions are collected for remeshing and the world's edit log, and the
//! events it can't carry out itself (drops, sounds) are handed back.
use horizon_core::{
    geometry::{Axis, Direction, Vec3},
    position::{BlockPos, ChunkPos},
    random::LegacyRandom,
};
use horizon_render_core::world::World;
use horizon_world::level::{
    Behaviours, BucketContent, LevelAccess, LevelEvent, PlaceContext, PlaceOutcome, PlayerContext, Ticks,
};
use horizon_world::registry::{BlockRegistry, BlockStateId};
use std::path::Path;

pub const LEVEL_PACK: &str = "nspire-level.pack";

/// The player as the simulation sees them.
pub struct Who {
    pub yaw: f32,
    pub pitch: f32,
    pub sneaking: bool,
    pub creative: bool,
    /// the player's box (min, max), which a placed block must not overlap
    pub aabb: ([f64; 3], [f64; 3]),
}

pub struct Level {
    pub behaviours: Behaviours,
    ticks: Ticks,
    random: LegacyRandom,
    time: i64,
    /// each chunk's sections that hold a randomly ticking block or fluid
    /// (`LevelChunkSection.isRandomlyTicking`), one bit a section from the
    /// bottom; worked out when asked, dropped when a block of the chunk changes
    ticking: std::collections::HashMap<(i32, i32), u32>,
    /// the biomes with the `increased_fire_burnout` attribute, by render id
    pub fire_burnout: Vec<bool>,
    /// the Nether (water boils away, lava runs further, portals light)
    pub nether: bool,
    /// the game rules the block simulation reads (rules.rs `level_rules`)
    pub rules: horizon_world::level::GameRules,
}

/// One action's view of the world (`LevelAccess`).
struct Access<'a> {
    world: &'a mut World,
    behaviours: &'a Behaviours,
    random: &'a mut LegacyRandom,
    ticking: &'a mut std::collections::HashMap<(i32, i32), u32>,
    fire_burnout: &'a [bool],
    nether: bool,
    rules: horizon_world::level::GameRules,
    time: i64,
    aabb: Option<([f64; 3], [f64; 3])>,
    changed: &'a mut Vec<[i32; 3]>,
    events: &'a mut Vec<LevelEvent>,
}

impl LevelAccess for Access<'_> {
    fn block_state(&self, pos: BlockPos) -> BlockStateId {
        self.world.block(pos.x, pos.y, pos.z)
    }
    fn set_raw(&mut self, pos: BlockPos, state: BlockStateId) -> Option<BlockStateId> {
        let old = self.world.block(pos.x, pos.y, pos.z);
        self.world.set(pos.x, pos.y, pos.z, state).ok()?;
        self.changed.push([pos.x, pos.y, pos.z]);
        self.ticking.remove(&(pos.x >> 4, pos.z >> 4));
        Some(old)
    }
    /// The `INCREASED_FIRE_BURNOUT` attribute of the biome at `pos` (jungles,
    /// swamps, peaks, mushroom fields: fire dies out sooner there).
    fn increased_fire_burnout(&self, pos: BlockPos) -> bool {
        self.world
            .chunks
            .get(&(pos.x >> 4, pos.z >> 4))
            .is_some_and(|c| self.fire_burnout.get(usize::from(c.biome(pos.x, pos.y, pos.z))).copied().unwrap_or(false))
    }
    fn world_surface(&self, x: i32, z: i32) -> i32 {
        let air = self.world.air;
        self.world.world_surface(x, z, |s| s == air)
    }
    fn is_loaded(&self, pos: BlockPos) -> bool {
        self.world.loaded(pos.x, pos.z) && pos.y >= self.world.bottom_y() && pos.y < self.world.top_y()
    }
    fn min_y(&self) -> i32 {
        self.world.bottom_y()
    }
    fn max_y(&self) -> i32 {
        self.world.top_y() - 1
    }
    fn random(&mut self) -> &mut LegacyRandom {
        self.random
    }
    fn game_time(&self) -> i64 {
        self.time
    }
    fn block_light(&self, pos: BlockPos) -> i32 {
        i32::from(self.world.light(pos.x, pos.y, pos.z) & 15)
    }
    fn sky_light(&self, pos: BlockPos) -> i32 {
        i32::from(self.world.light(pos.x, pos.y, pos.z) >> 4)
    }
    /// `Level.isUnobstructed`: the state's collision box against the player's.
    fn is_unobstructed(&self, pos: BlockPos, state: BlockStateId) -> bool {
        let Some((lo, hi)) = self.aabb else { return true };
        let Some(shape) = self.behaviours.collision_shape(state) else { return true };
        let Some(b) = shape.bounds() else { return true };
        let p = [pos.x as f64, pos.y as f64, pos.z as f64];
        let axes = [Axis::X, Axis::Y, Axis::Z];
        let bmin = [0, 1, 2].map(|i| p[i] + b.min(axes[i]));
        let bmax = [0, 1, 2].map(|i| p[i] + b.max(axes[i]));
        !(0..3).all(|a| bmin[a] < hi[a] && bmax[a] > lo[a])
    }
    fn emit(&mut self, event: LevelEvent) {
        self.events.push(event);
    }
    fn dimension(&self) -> horizon_world::level::Dimension {
        if self.nether { horizon_world::level::Dimension::Nether } else { horizon_world::level::Dimension::Overworld }
    }
    fn game_rules(&self) -> horizon_world::level::GameRules {
        self.rules
    }
}

/// The face from the hit block towards the cell in front of it.
pub fn face(block: [i32; 3], before: [i32; 3]) -> Direction {
    match [before[0] - block[0], before[1] - block[1], before[2] - block[2]] {
        [0, 1, 0] => Direction::Up,
        [0, -1, 0] => Direction::Down,
        [0, 0, -1] => Direction::North,
        [0, 0, 1] => Direction::South,
        [-1, 0, 0] => Direction::West,
        _ => Direction::East,
    }
}

/// Where the look ray from `eye` along `dir` meets the hit face of `block`.
pub fn hit_point(eye: [f64; 3], dir: [f64; 3], block: [i32; 3], before: [i32; 3]) -> Vec3 {
    let n = [before[0] - block[0], before[1] - block[1], before[2] - block[2]];
    let a = (0..3).find(|&a| n[a] != 0).unwrap_or(1);
    let plane = block[a] as f64 + if n[a] > 0 { 1.0 } else { 0.0 };
    let t = if dir[a] == 0.0 { 0.0 } else { (plane - eye[a]) / dir[a] };
    let mut p = [0, 1, 2].map(|i| eye[i] + dir[i] * t);
    // on the face, inside the block's square
    for i in 0..3 {
        p[i] = if i == a { plane } else { p[i].clamp(block[i] as f64, block[i] as f64 + 1.0) };
    }
    Vec3 { x: p[0], y: p[1], z: p[2] }
}

impl Level {
    /// The tables from `root`, and a tick list for every chunk of `world`.
    pub fn load(root: &Path, registry: &BlockRegistry, world: &World, seed: i64) -> Result<Self, crate::scene::Error> {
        // decoded as it is read: no buffer the size of the tables
        let r = std::io::BufReader::with_capacity(8 << 10, horizon_core::nspire_fs::open(&root.join(LEVEL_PACK))?);
        let behaviours = Behaviours::nspire_unpack_from(r, registry)?;
        let mut ticks = Ticks::new(seed as i32);
        for &(x, z) in world.chunks.keys() {
            let _ = ticks.add_empty_chunk(ChunkPos::new(x, z));
        }
        Ok(Self { behaviours, ticks, random: LegacyRandom::new(seed), time: 0, ticking: Default::default(), fire_burnout: Vec::new(), nether: false, rules: Default::default() })
    }

    /// A chunk came in: its (empty) tick lists.
    pub fn add_chunk(&mut self, x: i32, z: i32) {
        let _ = self.ticks.add_empty_chunk(ChunkPos::new(x, z));
    }
    /// A chunk went out, and the ticks scheduled in it.
    pub fn remove_chunk(&mut self, x: i32, z: i32) {
        self.ticks.remove_chunk(ChunkPos::new(x, z));
        self.ticking.remove(&(x, z));
    }

    fn access<'a>(
        &'a mut self,
        world: &'a mut World,
        aabb: Option<([f64; 3], [f64; 3])>,
        changed: &'a mut Vec<[i32; 3]>,
        events: &'a mut Vec<LevelEvent>,
    ) -> (Access<'a>, &'a Behaviours, &'a mut Ticks) {
        let access = Access { world, behaviours: &self.behaviours, random: &mut self.random, ticking: &mut self.ticking, fire_burnout: &self.fire_burnout, nether: self.nether, rules: self.rules, time: self.time, aabb, changed, events };
        (access, &self.behaviours, &mut self.ticks)
    }

    /// Right click on `block`'s `face` holding `item`: the block's use first
    /// (a door opens), then placing the item's block. True when it did something.
    #[allow(clippy::too_many_arguments)]
    pub fn use_or_place(
        &mut self,
        world: &mut World,
        who: &Who,
        block: [i32; 3],
        face: Direction,
        hit: Vec3,
        item: Option<&str>,
        changed: &mut Vec<[i32; 3]>,
        events: &mut Vec<LevelEvent>,
    ) -> (bool, Option<BlockStateId>) {
        let pos = BlockPos::new(block[0], block[1], block[2]);
        let player = PlayerContext { yaw: who.yaw, pitch: who.pitch, may_build: true, can_eat: false, game_master: who.creative };
        let (mut access, behaviours, ticks) = self.access(world, Some(who.aabb), changed, events);
        if !who.sneaking || item.is_none() {
            let used = behaviours.use_item_on(&mut access, ticks, pos, face, hit, player, item);
            if used.consumes_action() {
                return (true, None);
            }
        }
        let Some(item) = item else { return (false, None) };
        let ctx = PlaceContext {
            clicked_pos: pos,
            face,
            hit,
            inside: false,
            yaw: who.yaw,
            pitch: who.pitch,
            sneaking: who.sneaking,
            item: item.to_string(),
            can_use_game_master_blocks: who.creative,
        };
        match behaviours.place_block(&mut access, ticks, &ctx) {
            PlaceOutcome::Placed { state, .. } => (true, Some(state)),
            PlaceOutcome::Failed => (false, None),
        }
    }

    /// `BucketPickup.pickupBlock`: the filled bucket the block at `pos` gives
    /// up (a fluid source, a waterlogged block, powder snow), None for none.
    #[allow(clippy::too_many_arguments)]
    pub fn bucket_pickup(&mut self, world: &mut World, pos: [i32; 3], creative: bool, changed: &mut Vec<[i32; 3]>, events: &mut Vec<LevelEvent>) -> Option<&'static str> {
        let (mut access, behaviours, ticks) = self.access(world, None, changed, events);
        behaviours.bucket_pickup(&mut access, ticks, BlockPos::new(pos[0], pos[1], pos[2]), creative)
    }
    /// `DispensibleContainerItem.emptyContents`: whether the bucket emptied at `pos`.
    #[allow(clippy::too_many_arguments)]
    pub fn bucket_empty(
        &mut self,
        world: &mut World,
        pos: [i32; 3],
        content: BucketContent,
        sound: &str,
        sneaking: bool,
        creative: bool,
        changed: &mut Vec<[i32; 3]>,
        events: &mut Vec<LevelEvent>,
    ) -> bool {
        let (mut access, behaviours, ticks) = self.access(world, None, changed, events);
        behaviours.bucket_empty(&mut access, ticks, BlockPos::new(pos[0], pos[1], pos[2]), content, sound, sneaking, creative)
    }
    /// The blocks pistons are moving (`PistonMovingBlockEntity`s), for drawing.
    pub fn moving_pistons(&self) -> &[(BlockPos, horizon_world::level::pistons::MovingPiston)] {
        &self.ticks.moving_pistons
    }
    /// Whether a water bucket fills the block itself (a waterloggable one).
    pub fn is_liquid_container(&self, state: u32) -> bool {
        self.behaviours.is_liquid_container(BlockStateId(state))
    }

    /// The player breaks `block` (both halves of a door or a tall plant go).
    pub fn destroy(&mut self, world: &mut World, block: [i32; 3], creative: bool, correct_tool: bool, changed: &mut Vec<[i32; 3]>, events: &mut Vec<LevelEvent>) -> bool {
        let pos = BlockPos::new(block[0], block[1], block[2]);
        let (mut access, behaviours, ticks) = self.access(world, None, changed, events);
        behaviours.player_destroy_block(&mut access, ticks, pos, creative, correct_tool)
    }

    /// `Level.setBlock(pos, state, UPDATE_ALL)`: the block set with its
    /// neighbours' updates and its own `onPlace` (fire schedules its tick).
    /// `FallingBlockEntity.tick`'s landing: the block placed (concrete
    /// powder may harden), broken (its item drops), or kept falling.
    pub fn falling_block_landed(&mut self, world: &mut World, pos: [i32; 3], state: u32, changed: &mut Vec<[i32; 3]>, events: &mut Vec<LevelEvent>) -> horizon_world::level::Landing {
        let (mut access, behaviours, ticks) = self.access(world, None, changed, events);
        behaviours.falling_block_landed(&mut access, ticks, BlockPos::new(pos[0], pos[1], pos[2]), BlockStateId(state), false)
    }
    pub fn set_block(&mut self, world: &mut World, pos: [i32; 3], state: u32, changed: &mut Vec<[i32; 3]>, events: &mut Vec<LevelEvent>) -> bool {
        let (mut access, behaviours, ticks) = self.access(world, None, changed, events);
        behaviours.set_block(&mut access, ticks, BlockPos::new(pos[0], pos[1], pos[2]), BlockStateId(state), horizon_world::level::flags::UPDATE_ALL)
    }
    /// `FlintAndSteelItem.useOn` / `FireChargeItem.useOn` on an empty cell:
    /// fire where `BaseFireBlock.canBePlacedAt` allows it (`forward`: the
    /// player's facing), as `BaseFireBlock.getState` shapes it. Whether it lit.
    /// `PortalForcer.createPortal` around `origin` (an exit portal), facing
    /// along x or z; `logical_height` the dimension's (the Nether's 128).
    pub fn create_portal(&mut self, world: &mut World, origin: [i32; 3], x_axis: bool, logical_height: i32, changed: &mut Vec<[i32; 3]>, events: &mut Vec<LevelEvent>) -> Option<horizon_world::level::portal_travel::FoundRectangle> {
        let border = horizon_world::level::portal_travel::BorderBounds { min_x: -2.9999984e7, min_z: -2.9999984e7, max_x: 2.9999984e7, max_z: 2.9999984e7 };
        // the world's bottom is the overworld's (-64): the height counts from there
        let height = logical_height + if self.nether { 64 } else { 0 };
        let (mut access, behaviours, ticks) = self.access(world, None, changed, events);
        behaviours.create_portal(&mut access, ticks, BlockPos::new(origin[0], origin[1], origin[2]), x_axis, &border, height)
    }

    /// `BlockState.canSurvive` there, then `setBlock`: whether it was placed.
    pub fn place_if_survives(&mut self, world: &mut World, pos: [i32; 3], state: u32, changed: &mut Vec<[i32; 3]>, events: &mut Vec<LevelEvent>) -> bool {
        let p = BlockPos::new(pos[0], pos[1], pos[2]);
        let (mut access, behaviours, ticks) = self.access(world, None, changed, events);
        behaviours.can_survive(&mut access, ticks, p, BlockStateId(state)) && behaviours.set_block(&mut access, ticks, p, BlockStateId(state), horizon_world::level::flags::UPDATE_ALL)
    }
    pub fn light_fire(&mut self, world: &mut World, target: [i32; 3], forward: Direction, changed: &mut Vec<[i32; 3]>, events: &mut Vec<LevelEvent>) -> bool {
        let pos = BlockPos::new(target[0], target[1], target[2]);
        let (mut access, behaviours, ticks) = self.access(world, None, changed, events);
        if !behaviours.fire_can_be_placed_at(&mut access, ticks, pos, forward) {
            return false;
        }
        let state = behaviours.fire_state_for(&mut access, ticks, pos);
        behaviours.set_block(&mut access, ticks, pos, state, horizon_world::level::flags::UPDATE_ALL)
    }
    /// `BoneMealItem.useOn`: whether the meal was used on the block.
    pub fn use_bone_meal(&mut self, world: &mut World, block: [i32; 3], face: Direction, changed: &mut Vec<[i32; 3]>, events: &mut Vec<LevelEvent>) -> bool {
        let (mut access, behaviours, ticks) = self.access(world, None, changed, events);
        behaviours.use_bone_meal(&mut access, ticks, BlockPos::new(block[0], block[1], block[2]), face)
    }

    /// `ServerLevel.tickChunk`'s random ticks for the chunks `chunks`
    /// (`randomTickSpeed` positions in each section that holds a randomly
    /// ticking block or fluid: crops and saplings grow, grass spreads, leaves
    /// decay, ice melts, fire's neighbours burn).
    pub fn random_ticks(&mut self, world: &mut World, chunks: impl Iterator<Item = (i32, i32)>, changed: &mut Vec<[i32; 3]>, events: &mut Vec<LevelEvent>) {
        let (mut access, behaviours, ticks) = self.access(world, None, changed, events);
        for (x, z) in chunks {
            if !access.world.chunks.contains_key(&(x, z)) {
                continue;
            }
            behaviours.tick_chunk_random(&mut access, ticks, ChunkPos::new(x, z), |level, from| {
                let chunk = level.world.chunks.get(&(x, z))?;
                let (min_y, behaviours) = (chunk.min_y(), level.behaviours);
                let mask = *level.ticking.entry((x, z)).or_insert_with(|| {
                    let mut mask = 0u32;
                    for (s, section) in chunk.sections.iter().enumerate().take(32) {
                        if section.blocks.maybe_has(|id| behaviours.random_tick_candidate(BlockStateId(id))) {
                            mask |= 1 << s;
                        }
                    }
                    mask
                });
                let first = ((from - min_y).max(0) >> 4) as u32;
                (first..32).find(|s| mask >> s & 1 != 0).map(|s| min_y + s as i32 * 16)
            });
        }
    }

    /// One game tick: scheduled block and fluid ticks, block events.
    /// (`ServerLevel.tick`'s order: the scheduled ticks, the chunks' random
    /// ticks, the block events, the block entities.) `chunks`: those ticking.
    pub fn tick(&mut self, world: &mut World, chunks: &[(i32, i32)], changed: &mut Vec<[i32; 3]>, events: &mut Vec<LevelEvent>) {
        self.time += 1;
        {
            let (mut access, behaviours, ticks) = self.access(world, None, changed, events);
            behaviours.tick_scheduled(&mut access, ticks);
        }
        self.random_ticks(world, chunks.iter().copied(), changed, events);
        let (mut access, behaviours, ticks) = self.access(world, None, changed, events);
        behaviours.run_block_events(&mut access, ticks);
        // `Level.tickBlockEntities`: moving pistons go on and set the block
        // they carry when done (without it a pushed block stayed a
        // `moving_piston`, which shows nothing)
        behaviours.tick_block_entities(&mut access, ticks);
    }
}
