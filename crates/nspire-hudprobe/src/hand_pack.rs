//! horizon-nspire: the first-person hand (`ItemInHandRenderer`) as the
//! calculator draws it, both halves of `renderArmWithItem`: the bare right
//! arm (the player model's `right_arm`, as `Game::first_person_arm` poses it
//! for `renderPlayerArm`) and every item as it is held in the right hand
//! (`ItemRenderer::resolve(.., FirstPersonRightHand)` submitted at identity:
//! the item model's display transform included). The calculator multiplies
//! them by `first_person::player_arm_pose` / `item_pose` each frame. Texture
//! coordinates are the HUD atlas's as nspire-gui.pack has them (that atlas
//! widened by 512 for the item icons).
//!//! "HZHND004", arm quads, item count, per item: name, offset and length of
//! its zlib'd quads. A quad: 4 x (pos f32 x3, uv f32 x2), normal f32 x3, colour u32, flags.
use std::collections::HashMap;
use horizon_assets::item_model::{DisplayContext, ItemEnv, StackView};
use horizon_client::item_render::{ItemQuad, ItemRenderer, NoHost};
use horizon_client_render::hud::HudAtlas;
use std::path::Path;

struct Env<'a>(&'a ItemRenderer);
impl ItemEnv for Env<'_> {
    fn grass_color(&self, temperature: f64, downfall: f64) -> i32 {
        self.0.grass_color(temperature, downfall)
    }
}

fn quad(out: &mut Vec<u8>, pos: [[f32; 3]; 4], uv: [[f32; 2]; 4], normal: [f32; 3], color: u32, flags: u8) {
    for i in 0..4 {
        pos[i].iter().chain(&uv[i]).for_each(|v| out.extend(v.to_le_bytes()));
    }
    normal.iter().for_each(|v| out.extend(v.to_le_bytes()));
    out.extend(color.to_le_bytes());
    out.push(flags);
}

pub fn make(root: &Path, out: &Path) {
    let atlas = HudAtlas::build(root).unwrap();
    // nspire-gui.pack's atlas: 512 wider, every u scaled by this
    let squeeze = atlas.width as f32 / (atlas.width + 512) as f32;
    let mut w = b"HZHND004".to_vec();

    // the bare arm: the player model's right arm, its z turned 0.1 as
    // Game::first_person_arm does, the other rotations of the pose cleared
    let model = horizon_client::mobs::load_model(root, "minecraft:player#main").expect("player model");
    let arm = model.children.iter().find(|c| c.name == "right_arm").expect("right arm");
    let skin = atlas.sprites["entity/player/wide/steve"];
    let uv = [skin.u0 * squeeze, skin.v0, skin.u1 * squeeze, skin.v1];
    let pose = |p: &horizon_client::mobs::Part| {
        let mut pose = p.pose;
        pose[3] = 0.0;
        pose[4] = 0.0;
        pose[5] = if p.name == arm.name { 0.1 } else { 0.0 };
        pose
    };
    let mut verts = Vec::new();
    horizon_client::mobs::render_model(arm, glam::Mat4::IDENTITY, &pose, uv, 0x00F0_00F0, 0, &mut verts);
    assert_eq!(verts.len() % 4, 0, "arm quads");
    w.extend(((verts.len() / 4) as u32).to_le_bytes());
    for q in verts.chunks_exact(4) {
        // the face normal Horizon gives the vertices (snorm8): which way the face looks
        let n = q[0].normal.map(|c| f32::from(c) / 127.0);
        quad(&mut w, [0, 1, 2, 3].map(|i| q[i].pos), [0, 1, 2, 3].map(|i| q[i].uv), [n[0], n[1], n[2]], q[0].color, 1);
    }

    // every item in the right hand
    let renderer = ItemRenderer::load(root).unwrap();
    let env = Env(&renderer);
    let mut items: Vec<String> = renderer.models.prototypes.keys().cloned().collect();
    items.sort();
    let mut blobs: Vec<(String, Vec<u8>)> = Vec::new();
    let mut quads_total = 0;
    // and the rod while its line is out (`FishingRodCast`), as "<item>#cast"
    let cast = horizon_assets::item_model::OwnerState { fishing_cast_with_this_item: true, ..Default::default() };
    let mut entries: Vec<(String, String, bool)> = items.iter().map(|i| (i.clone(), i.clone(), false)).collect();
    entries.push(("minecraft:fishing_rod#cast".into(), "minecraft:fishing_rod".into(), true));
    // and the potion-coloured items once per potion
    let mut views: HashMap<String, StackView> = HashMap::new();
    for item in crate::POTION_ITEMS {
        for p in horizon_client_core::potions::POTIONS {
            let potion = format!("minecraft:{}", p.id);
            let name = format!("{item}#{potion}");
            let stack = horizon_items::items::ItemStack::new(item, 1).with_potion(&potion);
            views.insert(name.clone(), horizon_client::item_render::stack_view(&stack));
            entries.push((name, item.to_string(), false));
        }
    }
    for (name, item, cast_now) in &entries {
        let view = views.remove(name).unwrap_or_else(|| StackView::new(item, 1));
        let state = renderer.resolve(&view, DisplayContext::FirstPersonRightHand, cast_now.then_some(&cast), None, 4, &env);
        let mut quads: Vec<ItemQuad> = Vec::new();
        state.submit(&renderer, &atlas.sprites, &NoHost, glam::Mat4::IDENTITY, &mut quads);
        if quads.is_empty() {
            continue;
        }
        quads_total += quads.len();
        if std::env::var("HZ_HAND_DEBUG").is_ok_and(|d| d == *item) {
            // each quad: the sprite under it, which way it faces, its colour
            for q in &quads {
                let mid = [(q.uv[0][0] + q.uv[2][0]) / 2.0, (q.uv[0][1] + q.uv[2][1]) / 2.0];
                let sprite = atlas.sprites.iter().find(|(_, r)| mid[0] >= r.u0 && mid[0] < r.u1 && mid[1] >= r.v0 && mid[1] < r.v1).map(|(n, _)| n.as_str());
                println!("  {item} quad: sprite {sprite:?}, normal {:?}, colour {:08x}, cull {}, first pos {:?}", q.normal, q.color, q.cull_back, q.pos[0]);
            }
        }
        let mut b = (quads.len() as u32).to_le_bytes().to_vec();
        for q in &quads {
            let pos = q.pos.map(|p| [p.x, p.y, p.z]);
            let uv = q.uv.map(|[u, v]| [u * squeeze, v]);
            // ARGB to the arm vertices' RGBA (red in the low byte)
            let [a, r, g, bl] = q.color.to_be_bytes();
            quad(&mut b, pos, uv, [q.normal.x, q.normal.y, q.normal.z], u32::from_le_bytes([r, g, bl, a]), u8::from(q.cull_back) | u8::from(q.translucent) << 1);
        }
        blobs.push((name.clone(), miniz_oxide::deflate::compress_to_vec_zlib(&b, 9)));
    }
    // entities drawn in the world with the same quads: `ArrowRenderer`'s
    // model at rest (the calculator places, turns and shakes it)
    for (name, model_id, texture) in [("entity:arrow", "minecraft:arrow#main", "entity/projectiles/arrow")] {
        let model = horizon_client::mobs::load_model(root, model_id).expect("entity model");
        let r = atlas.sprites[texture];
        let uv = [r.u0 * squeeze, r.v0, r.u1 * squeeze, r.v1];
        let mut verts = Vec::new();
        horizon_client::mobs::render_model(&model, glam::Mat4::IDENTITY, &|p: &horizon_client::mobs::Part| p.pose, uv, 0x00F0_00F0, 0, &mut verts);
        let mut b = ((verts.len() / 4) as u32).to_le_bytes().to_vec();
        for q in verts.chunks_exact(4) {
            let n = q[0].normal.map(|c| f32::from(c) / 127.0);
            quad(&mut b, [0, 1, 2, 3].map(|i| q[i].pos), [0, 1, 2, 3].map(|i| q[i].uv), [n[0], n[1], n[2]], q[0].color, 1);
        }
        println!("hand pack: {name}: {} quads", verts.len() / 4);
        blobs.push((name.to_string(), miniz_oxide::deflate::compress_to_vec_zlib(&b, 9)));
    }
    w.extend((blobs.len() as u32).to_le_bytes());
    let index_len: usize = blobs.iter().map(|(n, _)| 2 + n.len() + 8).sum();
    let mut at = (w.len() + index_len) as u32;
    for (name, b) in &blobs {
        w.extend((name.len() as u16).to_le_bytes());
        w.extend(name.as_bytes());
        w.extend(at.to_le_bytes());
        w.extend((b.len() as u32).to_le_bytes());
        at += b.len() as u32;
    }
    for (_, b) in &blobs {
        w.extend(b);
    }
    std::fs::write(out, &w).unwrap();
    println!(
        "hand pack: arm {} quads, {} items ({} quads), {:.2} MB",
        verts.len() / 4,
        blobs.len(),
        quads_total,
        w.len() as f64 / 1e6
    );
}
