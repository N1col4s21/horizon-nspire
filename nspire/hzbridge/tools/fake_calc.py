"""A simulated calculator for hzbridge --tcp PORT: says hello back, asks for the
chunks around the player, decodes every record (chunks fully, as net.rs does).
usage: python fake_calc.py [PORT] [SECONDS] [WALK]"""
import socket, struct, sys, time, zlib

PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 25570
SECS = float(sys.argv[2]) if len(sys.argv) > 2 else 15
WALK = len(sys.argv) > 3

s = socket.create_connection(("127.0.0.1", PORT))
s.settimeout(5)
buf = b""


def packet():
    global buf
    while len(buf) < 4:
        buf += s.recv(65536)
    n = struct.unpack("<I", buf[:4])[0]
    while len(buf) < 4 + n:
        buf += s.recv(65536)
    p = buf[4:4 + n]
    buf = buf[4 + n:]
    return p


def send(p):
    s.sendall(struct.pack("<I", len(p)) + p)


seq = 0
teleports = 0
pos = [0.0, 0.0, 0.0]
yaw = pitch = 0.0
have = {}
counts = {}
join = None
fresh = True
in_game = False
t0 = time.time()
bytes_in = 0
answers = 0
chat = []


def chunk_ok(data):
    raw = zlib.decompress(data)
    at = 0
    min_y, n, lo, hi = struct.unpack_from("<iBbb", raw, at)
    at += 7
    blocks = 0
    for _ in range(n):
        (count,) = struct.unpack_from("<H", raw, at)
        at += 2
        pal = struct.unpack_from("<%dH" % count, raw, at)
        at += 2 * count
        if count > 1:
            at += 4096 if count <= 256 else 8192
        if count > 1 or pal[0] != 0:
            blocks += 1
        at += 64
        tag = raw[at]
        at += 1
        at += 1 if tag == 0 else 4096
    assert at == len(raw), (at, len(raw))
    return n, lo, hi, blocks


def report():
    global seq, fresh
    ev = b""
    if join is not None and in_game:
        cx, cz = int(pos[0] // 16), int(pos[2] // 16)
        want = sorted(((x, z) for x in range(cx - 3, cx + 4) for z in range(cz - 3, cz + 4) if (x, z) not in have),
                      key=lambda c: max(abs(c[0] - cx), abs(c[1] - cz)))[:6]
        for x, z in want:
            ev += bytes([12, 8]) + struct.pack("<ii", x, z)
    flags = (2 if fresh else 0) | (4 if in_game else 0)
    head = b"HZR1" + struct.pack("<IBHB", seq, flags, len(ev), teleports) + struct.pack("<dddff", *pos, yaw, pitch) + bytes([1, 0, 0, 2])
    assert len(head) == 48
    send(head + ev)
    seq += 1
    fresh = False


said = False
while time.time() - t0 < SECS:
    p = packet()
    if len(p) == 7:
        if p[:4] == b"HZH1":
            fresh = True
            report()
        elif p[:4] == b"HZN1":
            answers += 1
            time.sleep(0.05)
            if WALK and in_game:
                pos[0] += 0.1
            report()
        continue
    assert p[:4] == b"HZD1", p[:8]
    total, length = struct.unpack_from("<II", p, 4)
    data = bytearray(p)
    while len(data) < total:
        data += packet()
    bytes_in += total
    answers += 1
    pay = bytes(data[512:512 + length])
    aseq, asum = struct.unpack_from("<II", data, 12)
    assert aseq == seq - 1, ("answer for", aseq, "last report", seq - 1)
    assert zlib.adler32(pay) == asum, "checksum"
    at = 0
    while at + 5 <= len(pay):
        kind = pay[at]
        (n,) = struct.unpack_from("<I", pay, at + 1)
        body = pay[at + 5:at + 5 + n]
        at += 5 + n
        counts[kind] = counts.get(kind, 0) + 1
        if kind == 1:
            eid, gm, miny, h, sky = struct.unpack_from("<iBiiB", body)
            dn = body[14]
            dim = body[15:15 + dn].decode()
            join = (eid, gm, miny, h, dim)
        elif kind == 2:
            x, z = struct.unpack_from("<ii", body)
            have[(x, z)] = chunk_ok(body[8:])
        elif kind == 5:
            *pos, yaw, pitch, teleports = struct.unpack_from("<dddffB", body)
            pos = list(pos)
            in_game = True
        elif kind == 9:
            (ln,) = struct.unpack_from("<H", body)
            chat.append(body[2:2 + ln].decode(errors="replace"))
    time.sleep(0.05)
    if WALK and in_game:
        pos[0] += 0.1
    report()

# goodbye
send(b"HZR1" + struct.pack("<IBHB", seq, 1, 0, teleports) + struct.pack("<dddff", *pos, yaw, pitch) + bytes(4))
try:
    while True:
        p = packet()
        if len(p) == 7 and p[:4] == b"HZB1":
            print("bye acknowledged")
            break
except Exception as e:
    print("no bye ack", e)
names = {1: "join", 2: "chunk", 3: "forget", 4: "block", 5: "teleport", 6: "ent_add", 7: "ent_move", 8: "ent_remove", 9: "chat", 10: "health", 11: "time", 12: "gamemode", 14: "disconnect"}
print("join", join)
print("position", [round(v, 2) for v in pos], "teleports", teleports)
print("answers", answers, "KB in", bytes_in >> 10, "in", round(time.time() - t0, 1), "s")
print("records", {names.get(k, k): v for k, v in sorted(counts.items())})
print("chunks decoded", len(have), "example", next(iter(have.items())) if have else None)
print("chat", chat[-5:])
