//! horizon-nspire: hooks for running on a TI-Nspire CX II (24 MiB heap,
//! one core, no FPU).
use std::sync::OnceLock;

static TRACE: OnceLock<fn(&str)> = OnceLock::new();

/// Install a function that `trace` calls (the memory probe prints heap use).
pub fn set_trace(f: fn(&str)) {
    let _ = TRACE.set(f);
}

/// Mark a point in a long load, for memory/time profiling.
pub fn trace(label: &str) {
    if let Some(f) = TRACE.get() {
        f(label)
    }
}
