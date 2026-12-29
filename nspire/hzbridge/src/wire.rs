//! The link between the calculator and the bridge (all little-endian).
//!
//! USB packets are at most 512 bytes. The calculator only ever ASKS (a report,
//! one packet); the bridge answers each report exactly once:
//! - 7-byte control packets: `HZH1` hello (sent while no calculator is
//!   connected), `HZN1` nothing new, `HZB1` bye acknowledged;
//! - or data: a 512-byte header `HZD1`, total u32 (header included, a
//!   multiple of 512), payload length u32, then the payload in packets.
//!   The payload is records: kind u8, length u32, the record's bytes.
//!
//! Over TCP (the PC test client) every packet is framed as u32 length + bytes.
//!
//! Report (calc -> bridge), one packet:
//!   0 "HZR1" | 4 seq u32 | 8 flags u8 (1 bye, 2 fresh, 4 in game)
//!   9 events length u16 | 11 teleports applied u8
//!  12 x f64 | 20 y f64 | 28 z f64 | 36 yaw f32 | 40 pitch f32
//!  44 move flags u8 (1 on ground, 2 horizontal collision) | 45 input u8
//!  46 hotbar slot u8 | 47 view radius u8 | 48.. events: kind u8, len u8, data
pub const PACKET: usize = 512;
pub const HELLO: &[u8; 7] = b"HZH1\0\0\0";
pub const NOTHING: &[u8; 7] = b"HZN1\0\0\0";
pub const BYE_ACK: &[u8; 7] = b"HZB1\0\0\0";
pub const REPORT_HEAD: usize = 48;

// events (calc -> bridge)
pub const EV_DIG_START: u8 = 1;
pub const EV_DIG_ABORT: u8 = 2;
pub const EV_DIG_FINISH: u8 = 3;
pub const EV_USE_ON: u8 = 4;
pub const EV_USE_ITEM: u8 = 5;
pub const EV_CHAT: u8 = 6;
pub const EV_SWING: u8 = 7;
pub const EV_RESPAWN: u8 = 8;
pub const EV_CREATIVE_SLOT: u8 = 9;
pub const EV_ATTACK: u8 = 10;
pub const EV_INTERACT: u8 = 11;
pub const EV_WANT: u8 = 12;

// records (bridge -> calc)
pub const R_JOIN: u8 = 1;
pub const R_CHUNK: u8 = 2;
pub const R_FORGET: u8 = 3;
pub const R_BLOCK: u8 = 4;
pub const R_TELEPORT: u8 = 5;
pub const R_ENT_ADD: u8 = 6;
pub const R_ENT_MOVE: u8 = 7;
pub const R_ENT_REMOVE: u8 = 8;
pub const R_CHAT: u8 = 9;
pub const R_HEALTH: u8 = 10;
pub const R_TIME: u8 = 11;
pub const R_GAMEMODE: u8 = 12;
pub const R_SLOT: u8 = 13;
pub const R_DISCONNECT: u8 = 14;

#[derive(Default)]
pub struct Out(pub Vec<u8>);
impl Out {
    pub fn u8(&mut self, v: u8) -> &mut Self { self.0.push(v); self }
    pub fn i8(&mut self, v: i8) -> &mut Self { self.0.push(v as u8); self }
    pub fn u16(&mut self, v: u16) -> &mut Self { self.0.extend_from_slice(&v.to_le_bytes()); self }
    pub fn i16(&mut self, v: i16) -> &mut Self { self.0.extend_from_slice(&v.to_le_bytes()); self }
    pub fn u32(&mut self, v: u32) -> &mut Self { self.0.extend_from_slice(&v.to_le_bytes()); self }
    pub fn i32(&mut self, v: i32) -> &mut Self { self.0.extend_from_slice(&v.to_le_bytes()); self }
    pub fn i64(&mut self, v: i64) -> &mut Self { self.0.extend_from_slice(&v.to_le_bytes()); self }
    pub fn f32(&mut self, v: f32) -> &mut Self { self.0.extend_from_slice(&v.to_le_bytes()); self }
    pub fn f64(&mut self, v: f64) -> &mut Self { self.0.extend_from_slice(&v.to_le_bytes()); self }
    pub fn bytes(&mut self, v: &[u8]) -> &mut Self { self.0.extend_from_slice(v); self }
    /// A short string: u8 length (cut at 255 bytes on a char boundary).
    pub fn str8(&mut self, s: &str) -> &mut Self {
        let mut n = s.len().min(255);
        while !s.is_char_boundary(n) { n -= 1; }
        self.u8(n as u8).bytes(&s.as_bytes()[..n])
    }
    pub fn str16(&mut self, s: &str) -> &mut Self {
        let n = s.len().min(4000);
        let mut n = n;
        while !s.is_char_boundary(n) { n -= 1; }
        self.u16(n as u16).bytes(&s.as_bytes()[..n])
    }
}

/// A record: kind, length, bytes.
pub fn record(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(body.len() + 5);
    v.push(kind);
    v.extend_from_slice(&(body.len() as u32).to_le_bytes());
    v.extend_from_slice(body);
    v
}

pub struct In<'a> { pub b: &'a [u8], pub at: usize }
impl<'a> In<'a> {
    pub fn new(b: &'a [u8]) -> Self { Self { b, at: 0 } }
    pub fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.at..self.at + n)?;
        self.at += n;
        Some(s)
    }
    pub fn u8(&mut self) -> Option<u8> { self.take(1).map(|s| s[0]) }
    pub fn i16(&mut self) -> Option<i16> { self.take(2).map(|s| i16::from_le_bytes([s[0], s[1]])) }
    pub fn u16(&mut self) -> Option<u16> { self.take(2).map(|s| u16::from_le_bytes([s[0], s[1]])) }
    pub fn i32(&mut self) -> Option<i32> { self.take(4).map(|s| i32::from_le_bytes(s.try_into().unwrap())) }
    pub fn u32(&mut self) -> Option<u32> { self.take(4).map(|s| u32::from_le_bytes(s.try_into().unwrap())) }
    pub fn f32(&mut self) -> Option<f32> { self.take(4).map(|s| f32::from_le_bytes(s.try_into().unwrap())) }
    pub fn f64(&mut self) -> Option<f64> { self.take(8).map(|s| f64::from_le_bytes(s.try_into().unwrap())) }
    pub fn rest(&mut self) -> &'a [u8] { let s = &self.b[self.at.min(self.b.len())..]; self.at = self.b.len(); s }
}

/// The calculator's report.
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub seq: u32,
    pub bye: bool,
    pub fresh: bool,
    pub in_game: bool,
    pub teleports: u8,
    pub pos: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub move_flags: u8,
    pub input: u8,
    pub slot: u8,
    pub radius: u8,
    pub events: Vec<(u8, Vec<u8>)>,
}

pub fn parse_report(p: &[u8]) -> Option<Report> {
    if p.len() < REPORT_HEAD || &p[..4] != b"HZR1" {
        return None;
    }
    let mut r = In::new(p);
    r.take(4)?;
    let seq = r.u32()?;
    let flags = r.u8()?;
    let elen = r.u16()? as usize;
    let teleports = r.u8()?;
    let pos = [r.f64()?, r.f64()?, r.f64()?];
    let (yaw, pitch) = (r.f32()?, r.f32()?);
    let (move_flags, input, slot, radius) = (r.u8()?, r.u8()?, r.u8()?, r.u8()?);
    let mut events = Vec::new();
    let ev = p.get(REPORT_HEAD..REPORT_HEAD + elen)?;
    let mut e = In::new(ev);
    while let Some(kind) = e.u8() {
        let n = e.u8()? as usize;
        events.push((kind, e.take(n)?.to_vec()));
    }
    Some(Report { seq, bye: flags & 1 != 0, fresh: flags & 2 != 0, in_game: flags & 4 != 0, teleports, pos, yaw, pitch, move_flags, input, slot, radius, events })
}

/// Adler-32 of the payload (in every data answer: a garbled answer is thrown away).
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

/// An answer carrying `payload`: the header packet (the report's seq it
/// answers at 12, the payload's Adler-32 at 16) and the payload, padded to 512.
pub fn data_answer(payload: &[u8], seq: u32) -> Vec<u8> {
    let total = (PACKET + payload.len()).div_ceil(PACKET) * PACKET;
    let mut v = vec![0u8; total];
    v[..4].copy_from_slice(b"HZD1");
    v[4..8].copy_from_slice(&(total as u32).to_le_bytes());
    v[8..12].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    v[12..16].copy_from_slice(&seq.to_le_bytes());
    v[16..20].copy_from_slice(&adler32(payload).to_le_bytes());
    v[PACKET..PACKET + payload.len()].copy_from_slice(payload);
    v
}
