//! Horizon's world generator as a calculator program (see probe.rs).
#[cfg(not(target_os = "horizon"))]
pub mod pack;
pub mod probe;

#[cfg(target_os = "horizon")]
mod calc {
    use super::probe;
    use std::io::Write;

    #[global_allocator]
    static ALLOC: probe::Counting<ndless_rt::NdlessAlloc> = probe::Counting(ndless_rt::NdlessAlloc);

    const LOG: &str = "/documents/worldprobe_log.tns";

    #[unsafe(no_mangle)]
    pub extern "C" fn rust_entry() -> i32 {
        ndless_rt::install_panic_hook();
        horizon_world::nspire::set_trace(|label| {
            let (cur, peak) = probe::heap();
            ndless_rt::serial_line(&format!("    {label}: heap {cur:.1} MiB (peak {peak:.1})"));
        });
        let mut log = std::fs::File::create(LOG).ok();
        let mut step = |line: &str| {
            ndless_rt::serial_line(line);
            if let Some(f) = log.as_mut() {
                let _ = writeln!(f, "{line}");
                let _ = f.flush();
            }
        };
        // Timed by the harness: serial lines carry emulated time.
        const N: u32 = 200_000;
        step("noise start");
        let sum = probe::noise_bench(N);
        step(&format!("noise end: {N} perlin get3 (checksum {sum:.6})"));
        // The full chunk probe only when the data is on the calculator.
        if std::path::Path::new("/documents/hz/facts.json").exists() {
            let clock = || ndless_rt::rtc_seconds() as f64;
            match probe::run(std::path::Path::new("/documents/hz"), 0, 2, &clock, &mut step) {
                Ok(()) => step("done"),
                Err(e) => step(&format!("error: {e}")),
            }
        }
        step("exit");
        0
    }
}
