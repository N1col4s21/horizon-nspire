//! `WinScreen` (horizon-client's win_screen.rs): the End poem, the credits
//! and the post-credits text rolling up under the logo, shown the first time
//! the player leaves the End through the exit portal. The texts are the
//! game's own (`texts/end.txt`, `credits.json`, `postcredits.txt`).
//!
//! The poem's End portal starfield and the vignette are blend modes the
//! calculator's GUI drawer leaves out: the poem rolls over black.

use std::collections::HashSet;
use std::path::Path;

use horizon_core::random::{LegacyRandom, RandomSource};
use horizon_render_core::hud::{HudAtlas, HudBatch};
use horizon_render_core::text::{self, Style, Text};

const OBFUSCATE_TOKEN: &str = "\u{a7}f\u{a7}k\u{a7}a\u{a7}b";
const NAME_PREFIX: &str = "           ";
const SECTION_HEADING: &str = "============";

pub struct WinScreen {
    pub poem: bool,
    lines: Vec<Text>,
    centered: HashSet<usize>,
    total_scroll_length: i32,
    scroll: f32,
    unmodified_scroll_speed: f32,
    /// Space (here: any key held) speeds it up, the up key scrolls back
    pub speedup: bool,
    pub back: bool,
}

impl WinScreen {
    /// The poem (when `poem`), the credits, then the post-credits text.
    pub fn new(poem: bool, root: &Path, player: &str, atlas: &HudAtlas) -> Self {
        let mut s = Self {
            poem,
            lines: Vec::new(),
            centered: HashSet::new(),
            total_scroll_length: 0,
            scroll: 0.0,
            unmodified_scroll_speed: if poem { 0.5 } else { 0.75 },
            speedup: false,
            back: false,
        };
        let texts = root.join("assets/minecraft/texts");
        let read = |name: &str| std::fs::read_to_string(texts.join(name)).or_else(|_| std::fs::read_to_string(texts.join(format!("{name}.tns")))).ok();
        if poem && let Some(t) = read("end.txt") {
            s.add_poem_file(&t, player, atlas);
        }
        if let Some(t) = read("credits.json")
            && let Ok(json) = serde_json::from_str::<serde_json::Value>(&t)
        {
            s.add_credits_file(&json);
        }
        if poem && let Some(t) = read("postcredits.txt") {
            s.add_poem_file(&t, player, atlas);
        }
        s.total_scroll_length = s.lines.len() as i32 * 12;
        s
    }

    /// `addPoemFile`: the player's name in, the hidden names scrambled (3 to
    /// 6 characters), wrapped at 256 pixels, an empty line after each; 8
    /// more at the end.
    fn add_poem_file(&mut self, file: &str, player: &str, atlas: &HudAtlas) {
        let mut random = LegacyRandom::new(8124371);
        let mut lines: Vec<&str> = file.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
        if file.ends_with('\n') {
            lines.pop();
        }
        for line in lines.iter().flat_map(|l| l.split('\r')) {
            let mut line = line.replace("PLAYERNAME", player);
            while let Some(pos) = line.find(OBFUSCATE_TOKEN) {
                let n = random.next_int_bound(4).unwrap_or(0) as usize + 3;
                line = format!("{}\u{a7}f\u{a7}k{}{}", &line[..pos], &"XXXXXXXX"[..n], &line[pos + OBFUSCATE_TOKEN.len()..]);
            }
            let t = Text::legacy(&line);
            self.lines.extend(atlas.font.split_lines(&t, 256.0).into_iter().map(|(t, _)| t));
            self.lines.push(Text::empty());
        }
        for _ in 0..8 {
            self.lines.push(Text::empty());
        }
    }

    /// `addCreditsFile`: each section's heading, its disciplines, their
    /// titles with the names under them.
    fn add_credits_file(&mut self, json: &serde_json::Value) {
        let colored = |s: &str, c: u32| Text::styled(s, Style::color(c));
        for section in json.as_array().into_iter().flatten() {
            let name = section["section"].as_str().unwrap_or_default();
            self.line(colored(SECTION_HEADING, text::WHITE), true);
            self.line(colored(name, text::YELLOW), true);
            self.line(colored(SECTION_HEADING, text::WHITE), true);
            self.lines.push(Text::empty());
            self.lines.push(Text::empty());
            for discipline in section["disciplines"].as_array().into_iter().flatten() {
                let name = discipline["discipline"].as_str().unwrap_or_default();
                if !name.is_empty() {
                    self.line(colored(name, text::YELLOW), true);
                    self.lines.push(Text::empty());
                    self.lines.push(Text::empty());
                }
                for title in discipline["titles"].as_array().into_iter().flatten() {
                    self.line(colored(title["title"].as_str().unwrap_or_default(), text::GRAY), false);
                    for n in title["names"].as_array().into_iter().flatten() {
                        self.line(colored(&format!("{NAME_PREFIX}{}", n.as_str().unwrap_or_default()), text::WHITE), false);
                    }
                    self.lines.push(Text::empty());
                    self.lines.push(Text::empty());
                }
            }
        }
    }
    fn line(&mut self, t: Text, centered: bool) {
        if centered {
            self.centered.insert(self.lines.len());
        }
        self.lines.push(t);
    }

    /// `tick`: rolled past the top, done.
    pub fn finished(&self, height: f32) -> bool {
        let h = height as i32;
        self.scroll > (self.total_scroll_length + h + h + 24) as f32
    }
    /// Stay `scroll` pixels in (pictures).
    pub fn hold(&mut self, scroll: f32) {
        self.scroll = scroll;
        self.unmodified_scroll_speed = 0.0;
    }

    /// After `delta_ticks`: the background, then the logo and the lines
    /// scrolled up.
    pub fn draw(&mut self, batch: &mut HudBatch, atlas: &HudAtlas, delta_ticks: f32) {
        let (w, h) = (batch.width, batch.height);
        if self.poem {
            batch.fill(atlas, 0.0, 0.0, w, h, 0xFF00_0000);
        } else {
            // extractMenuBackground: menu_background tiled at 32, scrolled by half
            let v = (self.scroll * 0.5).rem_euclid(32.0);
            let mut y = -v;
            while y < h {
                let mut x = 0.0;
                while x < w {
                    batch.sprite_region(atlas, "gui/menu_background", [x, y, 32.0, 32.0], 32.0, 32.0);
                    x += 32.0;
                }
                y += 32.0;
            }
        }
        let speed = if self.speedup { self.unmodified_scroll_speed * 5.0 } else { self.unmodified_scroll_speed } * if self.back { -1.0 } else { 1.0 };
        self.scroll = (self.scroll + delta_ticks * speed).max(0.0);
        let logo_x = (w / 2.0).floor() - 128.0;
        let logo_y = h + 50.0;
        let y_offs = -self.scroll;
        batch.sprite_region(atlas, "gui/title/minecraft", [logo_x, logo_y + y_offs, 256.0, 44.0], 256.0, 64.0);
        batch.sprite_region(atlas, horizon_render_core::title_edition::SPRITE, [(w / 2.0).floor() - 64.0, logo_y + 44.0 - 7.0 + y_offs, 128.0, 14.0], 128.0, 16.0);
        let mut y_pos = logo_y + 100.0;
        let last = self.lines.len().saturating_sub(1);
        for (i, line) in self.lines.iter().enumerate() {
            let mut shift = y_offs;
            if i == last {
                // the last line stops in the middle of the screen
                let diff = y_pos + y_offs - ((h as i32 / 2) as f32 - 6.0);
                if diff < 0.0 {
                    shift -= diff;
                }
            }
            if y_pos + y_offs + 12.0 + 8.0 > 0.0 && y_pos + y_offs < h {
                let x = if self.centered.contains(&i) { logo_x + 128.0 - (atlas.font.width_text(line) as i32 / 2) as f32 } else { logo_x };
                batch.text_styled(atlas, line, x, y_pos + shift, u32::MAX, true);
            }
            y_pos += 12.0;
        }
    }
}
