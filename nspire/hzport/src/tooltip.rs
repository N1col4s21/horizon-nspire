//! An item's tooltip (`ItemStack.getTooltipLines`, game/stations.rs
//! `stack_tooltip_lines`) for what the port's items carry: the hover name
//! (a custom name, a potion's own name), coloured by its rarity
//! (`ItemStack.getRarity`: enchanted raises it), the potion's effects
//! (`PotionContents.addPotionTooltip`, scaled for lingering potions and
//! tipped arrows), and the enchantments in `#tooltip_order`, curses red
//! (`ItemEnchantments.addToTooltip`, a book's stored ones too).
use crate::items::{ItemDb, Stack};
use horizon_render_core::brewing::{self, Category};
use horizon_render_core::text::Text;

const GRAY: u32 = 0xAAAAAA;
const RED: u32 = 0xFF5555;
const BLUE: u32 = 0x5555FF;

fn tr(key: &str) -> Option<String> {
    let t = Text::translate(key, &[]).plain();
    (t != key).then_some(t)
}

/// Whether the item is drawn with the enchantment glint (`hasFoil`).
pub fn glint(db: &ItemDb, s: Stack) -> bool {
    let st = db.stack(s);
    !st.enchantments().is_empty() || !st.stored_enchantments().is_empty() || db.enchant_names.glint.contains(&*st.item)
}

/// `ItemStack.getHoverName`.
pub fn name(db: &ItemDb, s: Stack) -> String {
    let st = db.stack(s);
    if let Some(n) = st.custom_name() {
        return n.to_owned();
    }
    if st.potion().is_some() || st.item.ends_with("potion") || &*st.item == "minecraft:tipped_arrow" {
        let key = brewing::potion_name_key(&st.item, st.potion());
        if let Some(t) = tr(&key) {
            return t;
        }
    }
    Text::translate(&db.name_key(s.item), &[]).plain()
}

/// The tooltip's lines.
pub fn lines(db: &ItemDb, s: Stack) -> Vec<Text> {
    let st = db.stack(s);
    let names = &db.enchant_names;
    // ItemStack.getRarity: an enchanted item one rarity up (common and
    // uncommon to rare, rare to epic)
    let base = names.rarity.get(&*st.item).map_or("common", String::as_str);
    let rarity = if st.enchantments().is_empty() {
        base
    } else {
        match base {
            "common" | "uncommon" => "rare",
            "rare" => "epic",
            r => r,
        }
    };
    let color = match rarity {
        "uncommon" => 0xFFFF55,
        "rare" => 0x55FFFF,
        "epic" => 0xFF55FF,
        _ => 0xFFFFFF,
    };
    let mut out = vec![Text::colored(name(db, s), color)];
    // the potion's effects (PotionContents.addPotionTooltip)
    let scale = match &*st.item {
        "minecraft:lingering_potion" => Some(0.25),
        "minecraft:tipped_arrow" => Some(0.125),
        "minecraft:potion" | "minecraft:splash_potion" => Some(1.0),
        _ => None,
    };
    if let Some(scale) = scale {
        let effects = brewing::contents_effects(&st);
        if effects.is_empty() {
            out.push(Text::colored(tr("effect.none").unwrap_or_else(|| "No Effects".into()), GRAY));
        } else {
            for (line, cat) in brewing::effect_lines(effects, scale, &tr) {
                out.push(Text::colored(line, if cat == Category::Harmful { RED } else { BLUE }));
            }
        }
    }
    // the enchantments, then a book's stored ones
    for levels in [st.enchantments(), st.stored_enchantments()] {
        for (id, level) in names.ordered(levels) {
            let key = format!("enchantment.{}", id.replace(':', "."));
            let mut line = tr(&key).unwrap_or_else(|| id.trim_start_matches("minecraft:").replace('_', " "));
            let max = names.max_level.get(&**id).copied().unwrap_or(1);
            if *level != 1 || max != 1 {
                line.push(' ');
                line.push_str(&tr(&format!("enchantment.level.{level}")).unwrap_or_else(|| horizon_motion_core::enchant::level_name(*level)));
            }
            out.push(Text::colored(line, if names.curses.contains(&**id) { RED } else { GRAY }));
        }
    }
    out
}
