#!/bin/bash
# Links a Rust staticlib built by build-rust.sh into a .tns program.
# usage: link.sh <lib-name> <out-dir> <program-name>
set -e
HERE="$(cd "$(dirname "$0")" && pwd)"
export PATH="$HOME/Ndless/ndless-sdk/toolchain/install/bin:$HOME/Ndless/ndless-sdk/bin:$PATH"
LIB="${LIB:-$HOME/hn-target/armv5te-ndless/release/lib$1.a}"
OUT="$2"
NAME="$3"
OBJ="$HOME/hn-obj"
mkdir -p "$OBJ" "$OUT"
nspire-gcc -marm -O2 -Wall -c "$HERE/rt/ndless_rt.c" -o "$OBJ/ndless_rt.o"
nspire-gcc -marm -O2 -Wall -c "$HERE/rt/ndless_posix.c" -o "$OBJ/ndless_posix.o"
nspire-gcc -marm -O2 -Wall -c "$HERE/rt/ndless_screen.c" -o "$OBJ/ndless_screen.o"
nspire-gcc -marm -O2 -Wall -c "$HERE/rt/main.c" -o "$OBJ/main.o"
nspire-gcc -marm -O2 -Wall -c "$HERE/rt/ramboost.c" -o "$OBJ/ramboost.o"
nspire-gcc -marm -O2 -Wall -c "$HERE/rt/ndless_link.c" -o "$OBJ/ndless_link.o"
# libgcc's hand-written ARM soft-float and division in place of Rust's
# compiler_builtins (which only defines them weak, so the linker never pulls
# libgcc's in by itself). Same IEEE results, bit for bit. FASTFP=0: Rust's.
FP=""
if [ "${FASTFP:-1}" != 0 ]; then
  LG=$(nspire-gcc -print-libgcc-file-name)
  mkdir -p "$OBJ/fp"
  MEMBERS="_arm_addsubdf3.o _arm_muldivdf3.o _arm_cmpdf2.o _arm_unorddf2.o _arm_fixdfsi.o _arm_fixunsdfsi.o _arm_truncdfsf2.o _arm_addsubsf3.o _arm_muldivsf3.o _arm_cmpsf2.o _arm_unordsf2.o _arm_fixsfsi.o _arm_fixunssfsi.o _arm_floatdidf.o _arm_floatdisf.o _arm_floatundidf.o _arm_floatundisf.o _udivsi3.o _divsi3.o _aeabi_ldivmod.o _aeabi_uldivmod.o _divdi3.o _udivdi3.o _moddi3.o _umoddi3.o _udivmoddi4.o"
  (cd "$OBJ/fp" && arm-none-eabi-ar x "$LG" $MEMBERS)
  for m in $MEMBERS; do FP="$FP $OBJ/fp/$m"; done
fi
nspire-ld "$OBJ/main.o" "$OBJ/ramboost.o" "$OBJ/ndless_link.o" "$OBJ/ndless_rt.o" "$OBJ/ndless_posix.o" "$OBJ/ndless_screen.o" $FP "$LIB" -o "$OBJ/$NAME.elf" -Wl,--gc-sections,--wrap=open,--wrap=stat,--wrap=mkdir -lm
# Declare the new LCD API + 240x320 support: otherwise Ndless switches on its
# old-screen compatibility mode, which pokes the LCD controller at startup
# (seen in Firebird as data aborts at 0xC0000010/18/C00 and a black screen).
genzehn --input "$OBJ/$NAME.elf" --output "$OBJ/$NAME.zehn" --name "$NAME" \
  --uses-lcd-blit true --240x320-support true
make-prg "$OBJ/$NAME.zehn" "$OUT/$NAME.tns"
rm "$OBJ/$NAME.zehn"
ls -la "$OUT/$NAME.tns"
