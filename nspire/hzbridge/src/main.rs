//! hzbridge: Horizon multiplayer for the TI-Nspire CX II.
//!
//! The calculator has no network: this program joins a Minecraft 26.3 server
//! on its behalf and passes the world to it over the USB cable (or over TCP
//! to the PC test client). See ../multiplayer/PLAN.md.
mod server;
mod wire;

use server::{Shared, State, lock};
use std::{
    io::{Read, Write},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const HELP: &str = "\
hzbridge: play Horizon on the TI-Nspire on a Minecraft 26.3 server

  --server HOST[:PORT]   the server (default 127.0.0.1:25565); online-mode=false servers only for now
  --name NAME            your player name (default NspirePlayer)
  --tcp PORT             talk to the PC test client on this TCP port instead of the USB cable
  --test SECONDS         join, receive the world for a while, print what came, quit (no calculator)
";

/// Most bytes in one answer: the calculator reads it in one go, so a big
/// answer costs it a frame (~2 MB/s over the cable: 64 KB = ~30 ms).
const ANSWER_MAX: usize = 64 * 1024;
/// A chunk asked for again this long after it was sent is sent again.
const RESEND: Duration = Duration::from_millis(1500);

struct Options {
    host: String,
    port: u16,
    name: String,
    tcp: Option<u16>,
    test: Option<u64>,
}

fn options() -> Result<Options, String> {
    let mut o = Options { host: "127.0.0.1".into(), port: 25565, name: "NspirePlayer".into(), tcp: None, test: None };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "-h" | "--help" => return Err(HELP.into()),
            "--server" => {
                let v = value()?;
                match v.rsplit_once(':') {
                    Some((h, p)) => { o.host = h.into(); o.port = p.parse().map_err(|_| "bad port")?; }
                    None => o.host = v,
                }
            }
            "--name" => o.name = value()?,
            "--tcp" => o.tcp = Some(value()?.parse().map_err(|_| "bad port")?),
            "--test" => o.test = Some(value()?.parse().map_err(|_| "bad seconds")?),
            _ => return Err(format!("unknown option {a}\n\n{HELP}")),
        }
    }
    Ok(o)
}

/// Connect (again) to the server; the reader runs on its own thread.
fn connect(o: &Options, state: &Shared) -> Result<(), String> {
    {
        let mut s = lock(state);
        let serial = s.join_serial;
        *s = State::default();
        s.join_serial = serial;
    }
    let c = server::join(&o.host, o.port, &o.name, 6, state)?;
    let (reader, writer) = c.split();
    {
        let mut s = lock(state);
        s.writer = Some(Arc::new(Mutex::new(writer)));
        s.connected = true;
    }
    let st = state.clone();
    std::thread::spawn(move || server::read_play(reader, st));
    Ok(())
}

/// One answer to a report: what is waiting, then the chunks the calculator wants, nearest first.
fn answer(s: &mut State, rep: &wire::Report, joined_serial: &mut u32) -> Vec<u8> {
    let mut payload = Vec::new();
    if *joined_serial != s.join_serial || rep.fresh {
        // a calculator that (re)connected starts from the JOIN record and the last teleport
        *joined_serial = s.join_serial;
        if !s.queue.iter().any(|r| r[0] == wire::R_JOIN) {
            payload.extend(s.join_record());
        }
        if rep.fresh && s.teleports_sent > 0 {
            let mut o = wire::Out::default();
            o.f64(s.pos[0]).f64(s.pos[1]).f64(s.pos[2]).f32(s.yaw).f32(s.pitch).u8(s.teleports_sent);
            s.queue.push_back(wire::record(wire::R_TELEPORT, &o.0));
            let ids: Vec<i32> = s.entities.keys().copied().collect();
            for id in ids {
                s.moved.remove(&id);
                let e = &s.entities[&id];
                let mut o = wire::Out::default();
                o.i32(id).str8(&e.kind).str8(s.names.get(&e.uuid).map_or("", |n| n.as_str()));
                o.f64(e.pos[0]).f64(e.pos[1]).f64(e.pos[2]).f32(e.yaw).f32(e.pitch).f32(e.head).u8(e.on_ground as u8);
                s.queue.push_back(wire::record(wire::R_ENT_ADD, &o.0));
            }
            s.sent_at.clear();
        }
    }
    while let Some(r) = s.queue.front() {
        if !payload.is_empty() && payload.len() + r.len() > ANSWER_MAX {
            break;
        }
        payload.extend(s.queue.pop_front().unwrap());
    }
    // entity moves: one record per entity, the latest position
    let moved: Vec<i32> = s.moved.drain().collect();
    for id in moved {
        if let Some(e) = s.entities.get(&id) {
            let mut o = wire::Out::default();
            o.i32(id).f64(e.pos[0]).f64(e.pos[1]).f64(e.pos[2]).f32(e.yaw).f32(e.pitch).f32(e.head).u8(e.on_ground as u8);
            payload.extend(wire::record(wire::R_ENT_MOVE, &o.0));
        }
    }
    // chunks the calculator asked for, in its order (nearest first)
    let now = Instant::now();
    for (kind, data) in &rep.events {
        if *kind != wire::EV_WANT || payload.len() >= ANSWER_MAX {
            continue;
        }
        let mut d = wire::In::new(data);
        let (Some(x), Some(z)) = (d.i32(), d.i32()) else { continue };
        if s.sent_at.get(&(x, z)).is_some_and(|t| now.duration_since(*t) < RESEND) {
            continue;
        }
        if let Some(r) = s.chunk_record(x, z) {
            payload.extend(r);
            s.sent_at.insert((x, z), now);
        }
    }
    s.bytes_to_calc += payload.len() as u64;
    if payload.is_empty() {
        return wire::NOTHING.to_vec();
    }
    let ans = wire::data_answer(&payload, rep.seq);
    // HZ_DEBUG: each answer's 512-byte blocks (compare with the calculator's log)
    if std::env::var_os("HZ_DEBUG").is_some() {
        println!("answer seq {} len {} sum {:08x}", rep.seq, payload.len(), wire::adler32(&payload));
        for (i, blk) in ans[wire::PACKET..].chunks(wire::PACKET).enumerate().take(12) {
            println!("  block {i}: {:08x} {:02x?}", wire::adler32(blk), &blk[..8]);
        }
    }
    ans
}

/// The cable or the TCP socket: whole packets in, whole answers out.
trait Link {
    fn read(&mut self, timeout: Duration) -> Option<Vec<u8>>;
    fn write(&mut self, data: &[u8]) -> Result<(), String>;
}

struct Tcp(std::net::TcpStream);
impl Link for Tcp {
    fn read(&mut self, timeout: Duration) -> Option<Vec<u8>> {
        self.0.set_read_timeout(Some(timeout)).ok()?;
        let mut len = [0u8; 4];
        self.0.read_exact(&mut len).ok()?;
        let n = u32::from_le_bytes(len) as usize;
        self.0.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
        let mut b = vec![0; n.min(1 << 20)];
        self.0.read_exact(&mut b).ok()?;
        Some(b)
    }
    fn write(&mut self, data: &[u8]) -> Result<(), String> {
        // a data answer goes as its 512-byte packets, like over the cable
        for p in data.chunks(wire::PACKET) {
            self.0.write_all(&(p.len() as u32).to_le_bytes()).map_err(|e| e.to_string())?;
            self.0.write_all(p).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

struct Usb {
    iface: nusb::Interface,
    rx: std::sync::mpsc::Receiver<Vec<u8>>,
}
impl Usb {
    fn open() -> Result<Self, String> {
        let info = nusb::list_devices().map_err(|e| e.to_string())?
            .find(|d| d.vendor_id() == 0x0451 && d.product_id() == 0xE022)
            .ok_or("no calculator on the cable (plug it in; close TI Student Software / n-link)")?;
        let dev = info.open().map_err(|e| format!("can't open the calculator: {e}"))?;
        let iface = dev.claim_interface(0).map_err(|e| format!("can't claim the calculator: {e}"))?;
        let (tx, rx) = std::sync::mpsc::channel();
        let reader = iface.clone();
        std::thread::spawn(move || {
            let mut queue = reader.bulk_in_queue(0x81);
            for _ in 0..4 {
                queue.submit(nusb::transfer::RequestBuffer::new(wire::PACKET));
            }
            loop {
                let done = futures_lite::future::block_on(queue.next_complete());
                if done.status.is_err() {
                    if tx.send(Vec::new()).is_err() { return; }
                    std::thread::sleep(Duration::from_millis(50));
                } else if tx.send(done.data.clone()).is_err() {
                    return;
                }
                queue.submit(nusb::transfer::RequestBuffer::reuse(done.data, wire::PACKET));
            }
        });
        Ok(Self { iface, rx })
    }
}
impl Link for Usb {
    fn read(&mut self, timeout: Duration) -> Option<Vec<u8>> {
        self.rx.recv_timeout(timeout).ok().filter(|v| !v.is_empty())
    }
    fn write(&mut self, data: &[u8]) -> Result<(), String> {
        let done = futures_lite::future::block_on(self.iface.bulk_out(0x01, data.to_vec()));
        done.status.map_err(|e| e.to_string())
    }
}

/// One calculator session: hello until it reports, then answer every report.
fn session(link: &mut dyn Link, o: &Options, state: &Shared) -> Result<(), String> {
    let mut joined_serial = 0u32;
    let mut last_report = Instant::now();
    let mut said_hello = false;
    let mut last_slot = 255u8;
    let mut joined_once = false;
    let mut ever = false;
    loop {
        let Some(p) = link.read(Duration::from_millis(if said_hello { 300 } else { 200 })) else {
            // hello while no calculator is here; in a session only after a
            // longer silence (the calculator is quiet while it builds the world)
            let quiet = if ever { 3 } else { 1 };
            if last_report.elapsed() > Duration::from_secs(quiet) {
                link.write(wire::HELLO)?;
                said_hello = true;
                last_report = Instant::now() - Duration::from_secs(quiet.saturating_sub(1));
            }
            // a calculator that was here went quiet: its session is over
            if ever && last_report.elapsed() > Duration::from_secs(10) {
                println!("the calculator went quiet");
                return Ok(());
            }
            continue;
        };
        let Some(rep) = wire::parse_report(&p) else { continue };
        last_report = Instant::now();
        ever = true;
        if rep.bye {
            link.write(wire::BYE_ACK)?;
            println!("the calculator left");
            // silence, so nothing reaches its OS
            let quiet = Instant::now();
            while quiet.elapsed() < Duration::from_secs(4) {
                let _ = link.read(Duration::from_millis(200));
            }
            return Ok(());
        }
        if rep.fresh {
            println!("calculator connected");
        }
        // the server: joined when a calculator session starts (not again on
        // every report after a kick: the calculator is told and leaves)
        if rep.fresh {
            joined_once = false;
        }
        if !lock(state).connected && !joined_once {
            joined_once = true;
            let why = lock(state).error.clone();
            if let Some(w) = why { println!("{w}"); }
            println!("joining {}:{} as {} ...", o.host, o.port, o.name);
            if let Err(e) = connect(o, state) {
                println!("{e}");
                let mut s = lock(state);
                s.queue.push_back(wire::record(wire::R_DISCONNECT, &wire::Out::default().str16(&e).0));
            }
        }
        let ans = {
            let mut s = lock(state);
            if s.connected {
                let slot_changed = rep.slot != last_slot;
                last_slot = rep.slot;
                let mut r = rep.clone();
                if !slot_changed { r.slot = 255; }
                apply(&mut s, &r);
            }
            answer(&mut s, &rep, &mut joined_serial)
        };
        link.write(&ans)?;
    }
}

fn apply(s: &mut State, rep: &wire::Report) {
    // a slot of 255 = unchanged (SetCarriedItem only on a change)
    if rep.slot == 255 {
        server::apply_report_no_slot(s, rep);
    } else {
        server::apply_report(s, rep);
    }
}

fn main() {
    let o = match options() {
        Ok(o) => o,
        Err(e) => { eprintln!("{e}"); std::process::exit(2); }
    };
    let state: Shared = Arc::new(Mutex::new(State::default()));
    if let Some(secs) = o.test {
        if let Err(e) = connect(&o, &state) { eprintln!("{e}"); std::process::exit(1); }
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(secs) {
            std::thread::sleep(Duration::from_millis(500));
            let mut s = lock(&state);
            // stay put where the server put us
            if s.teleports_sent > 0 {
                let rep = wire::Report { in_game: true, teleports: s.teleports_sent, pos: s.pos, yaw: s.yaw, pitch: s.pitch, move_flags: 1, slot: 255, ..Default::default() };
                server::apply_report_no_slot(&mut s, &rep);
            }
        }
        let s = lock(&state);
        let (cx, cz) = ((s.pos[0].floor() as i32).div_euclid(16), (s.pos[2].floor() as i32).div_euclid(16));
        let rec = s.chunk_record(cx, cz);
        println!("connected {} error {:?}", s.connected, s.error);
        println!("entity id {} gamemode {} dim {:?}", s.entity_id, s.gamemode, s.dim.as_ref().map(|d| (&d.name, d.min_y, d.height)));
        println!("position {:?} teleports {}", s.pos, s.teleports_sent);
        println!("chunks received {} held {}, entities {}, queued records {}", s.chunks_in, s.chunks.len(), s.entities.len(), s.queue.len());
        println!("biomes {}", s.registries.registries.get("minecraft:worldgen/biome").map_or(0, |v| v.len()));
        println!("chunk record at the player's chunk: {:?} bytes", rec.map(|r| r.len()));
        let mut kinds: std::collections::BTreeMap<&str, usize> = Default::default();
        for e in s.entities.values() { *kinds.entry(e.kind.as_str()).or_default() += 1; }
        println!("entity kinds {kinds:?}");
        return;
    }
    println!("hzbridge: Horizon multiplayer for the TI-Nspire. Server {}:{}, name {}", o.host, o.port, o.name);
    loop {
        let mut link: Box<dyn Link> = match o.tcp {
            Some(port) => {
                let l = std::net::TcpListener::bind(("127.0.0.1", port)).expect("tcp port");
                println!("waiting for the PC test client on port {port}");
                let (c, _) = l.accept().expect("accept");
                c.set_nodelay(true).ok();
                Box::new(Tcp(c))
            }
            None => match Usb::open() {
                Ok(u) => { println!("calculator found on the cable; open Horizon > Multiplayer on it"); Box::new(u) }
                Err(e) => { println!("{e}"); std::thread::sleep(Duration::from_secs(2)); continue; }
            },
        };
        // the cable stays open (its reader thread holds it): session after session on it
        loop {
            match session(link.as_mut(), &o, &state) {
                Ok(()) if o.tcp.is_some() => break,
                Ok(()) => std::thread::sleep(Duration::from_millis(500)),
                Err(e) => {
                    println!("link: {e}");
                    if o.tcp.is_some() {
                        break;
                    }
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
        }
    }
}
