//! A world's chunks on flash, any number of them, each kept as Horizon's
//! proto chunk (`ProtoChunk::nspire_save`: blocks, biomes, heightmaps and
//! its generation stage) and zlib-compressed at miniz's highest level. A
//! chunk is written once generated and again whenever a neighbour's
//! decoration reaches into it; the player's own changes stay in `edits.tns`.
//!
//! The file only grows: a record for a chunk that is already there replaces
//! it, so a write that is cut short leaves the earlier chunks whole. Once
//! more than half the file is replaced records, `compact` writes it anew.
//!
//! "HZCHK002", i32 spawn target column x z, the generator's biome names (u32
//! count, u16 length + bytes each), then records: i32 x z, u8 flags (1 =
//! decorated), u32 length, the zlib'd packed chunk (`pack`): each 16³
//! section as a palette of its block states and a byte per block (two past
//! 256 states), the biome cells, and only which heightmaps the chunk had:
//! they are made again from the blocks when it is loaded. A third of the
//! size of zlib'd `nspire_save` bytes.
//!
//! The same file holds the area's meshes (`put_bytes`, `get_bytes`: any
//! bytes, zlib'd as they are), and `Scratch` keeps chunks on flash without
//! zlib while a generator needs the memory.
use crate::scene::Error;
use horizon_world::worldgen::terrain::PreLightChunkStage;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"HZCHK002";
pub const DECORATED: u8 = 1;
/// A record that starts with its unpacked length (u32), then its zlib
/// stream: written as a stream (`put_with`), read back as one in exactly
/// the room it takes or a piece at a time (`reader`).
pub const RAWLEN: u8 = 0x80;
/// A record of the bytes as given, not zlib'd (`put_stored`: the Nether's
/// run-length coded chunks, written without the compressor's ~250 KB)
pub const STORED: u8 = 0x40;

/// The one zlib compressor every store writes with (~200 KB in one piece:
/// made once and kept, not once a record, which on a heap the game has cut
/// up stops finding the room). `release_compressor` gives it back.
static COMPRESSOR: std::sync::Mutex<Option<Box<miniz_oxide::deflate::core::CompressorOxide>>> = std::sync::Mutex::new(None);
pub fn release_compressor() {
    if let Ok(mut c) = COMPRESSOR.lock() {
        *c = None;
    }
}

#[derive(Clone, Copy)]
struct Entry {
    at: u64,
    len: u32,
    flags: u8,
}

pub struct Store {
    path: PathBuf,
    /// where each chunk's latest record is
    index: HashMap<(i32, i32), Entry>,
    /// the column the world spawns at (NoiseSpawnFinder's target)
    pub target: [i32; 2],
    /// the generator's biome names, by its biome ids
    pub biome_names: Vec<String>,
    /// bytes of records replaced by later ones
    stale: u64,
    end: u64,
    /// the zlib level records are written with (miniz's highest, 10, by default)
    pub level: u8,
}

/// `tmp` put in place of `path`: renamed, or where that isn't available
/// copied over (by hand: `fs::copy` asks for fstat, which Ndless lacks).
pub fn replace(tmp: &Path, path: &Path) -> std::io::Result<()> {
    let _ = std::fs::remove_file(path);
    if std::fs::rename(tmp, path).is_ok() {
        return Ok(());
    }
    {
        let mut r = File::open(tmp)?;
        let mut w = File::create(path)?;
        let mut buf = vec![0u8; 16 << 10];
        loop {
            let n = r.read(&mut buf)?;
            if n == 0 {
                break;
            }
            w.write_all(&buf[..n])?;
        }
        w.flush()?;
    }
    std::fs::remove_file(tmp)
}

/// An existing file opened to write into without emptying it. Not std's
/// write-only open: Ndless makes O_WRONLY an fopen(`w`), which truncates;
/// O_RDWR is `r+`.
fn rw(path: &Path) -> std::io::Result<File> {
    std::fs::OpenOptions::new().read(true).write(true).open(path)
}

/// Whether `path` holds a chunk store (else perhaps an older world file).
pub fn is_store(path: &Path) -> bool {
    let mut head = [0u8; 8];
    File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok() && &head == MAGIC
}

/// A packed chunk's flags: decorated or not, by its stage.
fn packed_flags(packed: &[u8]) -> u8 {
    if packed.get(16) == Some(&(PreLightChunkStage::Features as u8)) { DECORATED } else { 0 }
}

/// The generation stage a `nspire_save` record ends with: decorated or not.
pub fn decorated(raw: &[u8]) -> bool {
    raw.last() == Some(&(PreLightChunkStage::Features as u8))
}

impl Store {
    /// A new store at `path` (any file there is replaced).
    pub fn create(path: &Path, target: [i32; 2], biome_names: Vec<String>) -> Result<Store, Error> {
        let mut w = BufWriter::new(File::create(path)?);
        w.write_all(MAGIC)?;
        for v in target {
            w.write_all(&v.to_le_bytes())?;
        }
        w.write_all(&(biome_names.len() as u32).to_le_bytes())?;
        for n in &biome_names {
            w.write_all(&(n.len() as u16).to_le_bytes())?;
            w.write_all(n.as_bytes())?;
        }
        w.flush()?;
        let end = w.into_inner().map_err(|e| e.into_error())?.stream_position()?;
        Ok(Store { path: path.to_path_buf(), index: HashMap::new(), target, biome_names, stale: 0, end, level: 10 })
    }

    /// The store at `path`: its header and where its chunks are. A record cut
    /// short at the end (a write that was interrupted) is left out.
    pub fn open(path: &Path) -> Result<Store, Error> {
        let mut file = File::open(path)?;
        // its size by seeking: Ndless has no fstat (File::metadata fails)
        let size = file.seek(SeekFrom::End(0))?;
        file.seek(SeekFrom::Start(0))?;
        let mut r = BufReader::with_capacity(4 << 10, file);
        let mut magic = [0u8; 8];
        r.read_exact(&mut magic)?;
        if &magic != MAGIC {
            return Err("not a chunk store".into());
        }
        let mut b4 = [0u8; 4];
        let mut i32_ = |r: &mut BufReader<File>| -> std::io::Result<i32> {
            r.read_exact(&mut b4)?;
            Ok(i32::from_le_bytes(b4))
        };
        let target = [i32_(&mut r)?, i32_(&mut r)?];
        let n = i32_(&mut r)? as u32;
        let mut biome_names = Vec::with_capacity(n as usize);
        for _ in 0..n {
            let mut l = [0u8; 2];
            r.read_exact(&mut l)?;
            let mut name = vec![0u8; u16::from_le_bytes(l) as usize];
            r.read_exact(&mut name)?;
            biome_names.push(String::from_utf8(name).map_err(|_| "bad biome name")?);
        }
        let mut at = r.stream_position()?;
        let (mut index, mut stale) = (HashMap::new(), 0u64);
        let mut head = [0u8; 13];
        while at + 13 <= size {
            r.read_exact(&mut head)?;
            let x = i32::from_le_bytes(head[0..4].try_into().unwrap());
            let z = i32::from_le_bytes(head[4..8].try_into().unwrap());
            let flags = head[8];
            let len = u32::from_le_bytes(head[9..13].try_into().unwrap());
            if at + 13 + u64::from(len) > size {
                break;
            }
            if let Some(old) = index.insert((x, z), Entry { at: at + 13, len, flags }) {
                stale += 13 + u64::from(old.len);
            }
            r.seek_relative(i64::from(len))?;
            at += 13 + u64::from(len);
        }
        Ok(Store { path: path.to_path_buf(), index, target, biome_names, stale, end: at, level: 10 })
    }

    pub fn has(&self, x: i32, z: i32) -> bool {
        self.index.contains_key(&(x, z))
    }
    pub fn is_decorated(&self, x: i32, z: i32) -> bool {
        self.index.get(&(x, z)).is_some_and(|e| e.flags & DECORATED != 0)
    }
    pub fn len(&self) -> usize {
        self.index.len()
    }
    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    /// A chunk's `nspire_save` bytes.
    pub fn get(&self, x: i32, z: i32) -> Result<Option<Vec<u8>>, Error> {
        match self.get_bytes(x, z)? {
            Some(packed) => Ok(Some(unpack(&packed)?)),
            None => Ok(None),
        }
    }

    /// A record's bytes as `put_bytes` was given them.
    pub fn get_bytes(&self, x: i32, z: i32) -> Result<Option<Vec<u8>>, Error> {
        let Some(e) = self.index.get(&(x, z)) else { return Ok(None) };
        let mut f = File::open(&self.path)?;
        f.seek(SeekFrom::Start(e.at))?;
        if e.flags & RAWLEN != 0 {
            // one block of exactly its size, inflated into as it is read
            let mut n = [0u8; 4];
            f.read_exact(&mut n)?;
            let mut out = Vec::new();
            out.try_reserve_exact(u32::from_le_bytes(n) as usize).map_err(|_| "out of memory reading the world")?;
            out.resize(u32::from_le_bytes(n) as usize, 0);
            horizon_core::nspire_fs::Inflate::new(f.take(u64::from(e.len) - 4)).read_exact(&mut out)?;
            return Ok(Some(out));
        }
        let mut z = vec![0u8; e.len as usize];
        f.read_exact(&mut z)?;
        Ok(Some(miniz_oxide::inflate::decompress_to_vec_zlib(&z).map_err(|e| format!("chunk record: {e:?}"))?))
    }

    /// A record's bytes as a stream, inflated as they are read (a piece at a
    /// time: no block the size of the record).
    pub fn reader(&self, x: i32, z: i32) -> Result<Option<Box<dyn Read>>, Error> {
        let Some(e) = self.index.get(&(x, z)) else { return Ok(None) };
        let mut f = File::open(&self.path)?;
        f.seek(SeekFrom::Start(e.at))?;
        if e.flags & STORED != 0 {
            return Ok(Some(Box::new(std::io::BufReader::with_capacity(2048, f.take(u64::from(e.len))))));
        }
        if e.flags & RAWLEN == 0 {
            // an older record: zlib from its first byte
            return Ok(Some(Box::new(horizon_core::nspire_fs::Inflate::new(f.take(u64::from(e.len))))));
        }
        f.seek(SeekFrom::Current(4))?;
        Ok(Some(Box::new(horizon_core::nspire_fs::Inflate::new(f.take(u64::from(e.len) - 4)))))
    }

    /// Stores the bytes `fill` hands over (in as many pieces as it likes) as
    /// the record of `x z`: compressed as they come, straight into the file.
    pub fn put_with(&mut self, x: i32, z: i32, flags: u8, fill: impl FnOnce(&mut dyn FnMut(&[u8])) -> Result<(), Error>) -> Result<(), Error> {
        use miniz_oxide::deflate::core::{CompressorOxide, TDEFLFlush, TDEFLStatus, compress_to_output, create_comp_flags_from_zip_params};
        let mut guard = COMPRESSOR.lock().map_err(|_| "compressor")?;
        let level = self.level;
        let comp = guard.get_or_insert_with(|| Box::new(CompressorOxide::new(create_comp_flags_from_zip_params(i32::from(level), 15, 0))));
        // each store its own level, the same compressor
        comp.set_format_and_level(miniz_oxide::DataFormat::Zlib, level);
        comp.reset();
        let mut f = std::io::BufWriter::with_capacity(8 << 10, rw(&self.path)?);
        f.seek(SeekFrom::Start(self.end))?;
        // the header and the raw length, filled in once known
        f.write_all(&[0u8; 17])?;
        let (mut raw, mut packed, mut failed): (u64, u64, Option<std::io::Error>) = (0, 0, None);
        {
            let mut out = |chunk: &[u8]| {
                if failed.is_none() {
                    match f.write_all(chunk) {
                        Ok(()) => packed += chunk.len() as u64,
                        Err(e) => failed = Some(e),
                    }
                }
                failed.is_none()
            };
            let mut feed = |piece: &[u8]| {
                raw += piece.len() as u64;
                let mut at = 0;
                while at < piece.len() {
                    let (status, used) = compress_to_output(comp, &piece[at..], TDEFLFlush::None, &mut out);
                    at += used;
                    if status != TDEFLStatus::Okay {
                        break;
                    }
                }
            };
            fill(&mut feed)?;
            compress_to_output(comp, &[], TDEFLFlush::Finish, &mut out);
        }
        if let Some(e) = failed {
            return Err(e.into());
        }
        let len = packed as u32 + 4;
        f.seek(SeekFrom::Start(self.end))?;
        let mut head = Vec::with_capacity(17);
        head.extend(x.to_le_bytes());
        head.extend(z.to_le_bytes());
        head.push(flags | RAWLEN);
        head.extend(len.to_le_bytes());
        head.extend((raw as u32).to_le_bytes());
        f.write_all(&head)?;
        f.flush()?;
        if let Some(old) = self.index.insert((x, z), Entry { at: self.end + 13, len, flags: flags | RAWLEN }) {
            self.stale += 13 + u64::from(old.len);
        }
        self.end += 13 + u64::from(len);
        Ok(())
    }

    /// Stores the bytes `fill` hands over as they are (`STORED`), replacing
    /// any earlier record of `x z`.
    pub fn put_stored(&mut self, x: i32, z: i32, fill: impl FnOnce(&mut dyn FnMut(&[u8])) -> Result<(), Error>) -> Result<(), Error> {
        let mut f = std::io::BufWriter::with_capacity(4 << 10, rw(&self.path)?);
        f.seek(SeekFrom::Start(self.end))?;
        f.write_all(&[0u8; 13])?;
        let (mut len, mut failed): (u64, Option<std::io::Error>) = (0, None);
        {
            let mut feed = |piece: &[u8]| {
                if failed.is_none() {
                    match f.write_all(piece) {
                        Ok(()) => len += piece.len() as u64,
                        Err(e) => failed = Some(e),
                    }
                }
            };
            fill(&mut feed)?;
        }
        if let Some(e) = failed {
            return Err(e.into());
        }
        f.seek(SeekFrom::Start(self.end))?;
        let mut head = Vec::with_capacity(13);
        head.extend(x.to_le_bytes());
        head.extend(z.to_le_bytes());
        head.push(STORED);
        head.extend((len as u32).to_le_bytes());
        f.write_all(&head)?;
        f.flush()?;
        if let Some(old) = self.index.insert((x, z), Entry { at: self.end + 13, len: len as u32, flags: STORED }) {
            self.stale += 13 + u64::from(old.len);
        }
        self.end += 13 + len;
        Ok(())
    }

    /// Stores a chunk's `nspire_save` bytes, replacing any earlier record of it.
    pub fn put(&mut self, x: i32, z: i32, raw: &[u8]) -> Result<(), Error> {
        let flags = if decorated(raw) { DECORATED } else { 0 };
        self.put_bytes(x, z, flags, &pack(raw)?)
    }

    /// Stores a packed chunk (`Packer`), replacing any earlier record of it.
    pub fn put_packed(&mut self, x: i32, z: i32, packed: &[u8]) -> Result<(), Error> {
        self.put_bytes(x, z, packed_flags(packed), packed)
    }

    /// Stores `bytes` as the record of `x z`, replacing any earlier one.
    pub fn put_bytes(&mut self, x: i32, z: i32, flags: u8, bytes: &[u8]) -> Result<(), Error> {
        self.put_with(x, z, flags, |w| {
            w(bytes);
            Ok(())
        })
    }
    #[allow(dead_code)]
    fn put_bytes_whole(&mut self, x: i32, z: i32, flags: u8, bytes: &[u8]) -> Result<(), Error> {
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(bytes, self.level);
        let mut f = rw(&self.path)?;
        f.seek(SeekFrom::Start(self.end))?;
        let mut rec = Vec::with_capacity(13 + packed.len());
        rec.extend(x.to_le_bytes());
        rec.extend(z.to_le_bytes());
        rec.push(flags);
        rec.extend((packed.len() as u32).to_le_bytes());
        rec.extend(&packed);
        f.write_all(&rec)?;
        f.flush()?;
        if let Some(old) = self.index.insert((x, z), Entry { at: self.end + 13, len: packed.len() as u32, flags }) {
            self.stale += 13 + u64::from(old.len);
        }
        self.end += rec.len() as u64;
        Ok(())
    }

    /// Writes the store anew without its replaced records, when they are
    /// more than half of it.
    pub fn compact(&mut self) -> Result<(), Error> {
        if self.stale * 2 < self.end || self.stale < 64 << 10 {
            return Ok(());
        }
        self.compact_all()
    }

    /// Writes the store anew without its replaced records, if it has any.
    pub fn compact_all(&mut self) -> Result<(), Error> {
        if self.stale == 0 {
            return Ok(());
        }
        let tmp = self.path.with_extension("new.tns");
        let mut fresh = Store::create(&tmp, self.target, self.biome_names.clone())?;
        let mut keys: Vec<(i32, i32)> = self.index.keys().copied().collect();
        keys.sort_by_key(|&(x, z)| (z, x));
        {
            let mut src = File::open(&self.path)?;
            let mut w = rw(&tmp)?;
            w.seek(SeekFrom::Start(fresh.end))?;
            for (x, z) in keys {
                let e = self.index[&(x, z)];
                src.seek(SeekFrom::Start(e.at))?;
                let mut packed = vec![0u8; e.len as usize];
                src.read_exact(&mut packed)?;
                let mut rec = Vec::with_capacity(13 + packed.len());
                rec.extend(x.to_le_bytes());
                rec.extend(z.to_le_bytes());
                rec.push(e.flags);
                rec.extend(e.len.to_le_bytes());
                rec.extend(&packed);
                w.write_all(&rec)?;
                fresh.index.insert((x, z), Entry { at: fresh.end + 13, len: e.len, flags: e.flags });
                fresh.end += rec.len() as u64;
            }
            w.flush()?;
        }
        replace(&tmp, &self.path)?;
        fresh.path = self.path.clone();
        *self = fresh;
        Ok(())
    }
}

/// Chunks kept on flash while a generator holds the memory zlib would want
/// (miniz's compressor takes ~350 KB): packed (`Packer`), then run-length
/// coded, a quarter of the raw size. Records only grow the file; the latest
/// of a chunk counts.
pub struct Scratch {
    file: File,
    index: HashMap<(i32, i32), (u64, u32)>,
    end: u64,
}
impl Scratch {
    pub fn create(path: &Path) -> Result<Self, Error> {
        drop(File::create(path)?);
        Ok(Self { file: rw(path)?, index: HashMap::new(), end: 0 })
    }
    pub fn has(&self, x: i32, z: i32) -> bool {
        self.index.contains_key(&(x, z))
    }
    /// Keeps a packed chunk (`Packer`).
    pub fn put_packed(&mut self, x: i32, z: i32, packed: &[u8]) -> Result<(), Error> {
        let rec = runs(packed);
        self.file.seek(SeekFrom::Start(self.end))?;
        self.file.write_all(&rec)?;
        self.index.insert((x, z), (self.end, rec.len() as u32));
        self.end += rec.len() as u64;
        Ok(())
    }
    /// A packed chunk as kept (`Unpacker` reads it as `nspire_save` bytes).
    pub fn get_packed(&mut self, x: i32, z: i32) -> Result<Option<Vec<u8>>, Error> {
        let Some(&(at, len)) = self.index.get(&(x, z)) else { return Ok(None) };
        self.file.flush()?;
        self.file.seek(SeekFrom::Start(at))?;
        let mut rec = vec![0u8; len as usize];
        self.file.read_exact(&mut rec)?;
        Ok(Some(unruns(&rec)?))
    }
    /// Every chunk into `store` (zlib'd there), in the order they were
    /// written last.
    pub fn commit(mut self, store: &mut Store, log: &mut dyn FnMut()) -> Result<(), Error> {
        let mut order: Vec<((i32, i32), u64)> = self.index.iter().map(|(&p, &(at, _))| (p, at)).collect();
        order.sort_by_key(|&(_, at)| at);
        for ((x, z), _) in order {
            let packed = self.get_packed(x, z)?.unwrap();
            store.put_packed(x, z, &packed)?;
            log();
        }
        Ok(())
    }
}

/// PackBits: a control byte n, then n+1 bytes as they are (n < 128) or one
/// byte repeated 257-n times (n > 128).
fn runs(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len() / 3 + 16);
    out.extend((b.len() as u32).to_le_bytes());
    let mut i = 0;
    while i < b.len() {
        let mut r = 1;
        while i + r < b.len() && r < 128 && b[i + r] == b[i] {
            r += 1;
        }
        if r >= 3 {
            out.push((257 - r) as u8);
            out.push(b[i]);
            i += r;
            continue;
        }
        // literals up to the next run of three
        let start = i;
        while i < b.len() && i - start < 128 {
            if i + 2 < b.len() && b[i] == b[i + 1] && b[i] == b[i + 2] {
                break;
            }
            i += 1;
        }
        out.push((i - start - 1) as u8);
        out.extend(&b[start..i]);
    }
    out
}
fn unruns(b: &[u8]) -> Result<Vec<u8>, Error> {
    let short = || -> Error { "short scratch record".into() };
    let n = u32::from_le_bytes(b.get(..4).ok_or_else(short)?.try_into().unwrap()) as usize;
    let mut out = Vec::with_capacity(n);
    let mut i = 4;
    while out.len() < n {
        let c = *b.get(i).ok_or_else(short)? as usize;
        i += 1;
        if c < 128 {
            out.extend(b.get(i..i + c + 1).ok_or_else(short)?);
            i += c + 1;
        } else {
            let v = *b.get(i).ok_or_else(short)?;
            i += 1;
            out.extend(std::iter::repeat_n(v, 257 - c));
        }
    }
    Ok(out)
}

/// `nspire_save` bytes packed for the store (`pack`'s layout) as they are
/// written, a section (8 KB) at a time: no block the size of the whole
/// chunk (~200 KB), which a heap a generator fragmented may not have.
pub struct Packer {
    pending: Vec<u8>,
    phase: Phase,
    head: Vec<u8>,
    sections: usize,
    section: usize,
    body: Vec<u8>,
    biomes: Vec<u8>,
    maps: u8,
    map: usize,
    stage: u8,
    index: HashMap<u16, u16>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Head,
    Section,
    Biomes,
    MapLen,
    MapData(usize),
    Stage,
    Done,
}
impl Default for Packer {
    fn default() -> Self {
        Self::new()
    }
}
impl Packer {
    pub fn new() -> Self {
        Self {
            pending: Vec::new(),
            phase: Phase::Head,
            head: Vec::new(),
            sections: 0,
            section: 0,
            body: Vec::with_capacity(16 << 10),
            biomes: Vec::new(),
            maps: 0,
            map: 0,
            stage: 0,
            index: HashMap::new(),
        }
    }
    fn need(&self) -> usize {
        match self.phase {
            Phase::Head => 16,
            Phase::Section => 8192,
            Phase::Biomes => self.sections * 128,
            Phase::MapLen => 2,
            Phase::MapData(n) => n * 8,
            Phase::Stage => 1,
            Phase::Done => 0,
        }
    }
    fn after_maps(&mut self) {
        self.map += 1;
        self.phase = if self.map == 6 { Phase::Stage } else { Phase::MapLen };
    }
    fn take(&mut self, b: &[u8]) {
        match self.phase {
            Phase::Head => {
                self.head = b.to_vec();
                let height = i32::from_le_bytes(b[12..16].try_into().unwrap());
                self.sections = (height / 16).max(0) as usize;
                self.phase = if self.sections == 0 { Phase::Biomes } else { Phase::Section };
            }
            Phase::Section => {
                let ids: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                let mut palette = ids.clone();
                palette.sort_unstable();
                palette.dedup();
                self.body.extend((palette.len() as u16).to_le_bytes());
                palette.iter().for_each(|v| self.body.extend(v.to_le_bytes()));
                if palette.len() > 1 {
                    self.index.clear();
                    self.index.extend(palette.iter().enumerate().map(|(i, &v)| (v, i as u16)));
                    for v in &ids {
                        let i = self.index[v];
                        if palette.len() <= 256 {
                            self.body.push(i as u8);
                        } else {
                            self.body.extend(i.to_le_bytes());
                        }
                    }
                }
                self.section += 1;
                if self.section == self.sections {
                    self.phase = Phase::Biomes;
                }
            }
            Phase::Biomes => {
                self.biomes = b.to_vec();
                self.phase = Phase::MapLen;
            }
            Phase::MapLen => {
                let n = u16::from_le_bytes([b[0], b[1]]);
                if n != u16::MAX {
                    self.maps |= 1 << self.map;
                }
                if n != u16::MAX && n != 0xFFFE && n > 0 {
                    self.phase = Phase::MapData(usize::from(n));
                } else {
                    self.after_maps();
                }
            }
            Phase::MapData(_) => self.after_maps(),
            Phase::Stage => {
                self.stage = b[0];
                self.phase = Phase::Done;
            }
            Phase::Done => {}
        }
    }
    /// The packed chunk, once all of it was written.
    pub fn finish(self) -> Result<Vec<u8>, Error> {
        if self.phase != Phase::Done || !self.pending.is_empty() {
            return Err("short chunk record".into());
        }
        let mut out = Vec::with_capacity(18 + self.body.len() + self.biomes.len());
        out.extend(&self.head);
        out.push(self.stage);
        out.push(self.maps);
        out.extend(&self.body);
        out.extend(&self.biomes);
        Ok(out)
    }
}
impl Write for Packer {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.pending.extend_from_slice(b);
        let pending = std::mem::take(&mut self.pending);
        let mut used = 0;
        loop {
            let need = self.need();
            if need == 0 || pending.len() - used < need {
                break;
            }
            self.take(&pending[used..used + need]);
            used += need;
        }
        self.pending = pending;
        self.pending.drain(..used);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Section `s` of a packed chunk from `at`: its palette into `palette`, its
/// 4096 states (y z x) into `ids`. Where the next one starts.
/// A packed chunk's sections read one at a time (`packed_sections` in steps).
pub struct SectionCursor {
    at: usize,
    pub sections: usize,
    pub next: usize,
    pub palette: Vec<u16>,
    pub ids: Box<[u16; 4096]>,
}
impl SectionCursor {
    pub fn new(p: &[u8]) -> Result<Self, Error> {
        let height = i32::from_le_bytes(p.get(12..16).ok_or("short chunk record")?.try_into().unwrap());
        Ok(Self { at: 18, sections: (height / 16).max(0) as usize, next: 0, palette: Vec::new(), ids: Box::new([0; 4096]) })
    }
    /// The next section into `palette` and `ids`; false once all are read.
    pub fn advance(&mut self, p: &[u8]) -> Result<bool, Error> {
        if self.next >= self.sections {
            return Ok(false);
        }
        self.at = read_section(p, self.at, &mut self.palette, &mut self.ids)?;
        self.next += 1;
        Ok(true)
    }
    /// The biomes after the sections (once all are read).
    pub fn biomes<'a>(&self, p: &'a [u8]) -> Result<&'a [u8], Error> {
        p.get(self.at..self.at + self.sections * 128).ok_or_else(|| "short chunk record".into())
    }
}

fn read_section(p: &[u8], mut at: usize, palette: &mut Vec<u16>, ids: &mut [u16; 4096]) -> Result<usize, Error> {
    let short = || -> Error { "short chunk record".into() };
    let u16_ = |at: usize| p.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or_else(short);
    let n = usize::from(u16_(at)?);
    at += 2;
    palette.clear();
    for i in 0..n {
        palette.push(u16_(at + i * 2)?);
    }
    at += n * 2;
    let get = |i: usize| palette.get(i).copied().ok_or_else(|| -> Error { "bad palette index".into() });
    if n <= 1 {
        ids.fill(palette.first().copied().unwrap_or(0));
    } else if n <= 256 {
        let idx = p.get(at..at + 4096).ok_or_else(short)?;
        for (id, &i) in ids.iter_mut().zip(idx) {
            *id = get(usize::from(i))?;
        }
        at += 4096;
    } else {
        let idx = p.get(at..at + 8192).ok_or_else(short)?;
        for (id, i) in ids.iter_mut().zip(idx.chunks_exact(2)) {
            *id = get(usize::from(u16::from_le_bytes([i[0], i[1]])))?;
        }
        at += 8192;
    }
    Ok(at)
}

/// A packed chunk's sections in order, `f(index, palette, states)`; its
/// biome cells (u16 each, 64 a section) come back.
pub fn packed_sections<'a>(p: &'a [u8], mut f: impl FnMut(usize, &[u16], &[u16; 4096])) -> Result<&'a [u8], Error> {
    let height = i32::from_le_bytes(p.get(12..16).ok_or("short chunk record")?.try_into().unwrap());
    let sections = (height / 16).max(0) as usize;
    let mut at = 18;
    let (mut palette, mut ids) = (Vec::new(), Box::new([0u16; 4096]));
    for s in 0..sections {
        at = read_section(p, at, &mut palette, &mut ids)?;
        f(s, &palette, &ids);
    }
    p.get(at..at + sections * 128).ok_or_else(|| "short chunk record".into())
}

/// A packed chunk read back as `nspire_save` bytes, a section at a time.
pub struct Unpacker<'a> {
    p: &'a [u8],
    at: usize,
    sections: usize,
    /// the next part: 0 the head, 1..=sections those, then biomes, then the end
    part: usize,
    buf: Vec<u8>,
    pos: usize,
    palette: Vec<u16>,
    ids: Box<[u16; 4096]>,
}
impl<'a> Unpacker<'a> {
    pub fn new(p: &'a [u8]) -> Result<Self, Error> {
        let height = i32::from_le_bytes(p.get(12..16).ok_or("short chunk record")?.try_into().unwrap());
        p.get(17).ok_or("short chunk record")?;
        Ok(Self { p, at: 18, sections: (height / 16).max(0) as usize, part: 0, buf: Vec::with_capacity(8192), pos: 0, palette: Vec::new(), ids: Box::new([0; 4096]) })
    }
    fn refill(&mut self) -> Result<bool, Error> {
        self.buf.clear();
        self.pos = 0;
        let n = self.sections;
        match self.part {
            0 => self.buf.extend(&self.p[..16]),
            s if s <= n => {
                self.at = read_section(self.p, self.at, &mut self.palette, &mut self.ids)?;
                self.ids.iter().for_each(|id| self.buf.extend(id.to_le_bytes()));
            }
            s if s == n + 1 => self.buf.extend(self.p.get(self.at..self.at + n * 128).ok_or("short chunk record")?),
            s if s == n + 2 => {
                // each heightmap the chunk had marked 0xFFFE (made again from the blocks)
                let maps = self.p[17];
                for k in 0..6 {
                    self.buf.extend(if maps & (1 << k) != 0 { 0xFFFEu16 } else { u16::MAX }.to_le_bytes());
                }
                self.buf.push(self.p[16]);
            }
            _ => return Ok(false),
        }
        self.part += 1;
        Ok(true)
    }
}
impl Read for Unpacker<'_> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.pos == self.buf.len() && !self.refill().map_err(|e| std::io::Error::other(e.to_string()))? {
            return Ok(0);
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

/// `nspire_save` bytes packed for the store: i32 x z min_y height, u8
/// stage, u8 the heightmaps it had (a bit per `HeightmapType::ALL`), per
/// section u16 palette length P and P u16 states, then (P > 1) 4096 indices
/// (u8, or u16 past 256), then the biome cells as they were.
fn pack(raw: &[u8]) -> Result<Vec<u8>, Error> {
    let mut w = Packer::new();
    w.write_all(raw)?;
    w.finish()
}

/// `pack` undone: `nspire_save` bytes, each heightmap the chunk had marked
/// 0xFFFE (made again from the blocks by `ProtoChunk::nspire_load`).
fn unpack(p: &[u8]) -> Result<Vec<u8>, Error> {
    let mut raw = Vec::new();
    Unpacker::new(p)?.read_to_end(&mut raw)?;
    Ok(raw)
}

/// The parts of a `nspire_save` record the renderer needs: per section its
/// 4096 block states (y, z, x order) and 64 biome ids (the generator's).
pub struct Decoded<'a> {
    pub x: i32,
    pub z: i32,
    pub sections: usize,
    raw: &'a [u8],
}
impl<'a> Decoded<'a> {
    pub fn parse(raw: &'a [u8]) -> Result<Self, Error> {
        let i32_ = |o: usize| raw.get(o..o + 4).map(|b| i32::from_le_bytes(b.try_into().unwrap())).ok_or("short chunk record");
        let (x, z, height) = (i32_(0)?, i32_(4)?, i32_(12)?);
        let sections = (height / 16) as usize;
        if raw.len() < 16 + sections * 8192 + sections * 128 {
            return Err("short chunk record".into());
        }
        Ok(Decoded { x, z, sections, raw })
    }
    /// Section `s`'s block states (u16 each).
    pub fn blocks(&self, s: usize) -> &'a [u8] {
        &self.raw[16 + s * 8192..16 + (s + 1) * 8192]
    }
    /// Section `s`'s 64 biome cells (u16 each).
    pub fn biomes(&self, s: usize) -> &'a [u8] {
        let at = 16 + self.sections * 8192 + s * 128;
        &self.raw[at..at + 128]
    }
}
