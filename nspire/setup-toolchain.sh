#!/bin/bash
# Makes the "hn" rustup toolchain: a hard-linked copy of nightly whose std
# workspace builds against vendor/libc (Ndless newlib type sizes).
# -Zbuild-std ignores [patch] in the user's Cargo.toml, so the patch has to
# live in std's own workspace manifest.
set -e
HERE="$(cd "$(dirname "$0")" && pwd)"
export PATH="$HOME/.cargo/bin:$PATH"
SRC="$HOME/.rustup/toolchains/nightly-x86_64-unknown-linux-gnu"
DST="$HOME/hn-toolchain"
LIB="$DST/lib/rustlib/src/rust/library"

rm -rf "$DST"
cp -al "$SRC" "$DST"

# Replace (never edit in place: hard links) the files we change.
rm -rf "$LIB/libc-ndless"
cp -r "$HERE/vendor/libc" "$LIB/libc-ndless"

rm "$LIB/Cargo.toml"
cp "$SRC/lib/rustlib/src/rust/library/Cargo.toml" "$LIB/Cargo.toml"
cat >> "$LIB/Cargo.toml" <<'EOF'

# horizon-nspire: libc with the Ndless newlib types
libc = { path = 'libc-ndless' }
EOF

rustup toolchain link hn "$DST"
echo "toolchain hn ready"
