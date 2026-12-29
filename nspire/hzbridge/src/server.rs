//! The server side: joins a 26.3 server as a client (horizon-protocol, the
//! flow of horizon-bots), keeps the chunks it sends decoded (blocks, biomes,
//! light, kept up to date by block and light updates) and turns what the
//! calculator needs into records (`wire.rs`).
use crate::wire::{self, Out, record};
use horizon_protocol::{
    PROTOCOL_VERSION,
    buf::{Reader, Writer},
    chunk::{Paletted, nibble},
    connection::{ConnWriter, Connection},
    crypto::offline_uuid,
    ids,
    packets::{Empty, configuration, handshake::{self, Intention}, login::{self, ServerHello}, play},
    registry::{DimensionType, Dynamic},
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub type Shared = Arc<Mutex<State>>;

pub fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A section: blocks (one state when uniform), biome ids (server registry), light (sky << 4 | block).
#[derive(Clone)]
pub struct Sec {
    pub blocks: Option<Box<[u16; 4096]>>,
    pub uniform: u16,
    pub biomes: [u8; 64],
    pub light: Option<Box<[u8; 4096]>>,
    pub light_uniform: u8,
}
impl Sec {
    fn get(&self, i: usize) -> u16 {
        self.blocks.as_ref().map_or(self.uniform, |b| b[i])
    }
    fn set(&mut self, i: usize, v: u16) {
        if self.blocks.is_none() {
            if v == self.uniform {
                return;
            }
            self.blocks = Some(Box::new([self.uniform; 4096]));
        }
        self.blocks.as_mut().unwrap()[i] = v;
    }
    fn light_get(&self, i: usize) -> u8 {
        self.light.as_ref().map_or(self.light_uniform, |l| l[i])
    }
}

pub struct Column {
    pub min_y: i32,
    pub sections: Vec<Sec>,
}

#[derive(Clone, Debug)]
pub struct Ent {
    pub kind: String,
    pub pos: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub head: f32,
    pub on_ground: bool,
    pub uuid: u128,
}

#[derive(Default)]
pub struct State {
    pub connected: bool,
    pub error: Option<String>,
    pub entity_id: i32,
    pub gamemode: u8,
    pub dim: Option<DimensionType>,
    pub registries: Dynamic,
    /// bumps when the calculator must start again (login, respawn, dimension change)
    pub join_serial: u32,
    pub chunks: HashMap<(i32, i32), Column>,
    /// when each chunk last went to the calculator
    pub sent_at: HashMap<(i32, i32), Instant>,
    /// small records waiting for the calculator, in order
    pub queue: VecDeque<Vec<u8>>,
    pub entities: HashMap<i32, Ent>,
    pub moved: HashSet<i32>,
    pub names: HashMap<u128, String>,
    /// teleports sent to the calculator; it reports how many it applied
    pub teleports_sent: u8,
    pub pos: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub sequence: i32,
    pub writer: Option<Arc<Mutex<ConnWriter>>>,
    pub chunks_in: u64,
    pub bytes_to_calc: u64,
}

const ENTITY_TYPES: &str = include_str!("../data/entity_types.txt");
const ITEMS: &str = include_str!("../data/items.txt");
pub fn entity_name(id: i32) -> String {
    ENTITY_TYPES.lines().nth(id.max(0) as usize).unwrap_or("minecraft:pig").to_owned()
}
pub fn item_id(name: &str) -> Option<i32> {
    ITEMS.lines().position(|l| l == name).map(|i| i as i32)
}
pub fn item_name(id: i32) -> &'static str {
    ITEMS.lines().nth(id.max(0) as usize).unwrap_or("minecraft:air")
}

/// The English texts of the messages a server sends (joins, deaths, chat, commands).
pub fn lang() -> &'static horizon_protocol::text::Language {
    static LANG: std::sync::OnceLock<horizon_protocol::text::Language> = std::sync::OnceLock::new();
    // Minecraft's own en_us.json (or a part of it) next to hzbridge.exe: it is
    // Mojang's text, so it is not shipped; without it messages show their keys
    LANG.get_or_init(|| {
        let path = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("lang.json")));
        path.and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    })
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Handshake, offline login, configuration; the connection in the play state.
pub fn join(host: &str, port: u16, name: &str, view: i8, state: &Shared) -> Result<Connection, String> {
    let mut c = Connection::connect(host, port, Duration::from_secs(10)).map_err(err)?;
    c.send(&handshake::Serverbound::Intention(Intention { protocol: PROTOCOL_VERSION, host: host.into(), port, intent: handshake::LOGIN }).encode()).map_err(err)?;
    c.send(&login::Serverbound::Hello(ServerHello { name: name.into(), uuid: offline_uuid(name) }).encode()).map_err(err)?;
    loop {
        let (id, body) = c.recv().map_err(err)?;
        match login::Clientbound::decode(id, &body).map_err(err)? {
            login::Clientbound::Compression(p) => c.set_compression(p.threshold),
            login::Clientbound::LoginFinished(_) => {
                c.send(&login::Serverbound::LoginAcknowledged(Empty).encode()).map_err(err)?;
                break;
            }
            login::Clientbound::Disconnect(p) => return Err(format!("the server refused: {}", p.reason_json)),
            login::Clientbound::Hello(_) => {
                return Err("this server is in online mode: it needs a Microsoft account (see PLAN.md); only online-mode=false servers work without one".into());
            }
            login::Clientbound::CustomQuery(p) => c.send(&login::Serverbound::CustomQueryAnswer(login::CustomQueryAnswer { transaction: p.transaction, payload: None }).encode()).map_err(err)?,
            login::Clientbound::CookieRequest(p) => c.send(&login::Serverbound::CookieResponse(login::CookieResponse { key: p.key, payload: None }).encode()).map_err(err)?,
            login::Clientbound::Unknown(..) => {}
        }
    }
    configure(&mut c, view, state)?;
    Ok(c)
}

fn configure(c: &mut Connection, view: i8, state: &Shared) -> Result<(), String> {
    c.send(&configuration::Serverbound::ClientInformation(configuration::ClientInformation::new(view)).encode()).map_err(err)?;
    let mut w = Writer::new();
    w.string("vanilla");
    c.send(&configuration::Serverbound::CustomPayload(configuration::CustomPayload { channel: "minecraft:brand".into(), data: w.data }).encode()).map_err(err)?;
    loop {
        let (id, body) = c.recv().map_err(err)?;
        let Ok(packet) = configuration::Clientbound::decode(id, &body) else { continue };
        let reply = match packet {
            configuration::Clientbound::RegistryData(p) => {
                lock(state).registries.add(p);
                continue;
            }
            configuration::Clientbound::SelectKnownPacks(p) => configuration::Serverbound::SelectKnownPacks(p),
            configuration::Clientbound::KeepAlive(p) => configuration::Serverbound::KeepAlive(p),
            configuration::Clientbound::Ping(p) => configuration::Serverbound::Pong(p),
            configuration::Clientbound::CodeOfConduct(_) => configuration::Serverbound::AcceptCodeOfConduct(Empty),
            configuration::Clientbound::CookieRequest(p) => configuration::Serverbound::CookieResponse(configuration::CookieResponse { key: p.key, payload: None }),
            configuration::Clientbound::Disconnect(p) => {
                return Err(format!("disconnected: {}", horizon_protocol::text::plain(&p.reason, lang())));
            }
            configuration::Clientbound::FinishConfiguration(_) => {
                c.send(&configuration::Serverbound::FinishConfiguration(Empty).encode()).map_err(err)?;
                return Ok(());
            }
            _ => continue,
        };
        c.send(&reply.encode()).map_err(err)?;
    }
}

fn raw(id: i32, write: impl FnOnce(&mut Writer)) -> Vec<u8> {
    let mut w = Writer::new();
    w.varint(id);
    write(&mut w);
    w.data
}

/// Values of a paletted container (4096 blocks or 64 biomes).
fn values(p: &Paletted, n: usize) -> Vec<i32> {
    (0..n).map(|i| p.get(i)).collect()
}

impl State {
    pub fn send(&self, body: &[u8]) {
        if let Some(w) = &self.writer {
            let _ = lock(w).send(body);
        }
    }
    pub fn next_sequence(&mut self) -> i32 {
        self.sequence += 1;
        self.sequence
    }
    fn biome_names(&self) -> Vec<String> {
        self.registries.registries.get("minecraft:worldgen/biome").map_or(Vec::new(), |v| v.iter().map(|(n, _)| n.clone()).collect())
    }
    /// The JOIN record: who we are and how the world is laid out.
    pub fn join_record(&self) -> Vec<u8> {
        let d = self.dim.clone().unwrap_or_else(|| DimensionType::vanilla("minecraft:overworld"));
        let mut o = Out::default();
        o.i32(self.entity_id).u8(self.gamemode).i32(d.min_y).i32(d.height).u8(d.has_skylight as u8).str8(&d.name);
        let names = self.biome_names();
        o.u16(names.len() as u16);
        for n in &names {
            o.str8(n);
        }
        o.u32(self.join_serial);
        record(wire::R_JOIN, &o.0)
    }

    fn chunk_from_packet(&mut self, p: &play::LevelChunkWithLight) -> Result<(), String> {
        let d = self.dim.clone().unwrap_or_else(|| DimensionType::vanilla("minecraft:overworld"));
        let n = d.sections();
        let biome_bits = horizon_protocol::registry::ceil_log2(self.biome_names().len().max(1));
        let secs = p.chunk.sections(n, 16, biome_bits).map_err(err)?;
        let mut sections = Vec::with_capacity(n);
        for s in &secs {
            let v = values(&s.states, 4096);
            let first = v[0] as u16;
            let blocks = if v.iter().all(|&x| x as u16 == first) { None } else {
                let mut b = Box::new([0u16; 4096]);
                for (o, &x) in b.iter_mut().zip(v.iter()) { *o = x as u16; }
                Some(b)
            };
            let bio = values(&s.biomes, 64);
            let mut biomes = [0u8; 64];
            for (o, &x) in biomes.iter_mut().zip(bio.iter()) { *o = x.clamp(0, 255) as u8; }
            sections.push(Sec { blocks, uniform: first, biomes, light: None, light_uniform: 0xF0 });
        }
        let mut col = Column { min_y: d.min_y, sections };
        // ClientPacketListener.applyLightData, as light::light_from_layers: top
        // down; a section without data takes the sky light from above it
        let layers = p.light.layers(n + 2);
        let mut above = [if d.has_skylight { 15u8 } else { 0 }; 256];
        // the light section just above the top section
        if d.has_skylight && let Some(Some(l)) = layers.get(n + 1).map(|x| x.0.as_ref()) {
            for (i, a) in above.iter_mut().enumerate() { *a = nibble(l, i); }
        }
        for si in (0..n).rev() {
            let (sky, block) = layers.get(si + 1).cloned().unwrap_or((None, None));
            let sky = sky.filter(|_| d.has_skylight);
            let sec = &mut col.sections[si];
            if sky.is_none() && block.is_none() && above.iter().all(|&v| v == above[0]) {
                sec.light = None;
                sec.light_uniform = above[0] << 4;
                continue;
            }
            let mut data = Box::new([0u8; 4096]);
            for (i, packed) in data.iter_mut().enumerate() {
                let s = sky.as_ref().map_or(above[i & 255], |a| nibble(a, i));
                let b = block.as_ref().map_or(0, |a| nibble(a, i));
                *packed = s << 4 | b;
            }
            for (i, a) in above.iter_mut().enumerate() { *a = data[i] >> 4; }
            if data.iter().all(|&v| v == data[0]) {
                sec.light_uniform = data[0];
                sec.light = None;
            } else {
                sec.light = Some(data);
            }
        }
        self.chunks.insert((p.x, p.z), col);
        self.sent_at.remove(&(p.x, p.z));
        self.chunks_in += 1;
        Ok(())
    }

    /// LightUpdate: each layer given replaces that kind of light in its section.
    fn light_update(&mut self, x: i32, z: i32, light: &horizon_protocol::chunk::LightData) {
        let sky_light = self.dim.as_ref().is_none_or(|d| d.has_skylight);
        let Some(col) = self.chunks.get_mut(&(x, z)) else { return };
        let n = col.sections.len();
        let mut changed = false;
        for (b, (sky, block)) in light.layers(n + 2).into_iter().enumerate() {
            let Some(si) = b.checked_sub(1).filter(|&s| s < n) else { continue };
            let sky = sky.filter(|_| sky_light);
            if sky.is_none() && block.is_none() { continue; }
            let sec = &mut col.sections[si];
            let mut data = Box::new([0u8; 4096]);
            for (i, packed) in data.iter_mut().enumerate() {
                let was = sec.light_get(i);
                let s = sky.as_ref().map_or(was >> 4, |a| nibble(a, i));
                let bl = block.as_ref().map_or(was & 15, |a| nibble(a, i));
                *packed = s << 4 | bl;
            }
            sec.light = Some(data);
            changed = true;
        }
        // a chunk the calculator holds gets sent again as a whole
        if changed && self.sent_at.remove(&(x, z)).is_some() {
            self.queue.push_back(record(wire::R_FORGET, &Out::default().i32(x).i32(z).0));
        }
    }

    fn set_block(&mut self, pos: [i32; 3], state: i32) {
        let (cx, cz) = (pos[0].div_euclid(16), pos[2].div_euclid(16));
        if let Some(col) = self.chunks.get_mut(&(cx, cz)) {
            let s = (pos[1] - col.min_y).div_euclid(16);
            if s >= 0 && (s as usize) < col.sections.len() {
                let i = ((pos[1] & 15) << 8 | (pos[2] & 15) << 4 | (pos[0] & 15)) as usize;
                col.sections[s as usize].set(i, state as u16);
            }
        }
        let mut o = Out::default();
        o.i32(pos[0]).i32(pos[1]).i32(pos[2]).u32(state as u32);
        self.queue.push_back(record(wire::R_BLOCK, &o.0));
    }

    fn entity_record(&self, id: i32, kind: u8) -> Vec<u8> {
        let e = &self.entities[&id];
        let mut o = Out::default();
        o.i32(id);
        if kind == wire::R_ENT_ADD {
            o.str8(&e.kind);
            o.str8(self.names.get(&e.uuid).map_or("", |s| s.as_str()));
        }
        o.f64(e.pos[0]).f64(e.pos[1]).f64(e.pos[2]).f32(e.yaw).f32(e.pitch).f32(e.head).u8(e.on_ground as u8);
        record(kind, &o.0)
    }

    /// A chunk as the calculator reads it (zlib'd, see PLAN.md).
    pub fn chunk_record(&self, x: i32, z: i32) -> Option<Vec<u8>> {
        let col = self.chunks.get(&(x, z))?;
        let mut o = Out::default();
        // the surface: lowest and highest top block over the columns
        let n = col.sections.len();
        let (mut lo, mut hi) = (i32::MAX, i32::MIN);
        for c in 0..256usize {
            let mut top = None;
            'down: for s in (0..n).rev() {
                let sec = &col.sections[s];
                if sec.blocks.is_none() && sec.uniform == 0 { continue; }
                for y in (0..16).rev() {
                    if sec.get(y << 8 | c) != 0 { top = Some(s as i32); break 'down; }
                }
            }
            if let Some(t) = top { lo = lo.min(t); hi = hi.max(t); }
        }
        if lo > hi { lo = 0; hi = 0; }
        o.i32(col.min_y).u8(n as u8).i8(lo as i8).i8(hi as i8);
        for sec in &col.sections {
            // blocks: palette, then indices (u8 when the palette fits, else u16)
            match &sec.blocks {
                None => { o.u16(1).u16(sec.uniform); }
                Some(b) => {
                    let mut palette: Vec<u16> = Vec::new();
                    let mut map: HashMap<u16, u16> = HashMap::new();
                    for &v in b.iter() {
                        map.entry(v).or_insert_with(|| { palette.push(v); (palette.len() - 1) as u16 });
                    }
                    o.u16(palette.len() as u16);
                    for &p in &palette { o.u16(p); }
                    if palette.len() > 1 {
                        if palette.len() <= 256 {
                            for &v in b.iter() { o.u8(map[&v] as u8); }
                        } else {
                            for &v in b.iter() { o.u16(map[&v]); }
                        }
                    } else {
                        // a one-value palette after all
                    }
                }
            }
            o.bytes(&sec.biomes);
            match &sec.light {
                None => { o.u8(0).u8(sec.light_uniform); }
                Some(l) => { o.u8(1).bytes(&l[..]); }
            }
        }
        let z_data = miniz_oxide::deflate::compress_to_vec_zlib(&o.0, 6);
        let mut r = Out::default();
        r.i32(x).i32(z).bytes(&z_data);
        Some(record(wire::R_CHUNK, &r.0))
    }
}

/// Reads the play state until the connection ends.
pub fn read_play(mut reader: horizon_protocol::connection::ConnReader, state: Shared) {
    use ids::play::clientbound as cb;
    use ids::play::serverbound as sb;
    loop {
        let (id, body) = match reader.recv() {
            Ok(p) => p,
            Err(e) => {
                let mut s = lock(&state);
                s.connected = false;
                if s.error.is_none() {
                    let why = format!("connection lost: {e}");
                    s.queue.push_back(record(wire::R_DISCONNECT, &Out::default().str16(&why).0));
                    s.error = Some(why);
                }
                return;
            }
        };
        let mut s = lock(&state);
        let mut r = Reader::new(&body);
        match id {
            cb::KEEP_ALIVE => { if let Ok(v) = r.i64() { s.send(&raw(sb::KEEP_ALIVE, |w| w.i64(v))); } continue; }
            cb::PING => { if let Ok(v) = r.i32() { s.send(&raw(sb::PONG, |w| w.i32(v))); } continue; }
            _ => {}
        }
        let Ok(packet) = play::Clientbound::decode(id, &body) else { continue };
        use play::Clientbound as C;
        match packet {
            C::Login(p) => {
                s.entity_id = p.player_id;
                s.gamemode = p.spawn.game_type.clamp(0, 3) as u8;
                s.dim = Some(s.registries.dimension(p.spawn.dimension_type));
                s.chunks.clear();
                s.entities.clear();
                s.join_serial += 1;
                let j = s.join_record();
                s.queue.clear();
                s.queue.push_back(j);
            }
            C::Respawn(p) => {
                s.gamemode = p.spawn.game_type.clamp(0, 3) as u8;
                let d = s.registries.dimension(p.spawn.dimension_type);
                if s.dim.as_ref().is_none_or(|old| old.name != d.name) {
                    s.chunks.clear();
                }
                s.dim = Some(d);
                s.entities.clear();
                s.join_serial += 1;
                let j = s.join_record();
                s.queue.push_back(j);
            }
            C::LevelChunkWithLight(p) => { if let Err(e) = s.chunk_from_packet(&p) { eprintln!("chunk {} {}: {e}", p.x, p.z); } }
            C::LightUpdate(p) => s.light_update(p.x, p.z, &p.light),
            C::ForgetLevelChunk(p) => {
                s.chunks.remove(&(p.pos[0], p.pos[1]));
                s.sent_at.remove(&(p.pos[0], p.pos[1]));
            }
            C::ChunkBatchFinished(_) => s.send(&play::Serverbound::ChunkBatchReceived(play::ChunkBatchReceived { chunks_per_tick: 25.0 }).encode()),
            C::BlockUpdate(p) => s.set_block(p.pos, p.state),
            C::SectionBlocksUpdate(p) => {
                for c in &p.changes {
                    let state = (c >> 12) as i32;
                    let (lx, lz, ly) = ((c >> 8) & 15, (c >> 4) & 15, c & 15);
                    let pos = [p.section[0] * 16 + lx as i32, p.section[1] * 16 + ly as i32, p.section[2] * 16 + lz as i32];
                    s.set_block(pos, state);
                }
            }
            C::PlayerPosition(p) => {
                // relatives: bits 0..2 x y z, 3 y rot, 4 x rot
                let rel = |bit: i32| p.relatives & (1 << bit) != 0;
                let mut pos = p.position;
                for (i, v) in pos.iter_mut().enumerate() { if rel(i as i32) { *v += s.pos[i]; } }
                let yaw = if rel(3) { s.yaw + p.yaw } else { p.yaw };
                let pitch = if rel(4) { s.pitch + p.pitch } else { p.pitch };
                s.pos = pos;
                s.yaw = yaw;
                s.pitch = pitch;
                s.send(&play::Serverbound::AcceptTeleportation(play::AcceptTeleportation { id: p.teleport, x: pos[0], y: pos[1], z: pos[2], yaw, pitch }).encode());
                s.send(&play::Serverbound::MovePlayerPosRot(play::MovePlayerPosRot { x: pos[0], y: pos[1], z: pos[2], yaw, pitch, flags: 0 }).encode());
                // one position a client tick (26.3 kicks a second one before the tick's end)
                s.send(&play::Serverbound::ClientTickEnd(Empty).encode());
                if s.teleports_sent == 0 {
                    s.send(&raw(sb::PLAYER_LOADED, |_| {}));
                }
                s.teleports_sent = s.teleports_sent.wrapping_add(1);
                let mut o = Out::default();
                o.f64(pos[0]).f64(pos[1]).f64(pos[2]).f32(yaw).f32(pitch).u8(s.teleports_sent);
                s.queue.push_back(record(wire::R_TELEPORT, &o.0));
            }
            C::AddEntity(p) => {
                let e = Ent { kind: entity_name(p.kind), pos: p.position, yaw: f32::from(p.yaw) * 360.0 / 256.0, pitch: f32::from(p.pitch) * 360.0 / 256.0, head: f32::from(p.head_yaw) * 360.0 / 256.0, on_ground: false, uuid: p.uuid };
                s.entities.insert(p.id, e);
                let r = s.entity_record(p.id, wire::R_ENT_ADD);
                s.queue.push_back(r);
            }
            C::MoveEntityPos(play::MoveEntityPos(m)) | C::MoveEntityPosRot(play::MoveEntityPosRot(m)) | C::MoveEntityRot(play::MoveEntityRot(m)) => {
                if let Some(e) = s.entities.get_mut(&m.id) {
                    if let Some(d) = &m.delta { e.pos = d.end(e.pos); }
                    if let Some((y, x)) = m.rotation { e.yaw = f32::from(y) * 360.0 / 256.0; e.pitch = f32::from(x) * 360.0 / 256.0; }
                    e.on_ground = m.on_ground;
                    s.moved.insert(m.id);
                }
            }
            C::TeleportEntity(p) => {
                if let Some(e) = s.entities.get_mut(&p.id) {
                    e.pos = p.position;
                    e.yaw = p.yaw;
                    e.pitch = p.pitch;
                    e.on_ground = p.on_ground;
                    s.moved.insert(p.id);
                }
            }
            C::EntityPositionSync(p) => {
                if let Some(e) = s.entities.get_mut(&p.id) {
                    e.pos = p.path.end();
                    e.yaw = p.yaw;
                    e.pitch = p.pitch;
                    e.on_ground = p.on_ground;
                    s.moved.insert(p.id);
                }
            }
            C::RotateHead(p) => {
                if let Some(e) = s.entities.get_mut(&p.id) {
                    e.head = f32::from(p.head_yaw) * 360.0 / 256.0;
                    s.moved.insert(p.id);
                }
            }
            C::RemoveEntities(p) => {
                for id in p.ids {
                    if s.entities.remove(&id).is_some() {
                        s.moved.remove(&id);
                        s.queue.push_back(record(wire::R_ENT_REMOVE, &Out::default().i32(id).0));
                    }
                }
            }
            C::PlayerInfoUpdate(p) => {
                for e in p.entries {
                    if let Some(n) = e.name { s.names.insert(e.uuid, n); }
                }
            }
            C::SystemChat(p) => {
                if !p.overlay {
                    let t = horizon_protocol::text::plain(&p.content, lang());
                    s.queue.push_back(record(wire::R_CHAT, &Out::default().str16(&t).0));
                }
            }
            C::PlayerChat(p) => {
                let who = s.names.get(&p.sender).cloned().unwrap_or_default();
                let t = format!("<{who}> {}", p.content);
                s.queue.push_back(record(wire::R_CHAT, &Out::default().str16(&t).0));
            }
            C::DisguisedChat(p) => {
                let t = horizon_protocol::text::plain(&p.message, lang());
                s.queue.push_back(record(wire::R_CHAT, &Out::default().str16(&t).0));
            }
            C::SetHealth(p) => {
                let mut o = Out::default();
                o.f32(p.health).u8(p.food.clamp(0, 255) as u8).f32(p.saturation);
                s.queue.push_back(record(wire::R_HEALTH, &o.0));
            }
            C::SetTime(p) => {
                let day = p.clocks.first().map_or(p.game_time, |c| c.total_ticks);
                s.queue.retain(|r| r[0] != wire::R_TIME);
                s.queue.push_back(record(wire::R_TIME, &Out::default().i64(day).0));
            }
            C::GameEvent(p) => {
                // 3: change game mode
                if p.event == 3 {
                    s.gamemode = p.param as u8;
                    let g = s.gamemode;
                    s.queue.push_back(record(wire::R_GAMEMODE, &[g]));
                }
            }
            C::Disconnect(p) => {
                let t = horizon_protocol::text::plain(&p.reason, lang());
                s.error = Some(format!("kicked: {t}"));
                s.queue.push_back(record(wire::R_DISCONNECT, &Out::default().str16(&t).0));
            }
            _ => {}
        }
    }
}

/// The calculator's report applied to the server: movement and events.
pub fn apply_report_no_slot(s: &mut State, rep: &wire::Report) {
    use play::Serverbound as S;
    if rep.in_game && rep.teleports == s.teleports_sent && s.teleports_sent > 0 {
        let flags = rep.move_flags & 3;
        let moved = rep.pos != s.pos;
        let turned = rep.yaw != s.yaw || rep.pitch != s.pitch;
        if moved || turned {
            s.send(&S::MovePlayerPosRot(play::MovePlayerPosRot { x: rep.pos[0], y: rep.pos[1], z: rep.pos[2], yaw: rep.yaw, pitch: rep.pitch, flags }).encode());
        } else {
            s.send(&S::MovePlayerStatus(play::MovePlayerStatus { flags }).encode());
        }
        s.pos = rep.pos;
        s.yaw = rep.yaw;
        s.pitch = rep.pitch;
        s.send(&S::PlayerInput(play::PlayerInput { flags: rep.input }).encode());
        // the client tick's end: the next report may move again
        s.send(&S::ClientTickEnd(Empty).encode());
    }
    for (kind, data) in &rep.events {
        let mut d = wire::In::new(data);
        match *kind {
            wire::EV_DIG_START | wire::EV_DIG_ABORT | wire::EV_DIG_FINISH => {
                let (Some(x), Some(y), Some(z), Some(face)) = (d.i32(), d.i32(), d.i32(), d.u8()) else { continue };
                let action = match *kind { wire::EV_DIG_START => 0, wire::EV_DIG_ABORT => 1, _ => 2 };
                let seq = s.next_sequence();
                s.send(&S::PlayerAction(play::PlayerAction { action, pos: [x, y, z], direction: face, sequence: seq }).encode());
            }
            wire::EV_USE_ON => {
                let (Some(x), Some(y), Some(z), Some(face), Some(a), Some(b), Some(c)) = (d.i32(), d.i32(), d.i32(), d.u8(), d.u8(), d.u8(), d.u8()) else { continue };
                let seq = s.next_sequence();
                let cursor = [f32::from(a) / 255.0, f32::from(b) / 255.0, f32::from(c) / 255.0];
                s.send(&S::UseItemOn(play::UseItemOn { hand: 0, pos: [x, y, z], face: i32::from(face), cursor, inside: false, world_border: false, sequence: seq }).encode());
            }
            wire::EV_USE_ITEM => {
                let seq = s.next_sequence();
                let (yaw, pitch) = (s.yaw, s.pitch);
                s.send(&S::UseItem(play::UseItem { hand: 0, sequence: seq, yaw, pitch }).encode());
            }
            wire::EV_CHAT => {
                let text = String::from_utf8_lossy(d.rest()).to_string();
                if let Some(cmd) = text.strip_prefix('/') {
                    s.send(&S::ChatCommand(play::ChatCommand { command: cmd.to_owned() }).encode());
                } else if !text.is_empty() {
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_millis() as i64);
                    s.send(&S::Chat(play::Chat { message: text, timestamp: now, salt: 0, signature: None, last_seen: play::LastSeenUpdate { offset: 0, acknowledged: [0; 3], checksum: 0 } }).encode());
                }
            }
            wire::EV_RESPAWN => s.send(&S::ClientCommand(play::ClientCommand { action: 0 }).encode()),
            wire::EV_CREATIVE_SLOT => {
                let (Some(slot), Some(item), Some(count)) = (d.i16(), d.i32(), d.u8()) else { continue };
                let stack = (item > 0 && count > 0).then(|| horizon_protocol::item::Stack::new(item, i32::from(count)));
                s.send(&S::SetCreativeModeSlot(play::SetCreativeModeSlot { slot, item: stack }).encode());
            }
            wire::EV_ATTACK => {
                if let Some(id) = d.i32() {
                    s.send(&S::Attack(play::Attack { id }).encode());
                }
            }
            _ => {}
        }
    }
}

/// `apply_report_no_slot` and the hotbar slot (sent only when it changes).
pub fn apply_report(s: &mut State, rep: &wire::Report) {
    apply_report_no_slot(s, rep);
    let slot = i16::from(rep.slot.min(8));
    s.send(&play::Serverbound::SetCarriedItem(play::SetCarriedItem { slot }).encode());
}
