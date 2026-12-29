//! horizon-nspire: a small binary codec for tables built on a PC and loaded
//! on a TI-Nspire, where parsing the JSON and NBT they come from would take
//! minutes and several times the calculator's memory. Little-endian, no
//! padding, lengths as u32. Each type writes and reads itself next to its own
//! (often private) fields, so what it shares (interned strings, pooled faces)
//! stays shared after loading.
use std::fmt;

#[derive(Debug)]
pub struct PackError(pub String);
impl fmt::Display for PackError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "pack: {}", self.0)
    }
}
impl std::error::Error for PackError {}
pub type Result<T> = std::result::Result<T, PackError>;

#[derive(Default)]
pub struct Writer {
    pub bytes: Vec<u8>,
}
impl Writer {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn u8(&mut self, v: u8) {
        self.bytes.push(v);
    }
    pub fn bool(&mut self, v: bool) {
        self.u8(v as u8);
    }
    pub fn u16(&mut self, v: u16) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }
    pub fn u32(&mut self, v: u32) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }
    pub fn i32(&mut self, v: i32) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }
    pub fn u64(&mut self, v: u64) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }
    pub fn i64(&mut self, v: i64) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }
    /// Floats by their bits: they come back identical.
    pub fn f32(&mut self, v: f32) {
        self.u32(v.to_bits());
    }
    pub fn f64(&mut self, v: f64) {
        self.u64(v.to_bits());
    }
    pub fn len(&mut self, n: usize) {
        self.u32(u32::try_from(n).expect("pack length over u32"));
    }
    pub fn str(&mut self, s: &str) {
        self.len(s.len());
        self.bytes.extend_from_slice(s.as_bytes());
    }
    pub fn raw(&mut self, b: &[u8]) {
        self.len(b.len());
        self.bytes.extend_from_slice(b);
    }
    pub fn opt<T>(&mut self, v: Option<T>, f: impl FnOnce(&mut Self, T)) {
        match v {
            None => self.u8(0),
            Some(v) => {
                self.u8(1);
                f(self, v);
            }
        }
    }
    pub fn seq<T>(&mut self, items: &[T], mut f: impl FnMut(&mut Self, &T)) {
        self.len(items.len());
        for item in items {
            f(self, item);
        }
    }
    /// A section header: readers check it, so a mismatched table fails loudly.
    pub fn tag(&mut self, name: &str) {
        self.str(name);
    }
}

/// Reads a pack as it streams (a file through a small buffer), so a pack
/// never needs to fit in memory next to what is built from it.
pub struct Reader<'a> {
    src: std::io::BufReader<Box<dyn std::io::Read + 'a>>,
    pos: u64,
}
impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self::from_read(bytes)
    }
    pub fn from_read(src: impl std::io::Read + 'a) -> Self {
        Self {
            src: std::io::BufReader::with_capacity(16 << 10, Box::new(src)),
            pos: 0,
        }
    }
    pub fn at_end(&mut self) -> bool {
        use std::io::BufRead;
        self.src.fill_buf().map_or(true, |b| b.is_empty())
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        use std::io::Read;
        let mut out = [0u8; N];
        self.src
            .read_exact(&mut out)
            .map_err(|e| PackError(format!("at byte {}: {e}", self.pos)))?;
        self.pos += N as u64;
        Ok(out)
    }
    fn take(&mut self, n: usize) -> Result<Vec<u8>> {
        use std::io::Read;
        let mut out = vec![0u8; n];
        self.src
            .read_exact(&mut out)
            .map_err(|e| PackError(format!("at byte {}: {e}", self.pos)))?;
        self.pos += n as u64;
        Ok(out)
    }
    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }
    pub fn bool(&mut self) -> Result<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            b => Err(PackError(format!("bad bool {b}"))),
        }
    }
    pub fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.array()?))
    }
    pub fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    pub fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.array()?))
    }
    pub fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.array()?))
    }
    pub fn i64(&mut self) -> Result<i64> {
        Ok(i64::from_le_bytes(self.array()?))
    }
    pub fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.u32()?))
    }
    pub fn f64(&mut self) -> Result<f64> {
        Ok(f64::from_bits(self.u64()?))
    }
    pub fn len(&mut self) -> Result<usize> {
        Ok(self.u32()? as usize)
    }
    pub fn str(&mut self) -> Result<String> {
        let n = self.len()?;
        String::from_utf8(self.take(n)?).map_err(|e| PackError(e.to_string()))
    }
    pub fn raw(&mut self) -> Result<Vec<u8>> {
        let n = self.len()?;
        self.take(n)
    }
    pub fn opt<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<Option<T>> {
        match self.u8()? {
            0 => Ok(None),
            1 => f(self).map(Some),
            b => Err(PackError(format!("bad option tag {b}"))),
        }
    }
    pub fn seq<T>(&mut self, mut f: impl FnMut(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        let n = self.len()?;
        let mut out = Vec::with_capacity(n.min(1 << 20));
        for _ in 0..n {
            out.push(f(self)?);
        }
        Ok(out)
    }
    pub fn tag(&mut self, name: &str) -> Result<()> {
        let got = self.str()?;
        let got = got.as_str();
        if got == name {
            Ok(())
        } else {
            Err(PackError(format!("expected section {name}, found {got}")))
        }
    }
}

/// Strings read from a pack, one shared copy each.
#[derive(Default)]
pub struct Interner {
    seen: std::collections::HashMap<String, std::sync::Arc<str>>,
}
impl Interner {
    pub fn get(&mut self, s: &str) -> std::sync::Arc<str> {
        if let Some(a) = self.seen.get(s) {
            return a.clone();
        }
        let a: std::sync::Arc<str> = std::sync::Arc::from(s);
        self.seen.insert(s.to_owned(), a.clone());
        a
    }
}

impl crate::geometry::Direction {
    pub fn pack_index(self) -> u8 {
        self as u8
    }
    pub fn from_pack_index(i: u8) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|d| *d as u8 == i)
            .ok_or_else(|| PackError(format!("bad direction {i}")))
    }
}
