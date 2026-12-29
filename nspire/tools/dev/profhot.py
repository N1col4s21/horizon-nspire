#!/usr/bin/env python3
"""Where inside one function the samples fall: profhot.py PROF ELF LOG FUNC [n]
prints the hottest addresses with the disassembly around them (callees named)."""
import bisect, re, subprocess, sys, collections

prof, elf, log, func = sys.argv[1:5]
n = int(sys.argv[5]) if len(sys.argv) > 5 else 12
nm = subprocess.run(["arm-none-eabi-nm", "-C", "--defined-only", "-n", "-S", elf], capture_output=True, text=True).stdout
syms = []
for line in nm.splitlines():
    p = line.split(" ", 3)
    if len(p) == 4 and p[2].lower() in "tw":
        syms.append((int(p[0], 16), int(p[1], 16), p[3]))
syms.sort()
entry = next(a for a, _, s in syms if s == "rust_entry")
base = None
for line in open(log, errors="ignore"):
    r = re.search(r"rust_entry at (0x[0-9a-f]+)", line)
    if r:
        base = int(r.group(1), 16) - entry
target = [(a, sz, s) for a, sz, s in syms if func in s]
if not target:
    sys.exit("no such function")
a0, size, name = max(target, key=lambda t: t[1])
hits = collections.Counter()
total = 0
for line in open(prof):
    f = line.split()
    if len(f) < 2:
        continue
    total += 1
    pc = int(f[1], 16) - base
    if a0 <= pc < a0 + size:
        hits[pc & ~3] += 1
print(f"{name[:120]}: {sum(hits.values())} of {total} samples, {size} bytes")
dis = subprocess.run(["arm-none-eabi-objdump", "-d", "-C", "--no-show-raw-insn", f"--start-address={a0}", f"--stop-address={a0 + size}", elf], capture_output=True, text=True).stdout
lines = {}
for l in dis.splitlines():
    m = re.match(r"\s*([0-9a-f]+):\s*(.*)", l)
    if m:
        lines[int(m.group(1), 16)] = m.group(2)
addrs = sorted(lines)
# hot regions: 64-byte windows
win = collections.Counter()
for pc, c in hits.items():
    win[pc & ~63] += c
for w, c in win.most_common(n):
    hot = max((a for a in hits if (a & ~63) == w), key=lambda a: hits[a])
    src = subprocess.run(["arm-none-eabi-addr2line", "-i", "-e", elf, hex(hot)], capture_output=True, text=True).stdout.splitlines()
    src = " <- ".join(x.split("/hzport/src/")[-1].split("/crates/")[-1] for x in src)
    print(f"\n== {100 * c / total:.1f}% at +{w - a0:#x}: {src}")
    i = bisect.bisect_left(addrs, w)
    for a in addrs[max(0, i - 4): i + 20]:
        mark = f"{hits.get(a, 0):4d}" if hits.get(a) else "    "
        print(f"{mark} {a:08x} {lines[a][:110]}")
