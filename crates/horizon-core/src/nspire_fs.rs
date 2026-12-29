//! horizon-nspire: data files that may be stored zlib-compressed. The
//! calculator's flash holds the big resources (facts.json, the packs) as
//! `name.z`; they are inflated while they are read, a few KB at a time, so
//! reading one costs no more memory than reading it plain. A plain file
//! wins when both exist.
use miniz_oxide::inflate::stream::{InflateState, inflate};
use miniz_oxide::{DataFormat, MZError, MZFlush, MZStatus};
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

/// `path` with ".z" appended: where its compressed form is kept.
pub fn compressed(path: &Path) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(".z");
    p.into()
}

/// The file at `path`, or its compressed form inflated as it is read.
pub fn open(path: &Path) -> io::Result<Box<dyn Read + Send>> {
    if !path.exists() {
        let z = compressed(path);
        if z.exists() {
            return Ok(Box::new(Inflate::new(File::open(z)?)));
        }
    }
    Ok(Box::new(File::open(path)?))
}

pub fn exists(path: &Path) -> bool {
    path.exists() || compressed(path).exists()
}

/// The size `path` reads as: a plain file's by seeking (Ndless has no
/// fstat), a compressed one's by inflating it once into a small buffer.
fn read_size(path: &Path) -> io::Result<u64> {
    use std::io::{Seek, SeekFrom};
    if !path.exists() {
        let z = compressed(path);
        if z.exists() {
            let mut r = Inflate::new(File::open(z)?);
            let mut buf = vec![0u8; 16 << 10];
            let mut n = 0u64;
            loop {
                match r.read(&mut buf)? {
                    0 => return Ok(n),
                    k => n += k as u64,
                }
            }
        }
    }
    File::open(path)?.seek(SeekFrom::End(0))
}

/// The whole file in one block of exactly its size. Growing a buffer while
/// reading (`read_to_end` without a size) needs a block twice the file's
/// and the old one besides: past a megabyte, more than a calculator heap
/// fragmented by a game has in one piece.
pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    let size = read_size(path)? as usize;
    let mut out = Vec::new();
    out.try_reserve_exact(size).map_err(|_| io::Error::new(io::ErrorKind::OutOfMemory, "out of memory"))?;
    open(path)?.read_to_end(&mut out)?;
    Ok(out)
}

pub fn read_to_string(path: &Path) -> io::Result<String> {
    String::from_utf8(read(path)?).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "not UTF-8"))
}

/// A zlib stream, inflated as it is read.
pub struct Inflate<R> {
    src: R,
    work: Option<Work>,
    pos: usize,
    len: usize,
    done: bool,
}

/// An inflater's state (~43 KB, its 32 KB window in it) and its input buffer.
/// The last one let go is kept for the next stream: the calculator reads
/// records all through play, and a fresh 43 KB block each time is what a
/// nearly full, fragmented heap fails to give.
struct Work {
    state: Box<InflateState>,
    buf: Box<[u8]>,
}
static SPARE: std::sync::Mutex<Option<Work>> = std::sync::Mutex::new(None);

impl<R: Read> Inflate<R> {
    pub fn new(src: R) -> Self {
        let work = match SPARE.lock().ok().and_then(|mut s| s.take()) {
            Some(mut w) => {
                w.state.reset(DataFormat::Zlib);
                w
            }
            None => Work { state: InflateState::new_boxed(DataFormat::Zlib), buf: vec![0; 16 << 10].into_boxed_slice() },
        };
        Self { src, work: Some(work), pos: 0, len: 0, done: false }
    }
}

impl<R> Drop for Inflate<R> {
    fn drop(&mut self) {
        if let (Some(w), Ok(mut spare)) = (self.work.take(), SPARE.lock()) {
            if spare.is_none() {
                *spare = Some(w);
            }
        }
    }
}

impl<R: Read> Read for Inflate<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() || self.done {
            return Ok(0);
        }
        let w = self.work.as_mut().expect("inflater state");
        loop {
            if self.pos == self.len {
                self.len = self.src.read(&mut w.buf)?;
                self.pos = 0;
            }
            let input_ended = self.len == 0;
            let r = inflate(&mut w.state, &w.buf[self.pos..self.len], out, MZFlush::None);
            self.pos += r.bytes_consumed;
            match r.status {
                Ok(MZStatus::StreamEnd) => {
                    self.done = true;
                    return Ok(r.bytes_written);
                }
                Ok(_) | Err(MZError::Buf) => {
                    if r.bytes_written > 0 {
                        return Ok(r.bytes_written);
                    }
                    if input_ended {
                        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "compressed file ends early"));
                    }
                }
                Err(e) => return Err(io::Error::new(io::ErrorKind::InvalidData, format!("bad compressed file: {e:?}"))),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inflates_in_small_reads() {
        let data: Vec<u8> = (0..200_000u32).flat_map(|i| (i % 251).to_le_bytes()).collect();
        let z = miniz_oxide::deflate::compress_to_vec_zlib(&data, 6);
        let mut r = Inflate::new(&z[..]);
        let mut out = Vec::new();
        let mut chunk = [0u8; 7];
        loop {
            let n = r.read(&mut chunk).unwrap();
            if n == 0 {
                break;
            }
            out.extend_from_slice(&chunk[..n]);
        }
        assert_eq!(out, data);
    }
}
