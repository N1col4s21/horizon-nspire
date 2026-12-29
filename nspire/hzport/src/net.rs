//! Multiplayer: the link to hzbridge on the laptop, which plays on a
//! Minecraft 26.3 server for the calculator (../hzbridge, ../multiplayer/PLAN.md).
//!
//! PULL protocol, as Nspire Web's: the calculator sends a report (its
//! position, look and what it did); the bridge answers each with exactly one
//! answer (nothing new, or records: chunks, blocks, entities, chat...). The
//! formats are hzbridge/src/wire.rs's.
use horizon_core::paletted::PalettedContainer;
use horizon_render_core::chunk::{BIOME_STRATEGY, Chunk, Light, Section};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

pub const PACKET: usize = 512;

// events (calc -> bridge)
pub const EV_DIG_START: u8 = 1;
pub const EV_DIG_ABORT: u8 = 2;
pub const EV_DIG_FINISH: u8 = 3;
pub const EV_USE_ON: u8 = 4;
pub const EV_USE_ITEM: u8 = 5;
pub const EV_CHAT: u8 = 6;
pub const EV_RESPAWN: u8 = 8;
pub const EV_CREATIVE_SLOT: u8 = 9;
pub const EV_ATTACK: u8 = 10;
pub const EV_WANT: u8 = 12;

/// The world as the server lays it out (the JOIN record).
#[derive(Clone, Debug, Default)]
pub struct Join {
    pub entity_id: i32,
    pub gamemode: u8,
    pub min_y: i32,
    pub height: i32,
    pub sky: bool,
    pub dimension: String,
    pub biomes: Vec<String>,
    pub serial: u32,
}

#[derive(Clone, Debug)]
pub enum Record {
    Join(Join),
    Forget(i32, i32),
    Block([i32; 3], u32),
    Teleport { pos: [f64; 3], yaw: f32, pitch: f32, n: u8 },
    EntAdd { id: i32, kind: String, name: String, pos: [f64; 3], yaw: f32, pitch: f32, head: f32 },
    EntMove { id: i32, pos: [f64; 3], yaw: f32, pitch: f32, head: f32, on_ground: bool },
    EntRemove(i32),
    Chat(String),
    Health { health: f32, food: u8, saturation: f32 },
    Time(i64),
    GameMode(u8),
    Disconnect(String),
}

struct In<'a> {
    b: &'a [u8],
    at: usize,
}
impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.at..self.at + n)?;
        self.at += n;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> { self.take(1).map(|s| s[0]) }
    fn i8(&mut self) -> Option<i8> { self.u8().map(|v| v as i8) }
    fn u16(&mut self) -> Option<u16> { self.take(2).map(|s| u16::from_le_bytes([s[0], s[1]])) }
    fn i32(&mut self) -> Option<i32> { self.take(4).map(|s| i32::from_le_bytes(s.try_into().unwrap())) }
    fn u32(&mut self) -> Option<u32> { self.take(4).map(|s| u32::from_le_bytes(s.try_into().unwrap())) }
    fn i64(&mut self) -> Option<i64> { self.take(8).map(|s| i64::from_le_bytes(s.try_into().unwrap())) }
    fn f32(&mut self) -> Option<f32> { self.take(4).map(|s| f32::from_le_bytes(s.try_into().unwrap())) }
    fn f64(&mut self) -> Option<f64> { self.take(8).map(|s| f64::from_le_bytes(s.try_into().unwrap())) }
    fn str8(&mut self) -> Option<String> {
        let n = self.u8()? as usize;
        Some(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
    fn str16(&mut self) -> Option<String> {
        let n = self.u16()? as usize;
        Some(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
}

// ---------------------------------------------------------------- the cable / TCP
#[cfg(target_os = "horizon")]
mod link {
    unsafe extern "C" {
        fn hn_link_open() -> i32;
        fn hn_link_seen(seen: i32);
        fn hn_link_rx(dst: *mut u8, room: i32) -> i32;
        fn hn_link_tx_ready() -> i32;
        fn hn_link_tx(buf: *const u8, n: i32);
        fn hn_link_drop_out();
    }
    pub struct Link;
    impl Link {
        pub fn open() -> Option<Self> {
            (unsafe { hn_link_open() } != 0).then_some(Link)
        }
        pub fn seen(&mut self, s: bool) {
            unsafe { hn_link_seen(s as i32) }
        }
        pub fn rx(&mut self, buf: &mut [u8; 512]) -> usize {
            unsafe { hn_link_rx(buf.as_mut_ptr(), 512) }.max(0) as usize
        }
        pub fn tx_ready(&mut self) -> bool {
            unsafe { hn_link_tx_ready() != 0 }
        }
        pub fn tx(&mut self, b: &[u8]) {
            unsafe { hn_link_tx(b.as_ptr(), b.len() as i32) }
        }
        pub fn drop_out(&mut self) {
            unsafe { hn_link_drop_out() }
        }
    }
}

/// The PC test build: the same packets over TCP (u32 length + bytes), to
/// hzbridge --tcp PORT (port from HZ_NET_PORT, default 25570).
#[cfg(not(target_os = "horizon"))]
mod link {
    use std::io::{Read, Write};
    pub struct Link {
        s: std::net::TcpStream,
        buf: Vec<u8>,
    }
    impl Link {
        pub fn open() -> Option<Self> {
            let port: u16 = std::env::var("HZ_NET_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(25570);
            let s = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
            s.set_nonblocking(true).ok()?;
            s.set_nodelay(true).ok();
            Some(Link { s, buf: Vec::new() })
        }
        pub fn seen(&mut self, _: bool) {}
        pub fn rx(&mut self, out: &mut [u8; 512]) -> usize {
            let mut tmp = [0u8; 65536];
            match self.s.read(&mut tmp) {
                Ok(n) if n > 0 => self.buf.extend_from_slice(&tmp[..n]),
                _ => {}
            }
            if self.buf.len() < 4 {
                return 0;
            }
            let n = u32::from_le_bytes(self.buf[..4].try_into().unwrap()) as usize;
            if self.buf.len() < 4 + n {
                return 0;
            }
            let n = n.min(512);
            out[..n].copy_from_slice(&self.buf[4..4 + n]);
            self.buf.drain(..4 + n);
            n
        }
        pub fn tx_ready(&mut self) -> bool {
            true
        }
        pub fn tx(&mut self, b: &[u8]) {
            self.s.set_nonblocking(false).ok();
            let _ = self.s.write_all(&(b.len() as u32).to_le_bytes());
            let _ = self.s.write_all(b);
            self.s.set_nonblocking(true).ok();
        }
        pub fn drop_out(&mut self) {}
    }
}

/// The server's world as the endless world streams it (endless.rs `net`):
/// the chunks received and not yet in, those it wants next.
#[derive(Default)]
pub struct NetWorld {
    /// the server's biome ids to the render side's
    pub biome_map: Vec<u16>,
    pub chunks: HashMap<(i32, i32), Vec<u8>>,
    pub want: Vec<(i32, i32)>,
}

/// What the calculator tells in each report.
#[derive(Clone, Copy, Debug, Default)]
pub struct Me {
    pub in_game: bool,
    pub pos: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub collided: bool,
    pub input: u8,
    pub slot: u8,
    pub radius: u8,
}

pub struct Net {
    link: link::Link,
    pub seen: bool,
    seq: u32,
    fresh: bool,
    waiting: bool,
    asked_at: std::time::Instant,
    rx: Vec<u8>,
    total: usize,
    events: Vec<u8>,
    /// teleports applied (the bridge waits for them before trusting positions)
    pub teleports: u8,
    pub records: VecDeque<Record>,
    /// chunks received (zlib'd, see `chunk`), by position
    pub chunks: HashMap<(i32, i32), Vec<u8>>,
    pub join: Option<Join>,
    pub bytes_in: u64,
    pub answers: u64,
    /// answers thrown away (garbled, or not for the last report)
    pub bad: u64,
    /// the seq of the last report sent
    last_seq: u32,
    /// what went wrong with the link, for the log file (the first lines only)
    pub diag: Vec<String>,
    diag_total: usize,
    /// packets in, data packets dropped as not the start of an answer
    pub packets: u64,
    pub dropped: u64,
}

impl Net {
    pub fn open() -> Option<Self> {
        Some(Net {
            link: link::Link::open()?,
            seen: false,
            seq: 0,
            fresh: true,
            waiting: false,
            asked_at: std::time::Instant::now(),
            rx: Vec::new(),
            total: 0,
            events: Vec::new(),
            teleports: 0,
            records: VecDeque::new(),
            chunks: HashMap::new(),
            join: None,
            bytes_in: 0,
            answers: 0,
            bad: 0,
            last_seq: 0,
            diag: Vec::new(),
            diag_total: 0,
            packets: 0,
            dropped: 0,
        })
    }

    /// An event for the next report (dropped when the report is full).
    pub fn event(&mut self, kind: u8, data: &[u8]) {
        if self.events.len() + 2 + data.len() <= PACKET - 48 && data.len() < 256 {
            self.events.push(kind);
            self.events.push(data.len() as u8);
            self.events.extend_from_slice(data);
        }
    }
    pub fn want(&mut self, x: i32, z: i32) {
        let mut d = [0u8; 8];
        d[..4].copy_from_slice(&x.to_le_bytes());
        d[4..].copy_from_slice(&z.to_le_bytes());
        self.event(EV_WANT, &d);
    }

    fn report(&mut self, me: &Me, bye: bool) {
        let mut p = [0u8; PACKET];
        p[..4].copy_from_slice(b"HZR1");
        p[4..8].copy_from_slice(&self.seq.to_le_bytes());
        self.last_seq = self.seq;
        self.seq = self.seq.wrapping_add(1);
        p[8] = u8::from(bye) | if self.fresh { 2 } else { 0 } | if me.in_game { 4 } else { 0 };
        let ev = std::mem::take(&mut self.events);
        p[9..11].copy_from_slice(&(ev.len() as u16).to_le_bytes());
        p[11] = self.teleports;
        for (i, v) in me.pos.iter().enumerate() {
            p[12 + i * 8..20 + i * 8].copy_from_slice(&v.to_le_bytes());
        }
        p[36..40].copy_from_slice(&me.yaw.to_le_bytes());
        p[40..44].copy_from_slice(&me.pitch.to_le_bytes());
        p[44] = u8::from(me.on_ground) | if me.collided { 2 } else { 0 };
        p[45] = me.input;
        p[46] = me.slot;
        p[47] = me.radius;
        p[48..48 + ev.len()].copy_from_slice(&ev);
        self.link.tx(&p[..48 + ev.len()]);
        self.fresh = false;
        self.waiting = !bye;
        self.asked_at = std::time::Instant::now();
    }

    /// Packets in for up to `budget_ms` (all of an answer once it started),
    /// then the next report when the answer is in. False: the bridge is gone.
    pub fn pump(&mut self, me: &Me, budget_ms: u64) -> bool {
        let t = std::time::Instant::now();
        let mut buf = [0u8; 512];
        let mut quiet = 0u32;
        loop {
            let n = self.link.rx(&mut buf);
            if n == 0 {
                quiet += 1;
                // mid-answer the rest follows within microseconds
                let limit = if self.total > 0 { 200_000 } else { 400 };
                if quiet > limit || (self.total == 0 && t.elapsed().as_millis() as u64 >= budget_ms) {
                    break;
                }
                continue;
            }
            quiet = 0;
            self.packet(&buf[..n]);
            if !self.waiting && self.total == 0 {
                break;
            }
        }
        if self.seen && !self.waiting && self.link.tx_ready() {
            self.report(me, false);
        }
        // no answer for 8 s: the bridge went away; wait for its hello again
        if self.seen && self.waiting && self.asked_at.elapsed().as_secs() > 8 {
            let line = format!("no answer for 8 s ({} packets, {} answers, mid-answer {} of {})", self.packets, self.answers, self.rx.len(), self.total);
            self.note(line);
            self.seen = false;
            self.waiting = false;
            self.total = 0;
            self.rx.clear();
            self.link.seen(false);
            return false;
        }
        true
    }

    fn note(&mut self, s: String) {
        self.diag_total += 1;
        if self.diag_total <= 12 {
            self.diag.push(s);
        }
    }

    fn packet(&mut self, p: &[u8]) {
        self.packets += 1;
        if p.len() == 7 {
            // control packets are never inside an answer
            self.rx.clear();
            self.total = 0;
            match &p[..4] {
                b"HZH1" => {
                    let line = format!("hello from the bridge (seen {}, waiting {}, {} packets, {} answers)", self.seen, self.waiting, self.packets, self.answers);
                    self.note(line);
                    // the bridge (re)started: everything again from the start
                    self.seen = true;
                    self.link.seen(true);
                    self.fresh = true;
                    self.waiting = false;
                    self.chunks.clear();
                }
                b"HZN1" => {
                    self.waiting = false;
                    self.answers += 1;
                }
                _ => {}
            }
            return;
        }
        if !self.seen {
            return;
        }
        if self.total == 0 {
            if p.len() != PACKET || &p[..4] != b"HZD1" {
                self.dropped += 1;
                let head: Vec<String> = p.iter().take(12).map(|b| format!("{b:02x}")).collect();
                self.note(format!("dropped packet of {} bytes: {}", p.len(), head.join(" ")));
                return;
            }
            let total = u32::from_le_bytes(p[4..8].try_into().unwrap()) as usize;
            if total < PACKET || total % PACKET != 0 || total > 4 << 20 {
                self.note(format!("bad answer size {total}"));
                return;
            }
            self.total = total;
            self.rx.clear();
            self.rx.reserve(total);
        }
        self.rx.extend_from_slice(p);
        if self.rx.len() >= self.total {
            let len = u32::from_le_bytes(self.rx[8..12].try_into().unwrap()) as usize;
            let seq = u32::from_le_bytes(self.rx[12..16].try_into().unwrap());
            let sum = u32::from_le_bytes(self.rx[16..20].try_into().unwrap());
            let payload = std::mem::take(&mut self.rx);
            self.total = 0;
            self.waiting = false;
            self.answers += 1;
            self.bytes_in += payload.len() as u64;
            let body = payload.get(PACKET..PACKET + len).filter(|_| payload.len() == self.total_was(len));
            // answers come in order: one for an earlier report (two were out
            // after a hello) is good too, and the newest is still awaited
            let behind = self.last_seq.wrapping_sub(seq);
            if behind != 0 && behind < 16 {
                self.waiting = true;
            }
            match body {
                Some(b) if behind < 16 && adler32(b) == sum => self.records_of(b),
                _ => {
                    // garbled or late: thrown away, and the bridge sends its state again
                    self.bad += 1;
                    self.fresh = true;
                    let got = payload.get(PACKET..PACKET + len).map_or(0, adler32);
                    let line = format!("bad answer: len {len}, {} bytes (want {}), seq {seq} for report {}, sum {sum:08x} got {got:08x}, first {:02x?}", payload.len(), self.total_was(len), self.last_seq, payload.get(PACKET..PACKET + 8.min(len)).unwrap_or(&[]));
                    ndless_rt_line(&line);
                    self.note(line);
                    // each 512-byte block of the payload: its Adler-32 and first bytes
                    if self.diag_total <= 3 {
                        for (i, blk) in payload[PACKET..].chunks(PACKET).enumerate().take(12) {
                            let line = format!("  block {i}: {:08x} {:02x?}", adler32(blk), &blk[..8]);
                            self.note(line);
                            self.diag_total -= 1;
                        }
                    }
                }
            }
        }
    }

    fn records_of(&mut self, mut b: &[u8]) {
        while b.len() >= 5 {
            let kind = b[0];
            let n = u32::from_le_bytes(b[1..5].try_into().unwrap()) as usize;
            let Some(body) = b.get(5..5 + n) else { break };
            b = &b[5 + n..];
            let mut r = In { b: body, at: 0 };
            let rec = match kind {
                1 => (|| {
                    let (entity_id, gamemode, min_y, height, sky) = (r.i32()?, r.u8()?, r.i32()?, r.i32()?, r.u8()? != 0);
                    let dimension = r.str8()?;
                    let n = r.u16()? as usize;
                    let biomes = (0..n).map(|_| r.str8()).collect::<Option<Vec<_>>>()?;
                    let serial = r.u32()?;
                    Some(Record::Join(Join { entity_id, gamemode, min_y, height, sky, dimension, biomes, serial }))
                })(),
                2 => {
                    if let (Some(x), Some(z)) = (r.i32(), r.i32()) {
                        self.chunks.insert((x, z), body[8..].to_vec());
                    }
                    None
                }
                3 => (|| {
                    let (x, z) = (r.i32()?, r.i32()?);
                    Some(Record::Forget(x, z))
                })(),
                4 => (|| Some(Record::Block([r.i32()?, r.i32()?, r.i32()?], r.u32()?)))(),
                5 => (|| Some(Record::Teleport { pos: [r.f64()?, r.f64()?, r.f64()?], yaw: r.f32()?, pitch: r.f32()?, n: r.u8()? }))(),
                6 => (|| {
                    let id = r.i32()?;
                    let (kind, name) = (r.str8()?, r.str8()?);
                    Some(Record::EntAdd { id, kind, name, pos: [r.f64()?, r.f64()?, r.f64()?], yaw: r.f32()?, pitch: r.f32()?, head: r.f32()? })
                })(),
                7 => (|| Some(Record::EntMove { id: r.i32()?, pos: [r.f64()?, r.f64()?, r.f64()?], yaw: r.f32()?, pitch: r.f32()?, head: r.f32()?, on_ground: r.u8()? != 0 }))(),
                8 => r.i32().map(Record::EntRemove),
                9 => r.str16().map(Record::Chat),
                10 => (|| Some(Record::Health { health: r.f32()?, food: r.u8()?, saturation: r.f32()? }))(),
                11 => r.i64().map(Record::Time),
                12 => r.u8().map(Record::GameMode),
                14 => r.str16().map(|s| Record::Disconnect(if s.is_empty() { "the server closed the connection".into() } else { s })),
                _ => None,
            };
            if let Some(Record::Join(j)) = &rec {
                self.join = Some(j.clone());
                self.chunks.clear();
            }
            if let Some(Record::Forget(x, z)) = &rec {
                self.chunks.remove(&(*x, *z));
            }
            if let Some(rec) = rec {
                self.records.push_back(rec);
            }
        }
    }

    /// The whole size of an answer whose payload is `len` bytes.
    fn total_was(&self, len: usize) -> usize {
        (PACKET + len).div_ceil(PACKET) * PACKET
    }

    /// Say goodbye: one bye, the bridge's ack, and nothing left on the wire
    /// (a left-over packet reaching the OS restarted the calculator in nspire-remote).
    pub fn close(&mut self) {
        if !self.seen {
            return;
        }
        let me = Me::default();
        let t = std::time::Instant::now();
        // the answer being waited for first
        while self.waiting && t.elapsed().as_secs() < 3 {
            let mut buf = [0u8; 512];
            let n = self.link.rx(&mut buf);
            if n > 0 {
                self.packet(&buf[..n]);
            }
        }
        let mut said = false;
        let mut acked = false;
        let t = std::time::Instant::now();
        while !acked && t.elapsed().as_secs() < 5 {
            if !said && self.link.tx_ready() {
                self.report(&me, true);
                said = true;
            }
            let mut buf = [0u8; 512];
            let n = self.link.rx(&mut buf);
            if n == 7 && &buf[..4] == b"HZB1" {
                acked = true;
            }
        }
        if !acked {
            self.link.drop_out();
        }
        for _ in 0..200_000 {
            if self.link.tx_ready() {
                break;
            }
        }
        let mut quiet = 0;
        let mut buf = [0u8; 512];
        while quiet < 200_000 {
            if self.link.rx(&mut buf) > 0 { quiet = 0 } else { quiet += 1 }
        }
        self.link.seen(false);
        self.seen = false;
    }
}

/// Adler-32 (the bridge's checksum of every answer).
pub fn adler32(b: &[u8]) -> u32 {
    let (mut a, mut s) = (1u32, 0u32);
    for c in b.chunks(5552) {
        for &x in c {
            a += u32::from(x);
            s += a;
        }
        a %= 65521;
        s %= 65521;
    }
    s << 16 | a
}

/// A line to the serial port (the emulator's log) on the calculator; stderr on the PC.
fn ndless_rt_line(s: &str) {
    #[cfg(target_os = "horizon")]
    ndless_rt::serial_line(s);
    #[cfg(not(target_os = "horizon"))]
    eprintln!("{s}");
}

/// A chunk record (zlib'd) into a column; its surface sections (lowest and
/// highest top section, in the column's own section numbers). `biome_map`:
/// the server's biome ids to the render side's.
pub fn chunk(x: i32, z: i32, data: &[u8], biome_map: &[u16]) -> Option<(Chunk, (i32, i32))> {
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib(data).ok()?;
    let mut r = In { b: &raw, at: 0 };
    let min_y = r.i32()?;
    let n = r.u8()? as usize;
    let (lo, hi) = (i32::from(r.i8()?), i32::from(r.i8()?));
    let mut chunk = Chunk::empty(x, z);
    let offset = (min_y - chunk.min_y()).div_euclid(16);
    let mut lights = vec![Light::Uniform(0xF0); chunk.sections.len()];
    let mut buf = [0u32; 4096];
    for s in 0..n {
        let count = r.u16()? as usize;
        let palette: Vec<u16> = (0..count).map(|_| r.u16()).collect::<Option<_>>()?;
        let uniform = count <= 1;
        if !uniform {
            if count <= 256 {
                let idx = r.take(4096)?;
                for (o, &i) in buf.iter_mut().zip(idx) {
                    *o = u32::from(*palette.get(i as usize)?);
                }
            } else {
                let idx = r.take(8192)?;
                for (o, i) in buf.iter_mut().zip(idx.chunks_exact(2)) {
                    *o = u32::from(*palette.get(u16::from_le_bytes([i[0], i[1]]) as usize)?);
                }
            }
        }
        let bio = r.take(64)?;
        let light = match r.u8()? {
            0 => Light::Uniform(r.u8()?),
            _ => {
                let mut a = Box::new([0u8; 4096]);
                a.copy_from_slice(r.take(4096)?);
                Light::Full(a)
            }
        };
        let t = offset + s as i32;
        if !(0..chunk.sections.len() as i32).contains(&t) {
            continue;
        }
        let sec = Arc::make_mut(&mut chunk.sections[t as usize]);
        if uniform {
            let v = u32::from(palette.first().copied().unwrap_or(0));
            if v != 0 {
                buf.fill(v);
                sec.blocks = Section::from_blocks(&buf);
            }
        } else {
            sec.blocks = Section::from_blocks(&buf);
        }
        let biomes: Vec<u32> = bio.iter().map(|&b| u32::from(biome_map.get(b as usize).copied().unwrap_or(0))).collect();
        sec.biomes = PalettedContainer::from_values(BIOME_STRATEGY, &biomes);
        lights[t as usize] = light;
    }
    crate::scene::set_lighting(&mut chunk, lights);
    chunk.lit = true;
    Some((chunk, (lo + offset, hi + offset)))
}
