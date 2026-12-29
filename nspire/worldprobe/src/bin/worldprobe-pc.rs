//! The same probe on the PC: worldprobe-pc <resources dir> [chunks]
use std::time::Instant;
use worldprobe::probe;

#[global_allocator]
static ALLOC: probe::Counting<std::alloc::System> = probe::Counting(std::alloc::System);

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = args.next().expect("usage: worldprobe-pc <resources dir> [chunks] | --noise N");
    if dir == "--pack" || dir == "--pack-tns" {
        let (src, dst) = (args.next().expect("src"), args.next().expect("dst"));
        let bytes = worldprobe::pack::pack(src.as_ref(), dst.as_ref(), dir == "--pack-tns").unwrap();
        println!("packed {:.1} MB into {dst}", bytes as f64 / 1e6);
        return;
    }
    if dir == "--noise" {
        let n: u32 = args.next().map_or(200_000, |c| c.parse().unwrap());
        let t = Instant::now();
        let sum = probe::noise_bench(n);
        let s = t.elapsed().as_secs_f64();
        println!("{n} perlin get3: {s:.4}s = {:.3} us/sample (checksum {sum:.6})", s * 1e6 / n as f64);
        return;
    }
    let chunks = args.next().map_or(4, |c| c.parse().unwrap());
    horizon_world::nspire::set_trace(|label| {
        let (cur, peak) = probe::heap();
        println!("    {label}: heap {cur:.1} MiB (peak {peak:.1})");
    });
    let start = Instant::now();
    let clock = move || start.elapsed().as_secs_f64();
    if let Err(e) = probe::run(std::path::Path::new(&dir), 0, chunks, &clock, &mut |l| println!("{l}")) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
