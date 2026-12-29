//! The game on the PC: generates the same world and writes frames as PNG.
//!   hzgame-pc <resources dir> <out dir>
use hzgame::game::{Game, Settings, keys};
use std::time::Instant;

fn crc32(data: &[u8], mut c: u32) -> u32 {
    c = !c;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

/// A PNG with stored (uncompressed) deflate blocks: no dependencies.
fn png(path: &str, pixels: &[u16], w: usize, h: usize) {
    let mut raw = Vec::with_capacity((w * 3 + 1) * h);
    for y in 0..h {
        raw.push(0);
        for &p in &pixels[y * w..][..w] {
            raw.push(((p >> 11) as u32 * 255 / 31) as u8);
            raw.push((((p >> 5) & 63) as u32 * 255 / 63) as u8);
            raw.push(((p & 31) as u32 * 255 / 31) as u8);
        }
    }
    let mut z = vec![0x78, 0x01];
    for (i, block) in raw.chunks(65535).enumerate() {
        let last = (i + 1) * 65535 >= raw.len();
        z.push(last as u8);
        z.extend((block.len() as u16).to_le_bytes());
        z.extend((!(block.len() as u16)).to_le_bytes());
        z.extend(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend(((b << 16) | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend(data);
        out.extend(&body);
        out.extend(crc32(&body, 0).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend((w as u32).to_be_bytes());
    ihdr.extend((h as u32).to_be_bytes());
    ihdr.extend([8, 2, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    std::fs::write(path, out).unwrap();
}

fn main() {
    let mut args = std::env::args().skip(1);
    let res = args.next().expect("usage: hzgame-pc <resources> <out dir>");
    let out = args.next().expect("out dir");
    std::fs::create_dir_all(&out).unwrap();
    let s = Settings { seed: 0, radius: 2, view: 40, width: 160, height: 120 };
    let t0 = Instant::now();
    let mut game = Game::load(res.as_ref(), &s, &mut |l| println!("{:.2}s {l}", t0.elapsed().as_secs_f64()), &mut |_, _| {})
        .unwrap();
    println!("world: {} KiB compact for {} chunks", game.world.bytes() / 1024, game.world.chunks.len());
    let mut screen = vec![0u16; 320 * 240];
    // a few views: spawn, turned, and after flying forward
    let shots: &[(&str, u32, usize)] = &[
        ("view0", 0, 0),
        ("view1", keys::TURN_RIGHT, 16),
        ("view2", keys::TURN_RIGHT, 16),
        ("view3", keys::LOOK_UP | keys::FORWARD, 6),
    ];
    for (name, input, steps) in shots {
        for _ in 0..*steps {
            game.update(*input);
        }
        let t = Instant::now();
        game.frame(&mut screen, 320, 240);
        println!("{name}: frame {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
        png(&format!("{out}/{name}.png"), &screen, 320, 240);
    }
}
