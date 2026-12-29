//! Rust side of the Ndless runtime (the C side is rt/ndless_rt.c):
//! an allocator that doesn't need memalign, and a panic hook that leaves the
//! message where the user can read it.
use std::alloc::{GlobalAlloc, Layout};
use std::ffi::{c_char, c_void};
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

extern "C" {
    fn malloc(size: usize) -> *mut c_void;
    fn free(p: *mut c_void);
    fn realloc(p: *mut c_void, size: usize) -> *mut c_void;
    fn hn_fatal(msg: *const c_char);
    fn hn_serial_write(s: *const u8, n: usize);
    fn hn_rtc_seconds() -> u32;
    fn hn_program_path() -> *const c_char;
    fn hn_ramboost_status() -> *const c_char;
    fn hn_ramboost_pools() -> *const c_char;
    fn hn_msgbox(title: *const c_char, msg: *const c_char);
    fn hn_time_calibrate();
    fn hn_time_set_hz(hz: u32);
}

/// The built-in RAM Boost (rt/ramboost.c): on or not, and what it lent.
pub fn ramboost_status() -> String {
    unsafe { std::ffi::CStr::from_ptr(hn_ramboost_status()) }
        .to_string_lossy()
        .into_owned()
}

/// The RAM Boost's donor pools and their cache bits (for the log).
pub fn ramboost_pools() -> String {
    unsafe { std::ffi::CStr::from_ptr(hn_ramboost_pools()) }
        .to_string_lossy()
        .into_owned()
}

/// The running .tns (e.g. "/documents/games/hzport.tns").
pub fn program_path() -> String {
    unsafe { std::ffi::CStr::from_ptr(hn_program_path()) }
        .to_string_lossy()
        .into_owned()
}

/// A dialog the user must close (the OS's own message box).
pub fn msgbox(title: &str, msg: &str) {
    let c = |s: &str| {
        let mut b: Vec<u8> = s.bytes().filter(|&b| b != 0).collect();
        b.push(0);
        b
    };
    let (t, m) = (c(title), c(msg));
    unsafe { hn_msgbox(t.as_ptr() as *const c_char, m.as_ptr() as *const c_char) }
}

/// Measure clock() against the RTC (~2-3 s) for precise `Instant`s.
pub fn calibrate_clock() {
    unsafe { hn_time_calibrate() }
}
/// Tests in an emulator: the clock's timer taken to run at `hz` (see ndless_rt.c).
pub fn clock_hz(hz: u32) {
    unsafe { hn_time_set_hz(hz) }
}

/// One line to the serial port (shown, time-stamped, by the Firebird harness).
pub fn serial_line(line: &str) {
    unsafe {
        hn_serial_write(line.as_ptr(), line.len());
        hn_serial_write(b"\n".as_ptr(), 1);
    }
}

/// The real-time clock: whole seconds, the only trustworthy clock on the calculator.
pub fn rtc_seconds() -> u32 {
    unsafe { hn_rtc_seconds() }
}

/// Ndless' malloc gives 8-byte alignment. Larger alignments are carved out of
/// a bigger block, with the block's own address kept just before the result.
/// Counts the bytes in use (as asked for, without malloc's overhead).
pub struct NdlessAlloc;

const MALLOC_ALIGN: usize = 8;

static IN_USE: AtomicUsize = AtomicUsize::new(0);
/// What the program is doing (`set_phase`), named in the log line of a big
/// or failed allocation.
static PHASE: AtomicUsize = AtomicUsize::new(0);
pub fn set_phase(phase: usize) {
    PHASE.store(phase, Relaxed);
}
/// Requests at least this big are logged on the serial port, with the phase.
const BIG: usize = 192 << 10;
/// "alloc <size> phase <p> in use <bytes>", without allocating.
fn note(what: &[u8], size: usize) {
    let mut buf = [0u8; 96];
    let mut n = 0;
    let mut put = |b: &[u8], n: &mut usize| {
        for &c in b {
            if *n < buf.len() {
                buf[*n] = c;
                *n += 1;
            }
        }
    };
    let num = |mut v: usize| {
        let mut d = [0u8; 20];
        let mut k = d.len();
        loop {
            k -= 1;
            d[k] = b'0' + (v % 10) as u8;
            v /= 10;
            if v == 0 {
                break;
            }
        }
        (d, k)
    };
    put(what, &mut n);
    let (d, k) = num(size);
    put(&d[k..], &mut n);
    put(b" phase ", &mut n);
    let (d, k) = num(PHASE.load(Relaxed));
    put(&d[k..], &mut n);
    put(b" in use ", &mut n);
    let (d, k) = num(IN_USE.load(Relaxed));
    put(&d[k..], &mut n);
    unsafe {
        hn_serial_write(buf.as_ptr(), n);
        hn_serial_write(b"\n".as_ptr(), 1);
    }
}
static PEAK: AtomicUsize = AtomicUsize::new(0);

/// Heap bytes in use now and at most since the last call, which starts a new peak.
pub fn heap_use() -> (usize, usize) {
    let now = IN_USE.load(Relaxed);
    (now, PEAK.swap(now, Relaxed))
}

fn count(add: usize, sub: usize) {
    let now = IN_USE.load(Relaxed) + add - sub;
    IN_USE.store(now, Relaxed);
    if now > PEAK.load(Relaxed) {
        PEAK.store(now, Relaxed);
    }
}

unsafe impl GlobalAlloc for NdlessAlloc {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = if l.align() <= MALLOC_ALIGN {
            malloc(l.size().max(1)) as *mut u8
        } else {
            let raw = malloc(l.size() + l.align() + 4) as usize;
            if raw == 0 {
                return std::ptr::null_mut();
            }
            let p = ((raw + 4 + l.align() - 1) & !(l.align() - 1)) as *mut u8;
            *(p as *mut usize).sub(1) = raw;
            p
        };
        if p.is_null() {
            note(b"alloc failed ", l.size());
        } else {
            if l.size() >= BIG {
                note(b"big alloc ", l.size());
            }
            count(l.size(), 0);
        }
        p
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        count(0, l.size());
        if l.align() <= MALLOC_ALIGN {
            free(p as *mut c_void)
        } else {
            free(*(p as *mut usize).sub(1) as *mut c_void)
        }
    }

    unsafe fn realloc(&self, p: *mut u8, l: Layout, new_size: usize) -> *mut u8 {
        if l.align() <= MALLOC_ALIGN {
            let n = realloc(p as *mut c_void, new_size.max(1)) as *mut u8;
            if n.is_null() {
                note(b"realloc failed ", new_size);
            } else {
                if new_size >= BIG {
                    note(b"big realloc ", new_size);
                }
                count(new_size, l.size());
            }
            return n;
        }
        let n = self.alloc(Layout::from_size_align_unchecked(new_size, l.align()));
        if !n.is_null() {
            std::ptr::copy_nonoverlapping(p, n, l.size().min(new_size));
            self.dealloc(p, l);
        }
        n
    }
}

pub const PANIC_LOG: &str = "/documents/hn_panic.tns";

/// Panics write their message to `PANIC_LOG` and show it in a dialog
/// (stderr goes nowhere on the calculator).
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let msg = format!("{info}");
        if let Ok(mut f) = std::fs::File::create(PANIC_LOG) {
            let _ = f.write_all(msg.as_bytes());
        }
        let mut c = msg.into_bytes();
        c.retain(|&b| b != 0);
        c.push(0);
        unsafe { hn_fatal(c.as_ptr() as *const c_char) };
    }));
}
