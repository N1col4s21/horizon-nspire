//! All of the port's data in one file, so it can be copied to the calculator
//! in one go (88 files in nested folders are no way to install a game):
//! "HZDATA01", u32 file count, then per file a u16 path length, the path
//! ('/'-separated, relative), a u32 size and the bytes. The calculator
//! unpacks it next to the program on first start.
use std::io::{Read, Write};
use std::path::Path;

const MAGIC: &[u8; 8] = b"HZDATA01";

/// Bundle every file under `dir` (PC side).
pub fn make(dir: &Path, out: &Path) -> std::io::Result<(usize, u64)> {
    let mut files = Vec::new();
    fn walk(base: &Path, d: &Path, files: &mut Vec<String>) -> std::io::Result<()> {
        for e in std::fs::read_dir(d)? {
            let p = e?.path();
            if p.is_dir() {
                walk(base, &p, files)?;
            } else {
                files.push(p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
        Ok(())
    }
    walk(dir, dir, &mut files)?;
    files.sort();
    let mut w = std::io::BufWriter::new(std::fs::File::create(out)?);
    w.write_all(MAGIC)?;
    w.write_all(&(files.len() as u32).to_le_bytes())?;
    let mut total = 0u64;
    for f in &files {
        let bytes = std::fs::read(dir.join(f))?;
        w.write_all(&(f.len() as u16).to_le_bytes())?;
        w.write_all(f.as_bytes())?;
        w.write_all(&(bytes.len() as u32).to_le_bytes())?;
        w.write_all(&bytes)?;
        total += bytes.len() as u64;
    }
    w.flush()?;
    Ok((files.len(), total))
}

/// Unpack `bundle` into `dir` (calculator side); `progress(done, total)` in
/// bytes of the bundle.
pub fn unpack(bundle: &Path, dir: &Path, progress: &mut dyn FnMut(u64, u64)) -> std::io::Result<usize> {
    let bad = |m: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, m.to_string());
    // by path: Ndless has no fstat, so File::metadata fails there
    let total = std::fs::metadata(bundle).map(|m| m.len()).unwrap_or(1);
    let file = std::fs::File::open(bundle)?;
    let mut r = std::io::BufReader::with_capacity(32 << 10, file);
    let mut magic = [0u8; 8];
    r.read_exact(&mut magic)?;
    if &magic != MAGIC {
        return Err(bad("not a Horizon data file"));
    }
    let mut n4 = [0u8; 4];
    r.read_exact(&mut n4)?;
    let count = u32::from_le_bytes(n4) as usize;
    let mut done = 12u64;
    let mut buf = vec![0u8; 32 << 10];
    for _ in 0..count {
        let mut n2 = [0u8; 2];
        r.read_exact(&mut n2)?;
        let mut name = vec![0u8; u16::from_le_bytes(n2) as usize];
        r.read_exact(&mut name)?;
        let name = String::from_utf8(name).map_err(|_| bad("bad file name"))?;
        if name.split('/').any(|p| p == ".." || p.is_empty()) {
            return Err(bad("bad file name"));
        }
        r.read_exact(&mut n4)?;
        let mut left = u32::from_le_bytes(n4) as u64;
        let path = dir.join(&name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out = std::fs::File::create(&path)?;
        done += 6 + name.len() as u64 + left;
        while left > 0 {
            let n = (left as usize).min(buf.len());
            r.read_exact(&mut buf[..n])?;
            out.write_all(&buf[..n])?;
            left -= n as u64;
        }
        progress(done, total);
    }
    Ok(count)
}
