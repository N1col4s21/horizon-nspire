//! horizon-nspire: packs Horizon's HUD atlas for the calculator (PC only).
//!   nspire-hudprobe <resources> <out.pack>
//! Horizon's atlas is 4096x5120 RGBA (84 MB). At GUI scale 1, the
//! calculator's (320x240 is exactly Horizon's smallest GUI), every sprite is
//! drawn at its GUI size, so each is stored at that size, deflated, for the
//! calculator to inflate as screens draw it. The UVs stay the atlas's.
//!
//! The item icons are Horizon's own: every item resolved for the GUI
//! (`ItemRenderer::resolve`, DisplayContext::Gui) and drawn by
//! `item_render::gui::draw` (block items as their 3D models with the "gui"
//! display transform), rasterized here at scale 1, 16x16, as the hotbar shows
//! them. They are added as sprites `nspire_item/<id>` in columns right of the
//! atlas (the atlas is made wider; the other sprites' u scale with it).
//!
//! Format (little-endian): "HZGUI001", u32 width, height, glyph_region,
//! u32 count, then per sprite: u16 name length, name, f32 u0 v0 u1 v1,
//! u32 w h, u8 stored; when stored: u16 sw sh, u32 length, zlib RGBA.
use horizon_assets::item_model::{DisplayContext, ItemEnv, StackView};
use horizon_client::item_render::{ItemRenderer, NoHost};
use horizon_client_render::hud::{Blend, GLYPH_ROWS, HudAtlas, HudBatch, Rect};
use std::io::Write;

/// Sprites the calculator can draw: GUI, effect icons, item and block icons
/// (inventory, hotbar), and Horizon's own small GUI sprites (the white fill).
fn kept(name: &str) -> bool {
    ["gui/", "item/", "block/", "mob_effect/", "horizon/", "particle/"].iter().any(|p| name.starts_with(p))
        || name == "misc/unknown_server"
        // the first-person arm's skin (hand_pack.rs)
        || name == "entity/player/wide/steve"
        // the arrow model's (hand_pack.rs)
        || name == "entity/projectiles/arrow"
        // the fishing bobber (`FishingHookRenderer`)
        || name == "entity/fishing/fishing_hook"
}

/// The items whose look takes a potion's colour.
pub const POTION_ITEMS: [&str; 4] = ["minecraft:potion", "minecraft:splash_potion", "minecraft:lingering_potion", "minecraft:tipped_arrow"];

/// The game's answers to what the resolver can't read from a lone stack.
struct Env<'a>(&'a ItemRenderer);
impl ItemEnv for Env<'_> {
    fn grass_color(&self, temperature: f64, downfall: f64) -> i32 {
        self.0.grass_color(temperature, downfall)
    }
    // game/item_draw.rs: `PotionContents.getColorOr`, the effect mix when any
    // effect is visible (without it every potion icon took water's colour)
    fn potion_effect_color(&self, contents: &serde_json::Value) -> Option<i32> {
        let id = contents["potion"].as_str();
        let effects = id.and_then(horizon_client::brewing::potion).is_some_and(|p| !p.effects.is_empty());
        effects.then(|| (0xFF00_0000 | horizon_client::brewing::potion_color(id)) as i32)
    }
}

/// A HUD batch's triangles over a 16x16 RGBA tile at the origin: nearest
/// texels from the atlas, vertex colour, alpha, the depth runs depth-tested.
fn rasterize(batch: &HudBatch, atlas: &HudAtlas) -> Vec<u8> {
    let mut px = vec![[0f32; 4]; 256];
    let mut depth = vec![f32::NEG_INFINITY; 256];
    let (aw, ah) = (atlas.width as f32, atlas.height as f32);
    for (range, blend) in batch.runs() {
        let tested = matches!(blend, Blend::Depth(_));
        for t in batch.vertices[range.start as usize..range.end as usize].chunks_exact(3) {
            if t.iter().any(|v| v.uv[0] >= 2.0) {
                continue; // glint
            }
            let (a, b, c) = (t[0], t[1], t[2]);
            let area = (b.pos[0] - a.pos[0]) * (c.pos[1] - a.pos[1]) - (c.pos[0] - a.pos[0]) * (b.pos[1] - a.pos[1]);
            if area.abs() < 1e-9 {
                continue;
            }
            for y in 0..16 {
                for x in 0..16 {
                    let (sx, sy) = (x as f32 + 0.5, y as f32 + 0.5);
                    let w0 = ((b.pos[0] - sx) * (c.pos[1] - sy) - (c.pos[0] - sx) * (b.pos[1] - sy)) / area;
                    let w1 = ((c.pos[0] - sx) * (a.pos[1] - sy) - (a.pos[0] - sx) * (c.pos[1] - sy)) / area;
                    let w2 = 1.0 - w0 - w1;
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                        continue;
                    }
                    let i = y * 16 + x;
                    let z = a.depth * w0 + b.depth * w1 + c.depth * w2;
                    if tested && z < depth[i] {
                        continue;
                    }
                    let u = a.uv[0] * w0 + b.uv[0] * w1 + c.uv[0] * w2;
                    let v = a.uv[1] * w0 + b.uv[1] * w1 + c.uv[1] * w2;
                    let (tx, ty) = (((u * aw) as u32).min(atlas.width - 1), ((v * ah) as u32).min(atlas.height - 1));
                    let p = &atlas.pixels[((ty * atlas.width + tx) * 4) as usize..][..4];
                    // the vertex colour of the nearest corner (faces are flat-shaded)
                    let vc = if w0 >= w1 && w0 >= w2 { a.color } else if w1 >= w2 { b.color } else { c.color };
                    let k = |s: u32| (vc >> s & 255) as f32 / 255.0;
                    let src = [p[0] as f32 / 255.0 * k(0), p[1] as f32 / 255.0 * k(8), p[2] as f32 / 255.0 * k(16)];
                    let alpha = p[3] as f32 / 255.0 * k(24);
                    if alpha <= 0.0 {
                        continue;
                    }
                    let d = px[i];
                    let out_a = alpha + d[3] * (1.0 - alpha);
                    for ch in 0..3 {
                        px[i][ch] = (src[ch] * alpha + d[ch] * d[3] * (1.0 - alpha)) / out_a.max(1e-6);
                    }
                    px[i][3] = out_a;
                    if tested {
                        depth[i] = z;
                    }
                }
            }
        }
    }
    px.iter().flat_map(|p| p.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)).collect()
}

mod hand_pack;
mod items_pack;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.first().map(String::as_str) == Some("--hand") {
        hand_pack::make(a[1].as_ref(), a[2].as_ref());
        return;
    }
    if a.first().map(String::as_str) == Some("--items") {
        items_pack::make(a[1].as_ref(), a[2].as_ref());
        return;
    }
    let root = std::path::PathBuf::from(&a[0]);
    let atlas = HudAtlas::build(&root).unwrap();
    let (aw, ah) = (atlas.width, atlas.height);

    // Horizon's item icons, 16x16 each
    let renderer = ItemRenderer::load(&root).unwrap();
    let env = Env(&renderer);
    let mut items: Vec<String> = renderer.models.prototypes.keys().cloned().collect();
    items.sort();
    let mut icons: Vec<(String, Vec<u8>)> = Vec::new();
    // and the items a potion colours once per potion (`PotionContents`' tint)
    let mut stacks: Vec<(String, StackView)> = items.iter().map(|i| (i.trim_start_matches("minecraft:").to_string(), StackView::new(i, 1))).collect();
    for item in POTION_ITEMS {
        for p in horizon_client_core::potions::POTIONS {
            let stack = horizon_items::items::ItemStack::new(item, 1).with_potion(&format!("minecraft:{}", p.id));
            stacks.push((format!("{}#{}", item.trim_start_matches("minecraft:"), p.id), horizon_client::item_render::stack_view(&stack)));
        }
    }
    for (name, view) in &stacks {
        let state = renderer.resolve(view, DisplayContext::Gui, None, None, 0, &env);
        let mut batch = HudBatch::new([320, 240]);
        horizon_client::item_render::gui::draw(&state, &renderer, &atlas.sprites, &NoHost, &mut batch, 0.0, 0.0, 0.0, 0.0, 0.0);
        if batch.vertices.is_empty() {
            continue;
        }
        let rgba = rasterize(&batch, &atlas);
        if rgba.chunks_exact(4).all(|p| p[3] == 0) {
            continue;
        }
        icons.push((format!("nspire_item/{name}"), rgba));
    }
    if let Some(dir) = std::env::var_os("NSPIRE_ICON_PNGS") {
        // a look at a few, as PNGs
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (name, rgba) in icons.iter().filter(|(n, _)| ["grass_block", "oak_log", "stone", "diamond_sword", "glass", "oak_planks", "torch", "bricks"].iter().any(|k| n.ends_with(&format!("/{k}")))) {
            let f = std::fs::File::create(dir.join(format!("{}.png", name.trim_start_matches("nspire_item/")))).unwrap();
            let mut e = png::Encoder::new(f, 16, 16);
            e.set_color(png::ColorType::Rgba);
            e.set_depth(png::BitDepth::Eight);
            e.write_header().unwrap().write_image_data(rgba).unwrap();
        }
    }

    // the atlas made wider for the icons: 32 columns of 16
    let rows = (icons.len() as u32).div_ceil(32);
    assert!(rows * 16 <= ah - GLYPH_ROWS, "icons reach the glyph rows");
    let width = aw + 512;
    let squeeze = aw as f32 / width as f32;
    let mut sprites: Vec<(String, Rect, Option<Vec<u8>>, u32, u32)> = Vec::new();
    for (name, r) in &atlas.sprites {
        let r2 = Rect { u0: r.u0 * squeeze, u1: r.u1 * squeeze, ..*r };
        sprites.push((name.clone(), r2, None, 0, 0));
    }
    for (k, (name, rgba)) in icons.into_iter().enumerate() {
        let (x, y) = (aw + (k as u32 % 32) * 16, (k as u32 / 32) * 16);
        let r = Rect {
            u0: x as f32 / width as f32,
            v0: y as f32 / ah as f32,
            u1: (x + 16) as f32 / width as f32,
            v1: (y + 16) as f32 / ah as f32,
            w: 16,
            h: 16,
        };
        sprites.push((name, r, Some(rgba), 16, 16));
    }
    sprites.sort_by(|a, b| a.0.cmp(&b.0));

    let mut out = Vec::new();
    out.extend(b"HZGUI001");
    for v in [width, ah, ah - GLYPH_ROWS] {
        out.extend(v.to_le_bytes());
    }
    out.extend((sprites.len() as u32).to_le_bytes());
    let (mut stored, mut raw, mut packed, mut n_icons) = (0, 0u64, 0u64, 0);
    for (name, r, icon, iw, ih) in &sprites {
        out.extend((name.len() as u16).to_le_bytes());
        out.extend(name.as_bytes());
        for v in [r.u0, r.v0, r.u1, r.v1] {
            out.extend(v.to_le_bytes());
        }
        out.extend(r.w.to_le_bytes());
        out.extend(r.h.to_le_bytes());
        let (sw, sh, rgba) = if let Some(rgba) = icon {
            n_icons += 1;
            (*iw, *ih, rgba.clone())
        } else {
            // the original atlas rect, in the original atlas's texels
            let orig = atlas.sprites[name];
            let (tw, th) = orig.texels((aw, ah));
            if !kept(name) || tw == 0 || th == 0 || (name.starts_with("horizon/") && tw.max(th) > 256) {
                out.push(0);
                continue;
            }
            // the title art is 4x its GUI size; the rest at most 512 a side
            let mut f = if name.starts_with("gui/title/") { 4 } else { 1 };
            while tw / f > 512 || th / f > 512 {
                f *= 2;
            }
            let (sw, sh) = ((tw / f).max(1), (th / f).max(1));
            let (x0, y0) = ((orig.u0 * aw as f32).round() as u32, (orig.v0 * ah as f32).round() as u32);
            let mut rgba = Vec::with_capacity((sw * sh * 4) as usize);
            for y in 0..sh {
                for x in 0..sw {
                    // box filter over the f x f texels, alpha-weighted colour
                    let (mut c, mut alpha) = ([0u32; 3], 0u32);
                    for dy in 0..f {
                        for dx in 0..f {
                            let at = (((y0 + y * f + dy) * aw + x0 + x * f + dx) * 4) as usize;
                            let p = &atlas.pixels[at..at + 4];
                            for k in 0..3 {
                                c[k] += u32::from(p[k]) * u32::from(p[3]);
                            }
                            alpha += u32::from(p[3]);
                        }
                    }
                    for k in 0..3 {
                        rgba.push(if alpha > 0 { (c[k] / alpha) as u8 } else { 0 });
                    }
                    rgba.push((alpha / (f * f)) as u8);
                }
            }
            (sw, sh, rgba)
        };
        let z = miniz_oxide::deflate::compress_to_vec_zlib(&rgba, 9);
        out.push(1);
        out.extend((sw as u16).to_le_bytes());
        out.extend((sh as u16).to_le_bytes());
        out.extend((z.len() as u32).to_le_bytes());
        out.extend(&z);
        stored += 1;
        raw += rgba.len() as u64;
        packed += z.len() as u64;
    }
    std::fs::File::create(&a[1]).unwrap().write_all(&out).unwrap();
    println!(
        "gui pack: {} sprites, {stored} stored ({n_icons} item icons) ({:.1} MB RGBA -> {:.2} MB), {:.2} MB written",
        sprites.len(),
        raw as f64 / 1e6,
        packed as f64 / 1e6,
        out.len() as f64 / 1e6
    );
}
