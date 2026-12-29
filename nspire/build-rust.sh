#!/bin/bash
# Builds a Rust staticlib crate for the Ndless target.
# usage: build-rust.sh <crate-dir> [extra cargo args...]
# A crate that is also an rlib (for a PC binary) is built through `cargo rustc
# --crate-type staticlib`: with an rlib in the mix cargo skips LTO, which on
# the calculator costs megabytes of program and so of heap.
set -e
HERE="$(cd "$(dirname "$0")" && pwd)"
export PATH="$HOME/Ndless/ndless-sdk/toolchain/install/bin:$HOME/Ndless/ndless-sdk/bin:$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR="$HOME/hn-target"
CRATE="$1"; shift
cd "$CRATE"
TARGET="$HERE/targets/armv5te-ndless.json"
# smaller code, the same program: no file/line strings in panic messages
# (the program's code comes out of the calculator's heap)
export RUSTFLAGS="${RUSTFLAGS:-} -Zlocation-detail=none"
# no panic machinery at all (`panic = immediate-abort`: no message formatting,
# no unwinding tables): 250 KB less program, so 250 KB more heap. A panic
# stops the program as before, without its message in the log.
export RUSTFLAGS="$RUSTFLAGS -Zunstable-options -Cpanic=immediate-abort"
if grep -q 'crate-type = \["staticlib", "rlib"\]' Cargo.toml; then
  cargo +hn rustc --release --lib --crate-type staticlib \
    -Zbuild-std=std,panic_abort -Zjson-target-spec --target "$TARGET" \
    $(printf '%s\n' "$@" | grep -v '^--lib$')
else
  cargo +hn build --release \
    -Zbuild-std=std,panic_abort -Zjson-target-spec --target "$TARGET" "$@"
fi
