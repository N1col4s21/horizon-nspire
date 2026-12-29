//! Proof that Rust's std runs under Ndless: allocation, collections, f64 math,
//! files, time and scoped threads, reported to a log file on the calculator.
use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Write as _;

#[global_allocator]
static ALLOC: ndless_rt::NdlessAlloc = ndless_rt::NdlessAlloc;

extern "C" {
    fn hn_ns_per_tick() -> u64;
}

fn run(log: &mut String) {
    let v: Vec<u64> = (1..=1000).collect();
    let _ = writeln!(log, "vec sum = {}", v.iter().sum::<u64>());

    let mut m: HashMap<String, i32> = HashMap::new();
    for i in 0..100 {
        m.insert(format!("k{i}"), i * i);
    }
    let _ = writeln!(log, "hashmap k77 = {:?}", m.get("k77"));

    let x: f64 = 2.0;
    let _ = writeln!(log, "sqrt2 = {:.12} sin1 = {:.12} libm cbrt27 = {}", x.sqrt(), 1.0f64.sin(), libm::cbrt(27.0));

    let t0 = std::time::Instant::now();
    let mut acc = 0.0f64;
    for i in 0..200_000 {
        acc += (i as f64) * 1.000001;
    }
    let _ = writeln!(log, "200k f64 mul-adds = {acc:.3} in {:?}", t0.elapsed());

    let data = [1u32, 2, 3, 4, 5, 6, 7, 8];
    let (a, b) = data.split_at(4);
    let (sa, sb) = std::thread::scope(|s| {
        let ha = s.spawn(|| a.iter().sum::<u32>());
        let hb = s.spawn(|| b.iter().sum::<u32>());
        (ha.join().unwrap(), hb.join().unwrap())
    });
    let _ = writeln!(log, "scoped threads: {sa} + {sb}");

    let path = "/documents/rusthello_data.tns";
    match std::fs::write(path, b"written by std::fs") {
        Ok(()) => {
            let back = std::fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned());
            let _ = writeln!(log, "fs round trip: {back:?}");
        }
        Err(e) => {
            let _ = writeln!(log, "fs write failed: {e}");
        }
    }
    let _ = writeln!(log, "ok");
}

/// 6 MiB of initialized data: does a bigger program leave less heap?
#[cfg(feature = "pad6m")]
static PAD: [u8; 6 << 20] = [0x5A; 6 << 20];

#[no_mangle]
pub extern "C" fn rust_entry() -> i32 {
    ndless_rt::install_panic_hook();
    ndless_rt::calibrate_clock();
    let mut log = String::new();
    let _ = writeln!(log, "Rust std on Ndless");
    #[cfg(feature = "pad6m")]
    {
        let i = std::hint::black_box(12345usize);
        let _ = writeln!(log, "padded build (6 MiB data), byte {}", PAD[i]);
    }
    let _ = writeln!(log, "clock(): {} ns per tick (RTC-calibrated)", unsafe { hn_ns_per_tick() });
    // Largest single block the heap gives us, to the MiB.
    let (mut lo, mut hi) = (0usize, 64usize);
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let mut v: Vec<u8> = Vec::new();
        if v.try_reserve_exact(mid << 20).is_ok() { lo = mid } else { hi = mid - 1 }
    }
    let _ = writeln!(log, "largest heap block: {lo} MiB");
    // And the total across several blocks.
    let mut blocks: Vec<Vec<u8>> = Vec::new();
    loop {
        let mut v: Vec<u8> = Vec::new();
        if v.try_reserve_exact(1 << 20).is_err() || blocks.len() >= 256 { break }
        blocks.push(v);
    }
    let _ = writeln!(log, "total heap in 1 MiB blocks: {} MiB", blocks.len());
    drop(blocks);
    #[repr(align(64))]
    struct Aligned([u8; 64]);
    let a = Box::new(Aligned([1; 64]));
    let _ = writeln!(log, "align-64 box at {:p} aligned={}", &*a, (&*a as *const _ as usize) % 64 == 0);
    run(&mut log);
    if let Ok(mut f) = std::fs::File::create("/documents/rusthello_log.tns") {
        let _ = f.write_all(log.as_bytes());
    }
    0
}
