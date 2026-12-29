//! Chat and commands (`ChatScreen`, `Commands.performCommand`): T opens the
//! chat, `/` opens it with a slash. A line starting with `/` is parsed by
//! Horizon's vanilla command tree (horizon-command: the same syntax, the same
//! error messages, selectors and `~ ^` coordinates) and run here for what the
//! calculator has: the player, the mobs, the blocks, the inventory.
//!
//! The parser and its registry lists are built when the chat opens and freed
//! when it closes (a few hundred KB, only while typing).
use crate::interact::Interact;
use crate::player::Player;
use crate::scene::SectionMesh;
use crate::worlds::{GameMode, Level};
use horizon_client_core::registries::Registries;
use horizon_motion_core::command::args::{Arg, Coordinates, GameMode as CmdMode, Selector, Sort};
use horizon_motion_core::command::{Context, Dispatcher, vanilla};
use horizon_render_core::text::Text;

/// Red, white and grey lines (`ChatFormatting`).
pub const WHITE: u32 = 0xFFFF_FFFF;
pub const RED: u32 = 0xFF55_55FF;
pub const GRAY: u32 = 0xFFAA_AAAA;

/// The chat: what's typed, the lines shown (text, colour, ticks shown).
#[derive(Default)]
pub struct Chat {
    pub open: bool,
    pub input: String,
    /// the caret, a byte index into `input`
    cursor: usize,
    pub lines: Vec<(String, u32, u32)>,
    /// sent lines, newest last (up arrow)
    history: Vec<String>,
    browsing: Option<usize>,
    /// what was being typed before walking the history
    draft: String,
    parser: Option<Box<(Dispatcher, Registries)>>,
    /// `CommandSuggestions`: what fits at the caret (shown while typing a
    /// command), the part of `input` they replace, the one Tab takes next
    suggestions: Vec<String>,
    range: (usize, usize),
    selected: usize,
    /// Tab was the last key: the next Tab cycles to the next suggestion
    cycling: bool,
    /// multiplayer: the lines sent, for the server (None: commands run here)
    pub to_server: Option<Vec<String>>,
}

/// What a command changed that the game loop takes care of.
#[derive(Default)]
pub struct Done {
    /// the game mode changed (creative, spectator...)
    pub mode: bool,
    /// the player moved far: the land around streams in
    pub moved: bool,
}

/// What a command reaches.
pub struct Ctx<'a> {
    pub player: &'a mut Player,
    pub inter: &'a mut Interact,
    pub meshes: &'a mut Vec<SectionMesh>,
    pub level: &'a mut Level,
    pub nether: bool,
}

fn tr(key: &str, args: &[String]) -> String {
    let args: Vec<Text> = args.iter().map(|a| Text::literal(a.clone())).collect();
    Text::translate(key, &args).plain()
}

type R<T> = Result<T, String>;

impl Chat {
    /// `ChatScreen` opened (`with` = "/" for the slash key).
    pub fn open(&mut self, with: &str, inter: &Interact, player: &Player, commands: bool) {
        self.open = true;
        self.input = with.to_string();
        self.cursor = self.input.len();
        self.browsing = None;
        if self.parser.is_none() {
            self.parser = Some(Box::new((vanilla::build(), registries(inter, player, commands))));
        }
        self.suggest();
    }

    pub fn close(&mut self) {
        self.open = false;
        self.input.clear();
        self.cursor = 0;
        self.parser = None;
        self.suggestions.clear();
        self.cycling = false;
    }

    pub fn say(&mut self, text: String, colour: u32) {
        self.lines.push((text, colour, 0));
        if self.lines.len() > 50 {
            self.lines.remove(0);
        }
    }

    /// A tick: lines fade after 10 s (`ChatComponent`: 200 ticks).
    pub fn tick(&mut self) {
        for l in &mut self.lines {
            l.2 = l.2.saturating_add(1);
        }
    }

    /// The caret and the suggestions shown (tests).
    pub fn state(&self) -> (usize, &[String], usize) {
        (self.cursor, &self.suggestions, self.selected)
    }

    /// `CommandSuggestions.updateCommandInfo`: the completions for the
    /// command at the caret (the client's tree: what the player may use).
    fn suggest(&mut self) {
        self.suggestions.clear();
        self.selected = 0;
        let Some(parser) = self.parser.as_ref() else { return };
        if !self.input.starts_with('/') || self.cursor == 0 {
            return;
        }
        let (dispatcher, reg) = (&parser.0, &parser.1);
        let command = &self.input[1..];
        let parse = dispatcher.parse(command, reg);
        let (range, list) = dispatcher.client_suggestions(&parse, self.cursor - 1, reg);
        // nothing to add: the word is already complete as typed
        let typed = &command[range.0.min(command.len())..range.1.min(command.len())];
        self.suggestions = list.into_iter().map(|s| s.text).filter(|t| t != typed).collect();
        self.range = (range.0 + 1, range.1 + 1);
    }

    /// Tab: the selected suggestion in place of what it completes; Tab
    /// again takes the next one (`CommandSuggestions.SuggestionsList.cycle`).
    fn complete(&mut self) {
        if self.suggestions.is_empty() {
            return;
        }
        if self.cycling {
            self.selected = (self.selected + 1) % self.suggestions.len();
        }
        let text = self.suggestions[self.selected].clone();
        let (start, end) = (self.range.0.min(self.input.len()), self.range.1.min(self.input.len()));
        self.input.replace_range(start..end, &text);
        self.range.1 = start + text.len();
        self.cursor = self.range.1;
        self.cycling = true;
    }

    /// The keys while the chat is open: typing at the caret, delete, left
    /// and right move the caret, up and down walk the sent lines, Tab takes
    /// a suggestion, Enter sends, Esc closes. Returns what a command changed.
    pub fn input(&mut self, nav: &crate::menu::Nav, ctx: &mut Ctx) -> Done {
        let mut done = Done::default();
        let mut edited = false;
        for &c in &nav.text {
            if c == '\u{8}' {
                if let Some((i, _)) = self.input[..self.cursor].char_indices().next_back() {
                    self.input.remove(i);
                    self.cursor = i;
                }
            } else if self.input.chars().count() < 256 {
                self.input.insert(self.cursor, c);
                self.cursor += c.len_utf8();
            }
            edited = true;
        }
        // the arrows (W A S D and 2 4 6 8 also mean them, but type a letter:
        // only when nothing was typed this frame)
        let arrows = nav.text.is_empty();
        if arrows && nav.left {
            self.cursor = self.input[..self.cursor].char_indices().next_back().map_or(0, |(i, _)| i);
            edited = true;
        }
        if arrows && nav.right {
            self.cursor = self.input[self.cursor..].chars().next().map_or(self.cursor, |c| self.cursor + c.len_utf8());
            edited = true;
        }
        if arrows && nav.up && !self.history.is_empty() {
            if self.browsing.is_none() {
                self.draft = self.input.clone();
            }
            let i = self.browsing.map_or(self.history.len() - 1, |i| i.saturating_sub(1));
            self.browsing = Some(i);
            self.input = self.history[i].clone();
            self.cursor = self.input.len();
            edited = true;
        }
        if arrows && nav.down && let Some(i) = self.browsing {
            if i + 1 < self.history.len() {
                self.browsing = Some(i + 1);
                self.input = self.history[i + 1].clone();
            } else {
                self.browsing = None;
                self.input = std::mem::take(&mut self.draft);
            }
            self.cursor = self.input.len();
            edited = true;
        }
        if nav.tab {
            self.complete();
        } else if edited {
            self.cycling = false;
            self.suggest();
        }
        if nav.back {
            self.close();
            return done;
        }
        if nav.enter {
            let line = self.input.trim().to_string();
            if !line.is_empty() {
                if self.history.last() != Some(&line) {
                    self.history.push(line.clone());
                }
                if let Some(out) = self.to_server.as_mut() {
                    // multiplayer: messages and commands are the server's (it echoes them back)
                    out.push(line);
                } else if let Some(cmd) = line.strip_prefix('/') {
                    done = self.run(cmd, ctx);
                } else {
                    // `<Player> message`
                    self.say(format!("<Player> {line}"), WHITE);
                }
            }
            self.close();
        }
        done
    }

    /// `Commands.performCommand`: parse, then run, failures in red.
    pub fn run(&mut self, command: &str, ctx: &mut Ctx) -> Done {
        let mut done = Done::default();
        let parsed = self.parser.get_or_insert_with(|| Box::new((vanilla::build(), registries(ctx.inter, ctx.player, ctx.level.commands))));
        let (dispatcher, reg) = (&parsed.0, &parsed.1);
        let parse = dispatcher.parse(command, reg);
        let result = match parse.executable() {
            Err(e) => {
                let mut out = vec![(e.message.plain(), RED)];
                if let Some(input) = &e.input {
                    // CommandSyntaxException's context: "...text<--[HERE]"
                    let cursor = e.cursor.min(input.len());
                    let start = (0..=cursor.saturating_sub(10)).rev().find(|&i| input.is_char_boundary(i)).unwrap_or(0);
                    let here = Text::translate("command.context.here", &[]).plain();
                    out.push((format!("{}{}{}{here}", if cursor > 10 { "..." } else { "" }, &input[start..cursor], &input[cursor..]), GRAY));
                }
                for (l, c) in out {
                    self.say(l, c);
                }
                return done;
            }
            Ok((context, id)) => {
                let context = context.clone();
                execute(id, &context, ctx, &mut done)
            }
        };
        match result {
            Ok(lines) => {
                for l in lines {
                    self.say(l, WHITE);
                }
            }
            Err(e) => self.say(e, RED),
        }
        done
    }

    /// The chat over the game (`ChatComponent.render` + `ChatScreen`): the
    /// lines above the hotbar (all of the last 10 while typing, else those
    /// younger than 10 s, fading), the input box at the bottom.
    pub fn draw(&self, gui: &crate::gui::Gui, batch: &mut horizon_render_core::hud::HudBatch) {
        use horizon_render_core::hud::{HudBatch, rgba};
        let atlas = &gui.atlas;
        let (w, h) = (batch.width, batch.height);
        let width = (w - 8.0).min(320.0);
        let mut rows: Vec<(String, u32, f32)> = Vec::new();
        for (text, colour, age) in self.lines.iter().rev() {
            let alpha = if self.open {
                1.0
            } else if *age >= 200 {
                continue;
            } else {
                // `ChatComponent.getTimeFactor`
                let t = (1.0 - *age as f32 / 200.0) * 10.0;
                (t.clamp(0.0, 1.0)).powi(2)
            };
            let mut wrapped = wrap(atlas, text, width - 4.0);
            wrapped.reverse();
            for line in wrapped {
                rows.push((line, *colour, alpha));
            }
            if rows.len() >= 10 {
                break;
            }
        }
        rows.truncate(10);
        let bottom = h - 40.0;
        for (i, (line, colour, alpha)) in rows.iter().enumerate() {
            let y = bottom - 9.0 * (i as f32 + 1.0);
            batch.fill(atlas, 2.0, y, width, 9.0, rgba(0, 0, 0, (128.0 * alpha) as u8));
            let a = ((255.0 * alpha) as u32).max(4) << 24;
            batch.text(atlas, line, 4.0, y + 1.0, (colour & 0x00FF_FFFF) | a, true);
        }
        if !self.open {
            return;
        }
        batch.fill(atlas, 2.0, h - 14.0, w - 4.0, 12.0, rgba(0, 0, 0, 128));
        // the part of a long line around the caret
        let room = w - 14.0;
        let mut start = 0;
        while start < self.cursor && HudBatch::text_width(atlas, &self.input[start..self.cursor]) > room {
            start += self.input[start..].chars().next().map_or(1, char::len_utf8);
        }
        let mut end = self.input.len();
        while end > self.cursor && HudBatch::text_width(atlas, &self.input[start..end]) > room {
            end = self.input[..end].char_indices().next_back().map_or(self.cursor, |(i, _)| i).max(self.cursor);
        }
        let shown = &self.input[start..end];
        let x0 = 4.0;
        batch.text(atlas, shown, x0, h - 12.0, rgba(224, 224, 224, 255), true);
        // the rest of the first suggestion, in grey after the caret at the end
        // (`CommandSuggestions`' suggestion hint)
        if !self.cycling
            && self.cursor == self.input.len()
            && let Some(first) = self.suggestions.first()
        {
            let typed = &self.input[self.range.0.min(self.input.len())..self.range.1.min(self.input.len())];
            if let Some(rest) = first.strip_prefix(typed) {
                batch.text(atlas, rest, x0 + HudBatch::text_width(atlas, shown), h - 12.0, rgba(128, 128, 128, 255), true);
            }
        }
        // the caret: `_` at the end, `|` inside (`EditBox`), blinking
        let millis = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        if (millis / 300) % 2 == 0 {
            let cx = x0 + HudBatch::text_width(atlas, &self.input[start..self.cursor]);
            if self.cursor == self.input.len() {
                batch.text(atlas, "_", cx, h - 12.0, rgba(224, 224, 224, 255), true);
            } else {
                batch.fill(atlas, cx, h - 13.0, 1.0, 10.0, rgba(208, 208, 208, 255));
            }
        }
        // the suggestions above the box (`SuggestionsList`): at most 10, the
        // one Tab takes in yellow
        if !self.suggestions.is_empty() {
            let n = self.suggestions.len().min(10);
            let first = if self.selected >= n { self.selected + 1 - n } else { 0 };
            let list = &self.suggestions[first..first + n];
            let width = list.iter().map(|t| HudBatch::text_width(atlas, t)).fold(0.0f32, f32::max) + 2.0;
            let anchor = self.range.0.clamp(start, self.input.len());
            let x = (x0 + HudBatch::text_width(atlas, &self.input[start..anchor]) - 1.0).min(w - width - 1.0).max(0.0);
            let top = h - 15.0 - 12.0 * n as f32;
            batch.fill(atlas, x, top, width, 12.0 * n as f32, rgba(0, 0, 0, 208));
            for (i, t) in list.iter().enumerate() {
                let colour = if first + i == self.selected { rgba(255, 255, 0, 255) } else { rgba(170, 170, 170, 255) };
                batch.text(atlas, t, x + 1.0, top + 2.0 + 12.0 * i as f32, colour, true);
            }
            if self.suggestions.len() > n {
                batch.text(atlas, "...", x + 1.0, top - 9.0, rgba(170, 170, 170, 255), true);
            }
        }
    }
}

/// A line cut to `width` pixels at spaces (`ComponentRenderUtils.wrapComponents`).
fn wrap(atlas: &horizon_render_core::hud::HudAtlas, text: &str, width: f32) -> Vec<String> {
    use horizon_render_core::hud::HudBatch;
    let mut out = Vec::new();
    let mut line = String::new();
    for word in text.split(' ') {
        let candidate = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
        if HudBatch::text_width(atlas, &candidate) <= width || line.is_empty() {
            line = candidate;
        } else {
            out.push(std::mem::take(&mut line));
            line = word.to_string();
        }
    }
    out.push(line);
    out
}

/// What the parser checks arguments against: the items, blocks (with their
/// properties), mobs, effects and enchantments the calculator has.
/// `commands` false: permission 0, as a world without cheats.
fn registries(inter: &Interact, player: &Player, commands: bool) -> Registries {
    let mut r = Registries { permission: if commands { 4 } else { 0 }, ..Default::default() };
    r.items = inter.db.items.iter().map(|i| i.id.to_string()).collect();
    let reg = player.registry();
    for i in 0..reg.len() as u32 {
        let Some(s) = reg.state(horizon_world::registry::BlockStateId(i)) else { continue };
        let entry = r.blocks.entry(s.name.as_str().to_string()).or_default();
        for (k, v) in s.properties.iter() {
            match entry.iter_mut().find(|(p, _)| p == k.as_str()) {
                Some((_, values)) => {
                    if !values.iter().any(|x| x == v.as_str()) {
                        values.push(v.as_str().to_string());
                    }
                }
                None => entry.push((k.as_str().to_string(), vec![v.as_str().to_string()])),
            }
        }
    }
    if let Some(m) = inter.mobs.as_ref() {
        r.entity_types = m.types.list.iter().map(|t| t.id.clone()).collect();
        r.entity_types.push("minecraft:player".into());
        r.summonable = m.types.list.iter().map(|t| t.id.clone()).collect();
    }
    r.effects = horizon_client_core::potions::EFFECTS.iter().map(|e| format!("minecraft:{}", e.id)).collect();
    r.enchantments = inter.db.enchant_names.order.clone();
    r.dimensions = vec!["minecraft:overworld".into(), "minecraft:the_nether".into(), "minecraft:the_end".into()];
    r.players = vec!["Player".into()];
    r
}

/// A target of a selector: the player or a mob (by id).
#[derive(Clone, Copy, PartialEq)]
enum Target {
    Player,
    Mob(u32),
}

fn name_of(t: Target, ctx: &Ctx) -> String {
    match t {
        Target::Player => "Player".into(),
        Target::Mob(id) => ctx
            .inter
            .mobs
            .as_ref()
            .and_then(|m| m.list.iter().find(|x| x.id == id))
            .map(|m| entity_name(&m.kind.id))
            .unwrap_or_default(),
    }
}

fn entity_name(id: &str) -> String {
    let short = id.trim_start_matches("minecraft:");
    horizon_render_core::lang::get_or(&format!("entity.minecraft.{short}"), short)
}

fn item_name(id: &str) -> String {
    let short = id.trim_start_matches("minecraft:");
    let block = horizon_render_core::lang::get_or(&format!("block.minecraft.{short}"), short);
    horizon_render_core::lang::get_or(&format!("item.minecraft.{short}"), &block)
}

fn feet(ctx: &Ctx) -> [f64; 3] {
    let p = ctx.player.motion.position;
    [p.x, p.y, p.z]
}

fn rot(ctx: &Ctx) -> [f32; 2] {
    [ctx.player.motion.yaw, ctx.player.motion.pitch]
}

fn int(c: &Context, name: &str) -> Option<i32> {
    match c.get(name) {
        Some(Arg::Int(v)) => Some(*v),
        _ => None,
    }
}

fn coords(c: &Context, name: &str) -> Option<Coordinates> {
    match c.get(name) {
        Some(Arg::Coords(x)) => Some(x.clone()),
        _ => None,
    }
}

fn position(c: &Context, name: &str, ctx: &Ctx) -> Option<[f64; 3]> {
    coords(c, name).map(|x| x.position(feet(ctx), rot(ctx)))
}

/// `BlockPosArgument.getLoadedBlockPos`.
fn block_pos(c: &Context, name: &str, ctx: &Ctx) -> R<[i32; 3]> {
    let p = position(c, name, ctx).ok_or_else(|| tr("argument.pos.missing.int", &[]))?;
    let p = p.map(|v| v.floor() as i32);
    if !ctx.player.world.loaded(p[0], p[2]) {
        return Err(tr("argument.pos.unloaded", &[]));
    }
    let (lo, hi) = if ctx.nether { (0, 256) } else { (-64, 320) };
    if p[1] < lo || p[1] >= hi {
        return Err(tr("argument.pos.outofworld", &[]));
    }
    Ok(p)
}

/// `EntitySelector.findEntities` for what is here: the player and the mobs.
fn targets(c: &Context, name: &str, ctx: &Ctx, players_only: bool) -> R<Vec<Target>> {
    let Some(Arg::Entity(sel)) = c.get(name) else {
        return Ok(vec![Target::Player]);
    };
    let found = select(sel, ctx, players_only);
    if found.is_empty() {
        return Err(tr(if players_only { "argument.entity.notfound.player" } else { "argument.entity.notfound.entity" }, &[]));
    }
    Ok(found)
}

fn select(sel: &Selector, ctx: &Ctx, players_only: bool) -> Vec<Target> {
    if let Some(n) = &sel.player_name {
        return if n.eq_ignore_ascii_case("Player") { vec![Target::Player] } else { Vec::new() };
    }
    if sel.kind == 's' {
        return vec![Target::Player];
    }
    let origin = [sel.pos[0].unwrap_or(feet(ctx)[0]), sel.pos[1].unwrap_or(feet(ctx)[1]), sel.pos[2].unwrap_or(feet(ctx)[2])];
    let type_ok = |id: &str| {
        sel.types.iter().all(|(t, negated)| {
            let t = if t.contains(':') { t.clone() } else { format!("minecraft:{t}") };
            (t == id) != *negated
        })
    };
    let in_range = |p: [f64; 3]| {
        let d = ((p[0] - origin[0]).powi(2) + (p[1] - origin[1]).powi(2) + (p[2] - origin[2]).powi(2)).sqrt();
        sel.distance.is_none_or(|(lo, hi)| lo.is_none_or(|l| d >= l) && hi.is_none_or(|h| d <= h))
    };
    let mut found: Vec<(Target, f64)> = Vec::new();
    let me = feet(ctx);
    if type_ok("minecraft:player") && in_range(me) {
        found.push((Target::Player, (me[0] - origin[0]).powi(2) + (me[1] - origin[1]).powi(2) + (me[2] - origin[2]).powi(2)));
    }
    if sel.include_entities && !players_only && let Some(m) = ctx.inter.mobs.as_ref() {
        for mob in m.list.iter().filter(|m| m.alive()) {
            let p = [mob.position.x, mob.position.y, mob.position.z];
            if type_ok(&mob.kind.id) && in_range(p) {
                found.push((Target::Mob(mob.id), (p[0] - origin[0]).powi(2) + (p[1] - origin[1]).powi(2) + (p[2] - origin[2]).powi(2)));
            }
        }
    }
    match sel.sort {
        Sort::Nearest => found.sort_by(|a, b| a.1.total_cmp(&b.1)),
        Sort::Furthest => found.sort_by(|a, b| b.1.total_cmp(&a.1)),
        _ => {}
    }
    // @p and @n: the nearest
    if matches!(sel.kind, 'p' | 'n') && sel.sort == Sort::Arbitrary {
        found.sort_by(|a, b| a.1.total_cmp(&b.1));
    }
    found.truncate(sel.limit.max(1));
    found.into_iter().map(|f| f.0).collect()
}

/// A block argument as a state (`BlockStateParser` + the registry).
fn block_state(c: &Context, name: &str, ctx: &Ctx) -> R<u32> {
    let Some(Arg::Block(b)) = c.get(name) else {
        return Err(tr("argument.block.id.invalid", &[String::new()]));
    };
    let reg = ctx.player.registry();
    let base = reg.default_state(&b.id).ok_or_else(|| tr("argument.block.id.invalid", &[b.id.clone()]))?;
    if b.properties.is_empty() {
        return Ok(base.0);
    }
    let mut s = reg.state(base).cloned().ok_or_else(|| tr("argument.block.id.invalid", &[b.id.clone()]))?;
    for (k, v) in &b.properties {
        s.properties.insert(k.as_str().into(), v.as_str().into());
    }
    reg.id(&s).map(|i| i.0).ok_or_else(|| tr("argument.block.property.invalid", &[b.id.clone(), String::new(), String::new()]))
}

const DIFFICULTIES: [&str; 4] = ["peaceful", "easy", "normal", "hard"];

fn execute(id: &str, c: &Context, ctx: &mut Ctx, done: &mut Done) -> R<Vec<String>> {
    match id {
        "help" => Ok(vec![
            "Commands on the calculator:".into(),
            "/give /tp /gamemode /kill /summon /effect /setblock /fill".into(),
            "/xp /clear /difficulty /time /seed /say /me /help".into(),
            "Keys: / divide, ~ EE, ^ power, @ ?!, [ ] shift+( ), _ shift+(-)".into(),
        ]),
        "gamemode" => {
            let Some(Arg::GameMode(mode)) = c.get("gamemode").cloned() else { return Ok(vec![]) };
            targets(c, "target", ctx, true)?;
            let new = match mode {
                CmdMode::Creative => GameMode::Creative,
                CmdMode::Spectator => GameMode::Spectator,
                CmdMode::Survival | CmdMode::Adventure => GameMode::Survival,
            };
            let name = Text::translate(&format!("gameMode.{}", mode.name()), &[]).plain();
            if ctx.level.mode == new {
                return Ok(vec![]);
            }
            ctx.level.mode = new;
            done.mode = true;
            Ok(vec![tr("commands.gamemode.success.self", &[name])])
        }
        "give" => {
            let Some(Arg::Item(item)) = c.get("item").cloned() else { return Ok(vec![]) };
            let count = int(c, "count").unwrap_or(1).max(1);
            let who = targets(c, "targets", ctx, true)?;
            let Some(i) = ctx.inter.db.item(&item.id) else {
                return Err(tr("argument.item.id.invalid", &[item.id.clone()]));
            };
            let max = i32::from(ctx.inter.db.max(i));
            if count > max * 100 {
                return Err(tr("commands.give.failed.toomanyitems", &[(max * 100).to_string(), item_name(&item.id)]));
            }
            let mut left = count;
            while left > 0 {
                let n = left.min(max);
                left -= n;
                let stack = crate::items::Stack::new(i, n as u8);
                if let Some(rest) = ctx.inter.inv.add(&ctx.inter.db, stack)
                    && let Some(d) = ctx.inter.drops.as_mut()
                {
                    // inventory full: thrown from the eyes
                    d.throw(ctx.player.eye(), ctx.player.motion.yaw, ctx.player.motion.pitch, ctx.inter.db.stack(rest));
                }
            }
            Ok(vec![if who.len() == 1 {
                tr("commands.give.success.single", &[count.to_string(), format!("[{}]", item_name(&item.id)), "Player".into()])
            } else {
                tr("commands.give.success.multiple", &[count.to_string(), format!("[{}]", item_name(&item.id)), who.len().to_string()])
            }])
        }
        "teleport.location" | "teleport.targets.location" | "teleport.destination" | "teleport.targets.destination" => {
            let who = if id.starts_with("teleport.targets") { targets(c, "targets", ctx, false)? } else { vec![Target::Player] };
            let (to, dest_name) = if id.ends_with("destination") {
                let d = targets(c, "destination", ctx, false)?[0];
                let p = match d {
                    Target::Player => feet(ctx),
                    Target::Mob(m) => ctx.inter.mobs.as_ref().and_then(|ms| ms.list.iter().find(|x| x.id == m)).map_or(feet(ctx), |m| [m.position.x, m.position.y, m.position.z]),
                };
                (p, Some(name_of(d, ctx)))
            } else {
                (position(c, "location", ctx).unwrap_or(feet(ctx)), None)
            };
            if !(-30_000_000.0..30_000_000.0).contains(&to[0]) || !(-30_000_000.0..30_000_000.0).contains(&to[2]) || !(-20_000_000.0..20_000_000.0).contains(&to[1]) {
                return Err(tr("commands.teleport.invalidPosition", &[]));
            }
            let rotation = match c.get("rotation") {
                Some(Arg::Coords(r)) => Some(r.rotation(rot(ctx))),
                _ => None,
            };
            for t in &who {
                match *t {
                    Target::Player => {
                        let m = &mut ctx.player.motion;
                        m.position = horizon_core::geometry::Vec3::new(to[0], to[1], to[2]);
                        m.velocity = horizon_core::geometry::Vec3::ZERO;
                        m.fall_distance = 0.0;
                        if let Some([y, p]) = rotation {
                            m.yaw = y;
                            m.head_yaw = y;
                            m.pitch = p.clamp(-90.0, 90.0);
                        }
                        done.moved = true;
                    }
                    Target::Mob(id) => {
                        if let Some(m) = ctx.inter.mobs.as_mut().and_then(|ms| ms.list.iter_mut().find(|x| x.id == id)) {
                            m.position = horizon_core::geometry::Vec3::new(to[0], to[1], to[2]);
                        }
                    }
                }
            }
            let who_name = if who.len() == 1 { name_of(who[0], ctx) } else { who.len().to_string() };
            Ok(vec![match dest_name {
                Some(d) if who.len() == 1 => tr("commands.teleport.success.entity.single", &[who_name, d]),
                Some(d) => tr("commands.teleport.success.entity.multiple", &[who_name, d]),
                None if who.len() == 1 => tr("commands.teleport.success.location.single", &[who_name, format!("{:.2}", to[0]), format!("{:.2}", to[1]), format!("{:.2}", to[2])]),
                None => tr("commands.teleport.success.location.multiple", &[who_name, format!("{:.2}", to[0]), format!("{:.2}", to[1]), format!("{:.2}", to[2])]),
            }])
        }
        "kill" => {
            let who = if c.get("targets").is_some() { targets(c, "targets", ctx, false)? } else { vec![Target::Player] };
            let names: Vec<String> = who.iter().map(|&t| name_of(t, ctx)).collect();
            for t in &who {
                match *t {
                    // `Entity.kill`: genericKill, past armour and invulnerability
                    Target::Player => {
                        if ctx.level.mode == GameMode::Survival {
                            ctx.player.last_hit = Some(("genericKill".into(), "default".into(), None));
                            let _ = ctx.player.motion.set_health(0.0, false);
                        }
                    }
                    Target::Mob(id) => {
                        if let Some(m) = ctx.inter.mobs.as_mut().and_then(|ms| ms.list.iter_mut().find(|x| x.id == id)) {
                            m.health = 0.0;
                        }
                    }
                }
            }
            Ok(vec![if who.len() == 1 { tr("commands.kill.success.single", &[names[0].clone()]) } else { tr("commands.kill.success.multiple", &[who.len().to_string()]) }])
        }
        "summon" => {
            let Some(Arg::Resource(kind)) = c.get("entity").cloned() else { return Ok(vec![]) };
            if matches!(kind.as_str(), "minecraft:player" | "minecraft:fishing_bobber") {
                return Err(tr("entity.not_summonable", &[kind]));
            }
            let at = position(c, "pos", ctx).unwrap_or(feet(ctx));
            if ctx.level.difficulty == 0 && ctx.inter.mobs.as_ref().and_then(|m| m.types.by_id.get(&kind).map(|&i| m.types.list[i].category == "monster")).unwrap_or(false) {
                return Err(tr("commands.summon.failed.peaceful", &[]));
            }
            let spawned = ctx.inter.with_mobs(ctx.player, |m, env| {
                let facts = m.biome_facts(&env.player.world, env.biomes, at[0] as i32, at[1] as i32, at[2] as i32);
                let id = m.spawn_from_egg(&kind, at, &facts)?;
                // `/summon` mobs stay (`setPersistenceRequired` isn't called,
                // but a summoned mob isn't a natural spawn either)
                if let Some(x) = m.list.iter_mut().find(|x| x.id == id) {
                    x.persistent = true;
                }
                Some(id)
            });
            match spawned.flatten() {
                Some(_) => Ok(vec![tr("commands.summon.success", &[entity_name(&kind)])]),
                None => Err(tr("commands.summon.failed", &[])),
            }
        }
        "effect.give" => {
            let Some(Arg::Resource(effect)) = c.get("effect").cloned() else { return Ok(vec![]) };
            let Some(def) = horizon_client_core::potions::effect(&effect) else {
                return Err(tr("argument.resource.not_found", &[effect, "minecraft:mob_effect".into()]));
            };
            let seconds = if c.has("infinite") { Some(-1) } else { int(c, "seconds") };
            let amplifier = int(c, "amplifier").unwrap_or(0);
            let particles = !matches!(c.get("hideParticles"), Some(Arg::Bool(true)));
            let duration = match seconds {
                Some(s) if def.instant => s,
                Some(-1) => -1,
                Some(s) => s * 20,
                None if def.instant => 1,
                None => 600,
            };
            let who = if c.get("targets").is_some() { targets(c, "targets", ctx, false)? } else { vec![Target::Player] };
            let mut changed = 0;
            for t in &who {
                match *t {
                    Target::Player => {
                        let mut e = horizon_motion_core::effects::EffectInstance::new(def.id, duration, amplifier);
                        e.visible = particles;
                        if ctx.inter.potions.add_effect(ctx.player, e) {
                            changed += 1;
                        }
                    }
                    Target::Mob(id) => {
                        if let Some(m) = ctx.inter.mobs.as_mut().and_then(|ms| ms.list.iter_mut().find(|x| x.id == id)) {
                            // the namespaced id, once per effect (a static string the mob keeps)
                            let id: &'static str = Box::leak(format!("minecraft:{}", def.id).into_boxed_str());
                            m.add_effect_with(id, duration, amplifier, false, particles);
                            changed += 1;
                        }
                    }
                }
            }
            if changed == 0 {
                return Err(tr("commands.effect.give.failed", &[]));
            }
            let name = horizon_render_core::lang::get_or(&format!("effect.minecraft.{}", def.id), def.id);
            Ok(vec![if who.len() == 1 {
                tr("commands.effect.give.success.single", &[name, name_of(who[0], ctx), (duration / 20).to_string()])
            } else {
                tr("commands.effect.give.success.multiple", &[name, who.len().to_string(), (duration / 20).to_string()])
            }])
        }
        "effect.clear" => {
            let saved = ctx.inter.potions.saved();
            if saved.is_empty() {
                return Err(tr("commands.effect.clear.everything.failed", &[]));
            }
            let keep: Vec<_> = match c.get("effect") {
                Some(Arg::Resource(e)) => {
                    let short = e.trim_start_matches("minecraft:").to_string();
                    if !saved.iter().any(|s| s.0 == short) {
                        return Err(tr("commands.effect.clear.specific.failed", &[]));
                    }
                    saved.into_iter().filter(|s| s.0 != short).collect()
                }
                _ => Vec::new(),
            };
            ctx.inter.potions.load(ctx.player, &keep);
            Ok(vec![tr("commands.effect.clear.everything.success.single", &["Player".into()])])
        }
        "setblock" => {
            let pos = block_pos(c, "pos", ctx)?;
            let state = block_state(c, "block", ctx)?;
            let current = ctx.player.world.block(pos[0], pos[1], pos[2]).0;
            let air = ctx.player.default_state("minecraft:air").unwrap_or(0);
            if c.has("keep") && current != air {
                return Err(tr("commands.setblock.failed", &[]));
            }
            if current == state || ctx.inter.set_blocks(ctx.player, ctx.meshes, &[(pos, state)]) == 0 {
                return Err(tr("commands.setblock.failed", &[]));
            }
            Ok(vec![tr("commands.setblock.success", &[pos[0].to_string(), pos[1].to_string(), pos[2].to_string()])])
        }
        "fill" => {
            let a = block_pos(c, "from", ctx)?;
            let b = block_pos(c, "to", ctx)?;
            let state = block_state(c, "block", ctx)?;
            let min = [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2])];
            let max = [a[0].max(b[0]), a[1].max(b[1]), a[2].max(b[2])];
            let area: i64 = (0..3).map(|i| i64::from(max[i] - min[i] + 1)).product();
            // `max_block_modifications` (32768)
            if area > 32768 {
                return Err(tr("commands.fill.toobig", &["32768".into(), area.to_string()]));
            }
            let air = ctx.player.default_state("minecraft:air").unwrap_or(0);
            let (hollow, outline, keep) = (c.has("hollow"), c.has("outline"), c.has("keep"));
            let mut list = Vec::new();
            for y in min[1]..=max[1] {
                for z in min[2]..=max[2] {
                    for x in min[0]..=max[0] {
                        let current = ctx.player.world.block(x, y, z).0;
                        if keep && current != air {
                            continue;
                        }
                        let edge = x == min[0] || x == max[0] || y == min[1] || y == max[1] || z == min[2] || z == max[2];
                        let target = if (outline || hollow) && !edge {
                            if outline {
                                continue;
                            }
                            air
                        } else {
                            state
                        };
                        if current != target {
                            list.push(([x, y, z], target));
                        }
                    }
                }
            }
            let n = ctx.inter.set_blocks(ctx.player, ctx.meshes, &list);
            if n == 0 {
                return Err(tr("commands.fill.failed", &[]));
            }
            Ok(vec![tr("commands.fill.success", &[n.to_string()])])
        }
        "experience" | "experience.add" | "experience.set" | "experience.query" | "xp" => {
            let levels = c.has("levels");
            let unit = if levels { "levels" } else { "points" };
            let xp = &mut ctx.inter.xp.experience;
            let needed = |level: i32| horizon_motion_core::entities::Experience::needed(level);
            if c.has("query") {
                let v = if levels { xp.level } else { (xp.progress * needed(xp.level) as f32) as i32 };
                return Ok(vec![tr(&format!("commands.experience.query.{unit}"), &["Player".into(), v.to_string()])]);
            }
            let amount = int(c, "amount").unwrap_or(0);
            let add = c.has("add");
            if add {
                if levels {
                    xp.level = (xp.level + amount).max(0);
                    if xp.level == 0 && amount < 0 {
                        xp.progress = 0.0;
                    }
                } else {
                    // `Player.giveExperiencePoints`
                    let mut points = amount;
                    xp.total = (xp.total + points).max(0);
                    while points != 0 {
                        let need = needed(xp.level) as f32;
                        let p = xp.progress + points as f32 / need;
                        if p >= 1.0 {
                            points -= ((1.0 - xp.progress) * need).ceil() as i32;
                            xp.level += 1;
                            xp.progress = 0.0;
                        } else if p < 0.0 {
                            if xp.level == 0 {
                                xp.progress = 0.0;
                                break;
                            }
                            points += (xp.progress * need).ceil() as i32;
                            xp.level -= 1;
                            xp.progress = 1.0;
                        } else {
                            xp.progress = p;
                            break;
                        }
                    }
                }
            } else if levels {
                xp.level = amount.max(0);
            } else {
                let need = needed(xp.level);
                if amount > need - 1 {
                    return Err(tr("commands.experience.set.points.invalid", &[]));
                }
                xp.progress = amount as f32 / need as f32;
            }
            let op = if add { "add" } else { "set" };
            Ok(vec![tr(&format!("commands.experience.{op}.{unit}.success.single"), &[amount.to_string(), "Player".into()])])
        }
        "clear" => {
            let pred = match c.get("item") {
                Some(Arg::Item(i)) => Some(i.id.clone()),
                _ => None,
            };
            let max = int(c, "maxCount").unwrap_or(-1);
            let mut budget = if max < 0 { i32::MAX } else { max };
            let mut removed = 0;
            let db = &ctx.inter.db;
            let inv = &mut ctx.inter.inv;
            let matches = |s: &crate::items::Stack| pred.as_ref().is_none_or(|p| &*db.items[s.item as usize].id == p.as_str());
            let mut take = |slot: &mut Option<crate::items::Stack>| {
                if let Some(s) = slot
                    && matches(s)
                {
                    let n = (i32::from(s.count)).min(budget);
                    removed += i32::from(s.count).min(if max == 0 { i32::MAX } else { n });
                    if max != 0 {
                        budget -= n;
                        if n >= i32::from(s.count) {
                            *slot = None;
                        } else {
                            s.count -= n as u8;
                        }
                    }
                }
            };
            for s in inv.slots.iter_mut() {
                take(s);
            }
            for s in inv.armor.iter_mut() {
                take(s);
            }
            take(&mut inv.offhand);
            if removed == 0 {
                return Err(tr("clear.failed.single", &["Player".into()]));
            }
            let kind = if max == 0 { "test" } else { "success" };
            Ok(vec![tr(&format!("commands.clear.{kind}.single"), &[removed.to_string(), "Player".into()])])
        }
        "difficulty" => {
            let name = |d: u8| Text::translate(&format!("options.difficulty.{}", DIFFICULTIES[d as usize]), &[]).plain();
            let Some(i) = DIFFICULTIES.iter().position(|d| c.has(d)) else {
                return Ok(vec![tr("commands.difficulty.query", &[name(ctx.level.difficulty)])]);
            };
            let i = i as u8;
            if ctx.level.difficulty == i {
                return Err(tr("commands.difficulty.failure", &[name(i)]));
            }
            if ctx.level.hardcore {
                return Err("The difficulty of a hardcore world can't change".into());
            }
            ctx.level.difficulty = i;
            if let Some(m) = ctx.inter.mobs.as_mut() {
                m.difficulty = i;
                if i == 0 {
                    // Peaceful removes the hostile mobs
                    m.list.retain(|x| x.kind.category != "monster");
                }
            }
            Ok(vec![tr("commands.difficulty.success", &[name(i)])])
        }
        "seed" => Ok(vec![tr("commands.seed.success", &[format!("[{}]", ctx.level.seed)])]),
        id if id.starts_with("gamerule") => {
            use crate::rules::{RULES, Value};
            // the rule: the literal the command named
            let Some(rule) = RULES.iter().find(|r| c.has(r.name) || c.has(&format!("minecraft:{}", r.name))) else {
                return Ok(vec![]);
            };
            let current = ctx.inter.rules.get(rule.name).unwrap_or(rule.default);
            let value = match c.get("value") {
                Some(Arg::Bool(b)) => Value::Bool(*b),
                Some(Arg::Int(i)) => Value::Int(*i),
                _ => return Ok(vec![tr("commands.gamerule.query", &[rule.name.to_string(), current.to_string()])]),
            };
            if current == value {
                return Err(tr("commands.gamerule.not_set", &[rule.name.to_string(), value.to_string()]));
            }
            let mut rules = ctx.inter.rules.clone();
            rules.set(rule.name, value);
            ctx.inter.set_rules(rules, ctx.player);
            Ok(vec![tr("commands.gamerule.set", &[rule.name.to_string(), value.to_string()])])
        }
        id if id.starts_with("time.") => {
            if id.starts_with("time.query") {
                return Ok(vec![tr("commands.time.query", &["6000".into()])]);
            }
            Err("The calculator keeps the sun at noon: time of day isn't simulated".into())
        }
        "weather" => Err("There's no weather on the calculator yet".into()),
        "say" => {
            let msg = match c.get("message") {
                Some(Arg::Str(s)) => s.clone(),
                _ => String::new(),
            };
            Ok(vec![format!("[Player] {msg}")])
        }
        "me" => {
            let msg = match c.get("action") {
                Some(Arg::Str(s)) => s.clone(),
                _ => String::new(),
            };
            Ok(vec![format!("* Player {msg}")])
        }
        other => Err(format!("/{} isn't available on the calculator", other.split('.').next().unwrap_or(other))),
    }
}
