#!/usr/bin/env python3
"""The emulator's CPU samples (fbharness `profile`: "ms pc lr" lines) by
function of the program: profmap.py PROF.txt PROGRAM.elf LOG [top N]
LOG is the harness log with "rust_entry at 0x..." (where the program was
loaded). Samples outside the program (the OS, Ndless) are summed apart."""
import bisect, re, subprocess, sys, collections

prof, elf, log = sys.argv[1], sys.argv[2], sys.argv[3]
top = int(sys.argv[4]) if len(sys.argv) > 4 else 40
nm = subprocess.run(["arm-none-eabi-nm", "-C", "--defined-only", "-n", elf], capture_output=True, text=True).stdout
syms = []
for line in nm.splitlines():
    parts = line.split(" ", 2)
    if len(parts) == 3 and parts[1].lower() in "tw":
        syms.append((int(parts[0], 16), parts[2]))
syms.sort()
addrs = [a for a, _ in syms]
entry_elf = next(a for a, n in syms if n == "rust_entry")
m = None
for line in open(log, errors="ignore"):
    r = re.search(r"rust_entry at (0x[0-9a-f]+)", line)
    if r:
        m = int(r.group(1), 16)
if m is None:
    sys.exit("no 'rust_entry at' in the log")
base = m - entry_elf
end = syms[-1][0] + 0x10000
counts = collections.Counter()
callers = collections.defaultdict(collections.Counter)
def name_at(addr):
    if addr < addrs[0] or addr > end:
        return "(outside)"
    return re.sub(r"::h[0-9a-f]{16}$", "", syms[bisect.bisect_right(addrs, addr) - 1][1])
outside = 0
total = 0
for line in open(prof):
    f = line.split()
    if len(f) < 2:
        continue
    pc = int(f[1], 16) - base
    total += 1
    if pc < addrs[0] or pc > end:
        outside += 1
        continue
    i = bisect.bisect_right(addrs, pc) - 1
    counts[syms[i][1]] += 1
    if len(f) > 2:
        callers[re.sub(r"::h[0-9a-f]{16}$", "", syms[i][1])][name_at(int(f[2], 16) - base)] += 1
print(f"{total} samples, {outside} outside the program ({100 * outside / max(total, 1):.1f}%)")
for name, n in counts.most_common(top):
    short = re.sub(r"::h[0-9a-f]{16}$", "", name)
    print(f"{100 * n / total:5.1f}%  {short[:150]}")

# who calls the leaf helpers (soft float, memcmp, hashing): by the return address
helpers = [n for n in callers if re.search(r"aeabi|__(add|sub|mul|div|cmp|ne|eq|lt|gt|le|ge|fix|float|unord)[sd]f|memcmp|memcpy|sip|udivmod|next_int_bound|floor", n)]
agg = collections.Counter()
for h in helpers:
    for c, n in callers[h].items():
        agg[c] += n
print(); print("who calls the helpers (soft float, memcmp, memcpy, hashing, random):")
for c, n in agg.most_common(30):
    print(f"{100 * n / total:5.1f}%  {c[:150]}")
