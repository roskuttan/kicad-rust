//! A small immediate-mode interface: each frame says what is there, and gets back what was done
//! with it. All sizes are in points; the drawing list is in pixels.

use crate::icons::Icon;
use crate::input::{Button, Cursor, Key, Mods};
use crate::line::Line;
use crate::names;
use crate::text::{Boldness, Cell, Font, Letters, Run};
use crate::theme::{self, Color};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

/// A box in points.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Area {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Area {
        Area { x, y, w, h }
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn inset(self, x: f32, y: f32) -> Area {
        Area::new(self.x + x, self.y + y, (self.w - 2.0 * x).max(0.0), (self.h - 2.0 * y).max(0.0))
    }

    pub fn has(&self, [x, y]: [f32; 2]) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    pub fn overlap(self, o: Area) -> Area {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        let (r, b) = (self.right().min(o.right()), self.bottom().min(o.bottom()));
        Area::new(x, y, (r - x).max(0.0), (b - y).max(0.0))
    }

    /// Takes a strip off the top.
    pub fn cut_top(&mut self, h: f32) -> Area {
        let strip = Area::new(self.x, self.y, self.w, h);
        self.y += h;
        self.h = (self.h - h).max(0.0);
        strip
    }

    /// Takes a strip off the bottom.
    pub fn cut_bottom(&mut self, h: f32) -> Area {
        self.h = (self.h - h).max(0.0);
        Area::new(self.x, self.bottom(), self.w, h)
    }

    /// Takes a strip off the right.
    pub fn cut_right(&mut self, w: f32) -> Area {
        self.w = (self.w - w).max(0.0);
        Area::new(self.right(), self.y, w, self.h)
    }

    /// Takes a strip off the left.
    pub fn cut_left(&mut self, w: f32) -> Area {
        let strip = Area::new(self.x, self.y, w, self.h);
        self.x += w;
        self.w = (self.w - w).max(0.0);
        strip
    }
}

/// One box or letter for the graphics card, in pixels.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Quad {
    pub area: [f32; 4],
    /// Left, top, right, bottom.
    pub clip: [f32; 4],
    /// Corner radius, border width, softness, and 1 for a letter.
    pub form: [f32; 4],
    /// Direction of the x axis, and a letter's place in the shared picture.
    pub turn: [f32; 4],
    pub fill: [f32; 4],
    pub border: [f32; 4],
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TextStyle {
    pub size: f32,
    pub boldness: Boldness,
    pub color: Color,
}

pub const fn text(size: f32, color: Color) -> TextStyle {
    TextStyle { size, boldness: Boldness::Regular, color }
}

impl TextStyle {
    pub const fn medium(self) -> TextStyle {
        TextStyle { boldness: Boldness::Medium, ..self }
    }

    pub const fn semibold(self) -> TextStyle {
        TextStyle { boldness: Boldness::Semibold, ..self }
    }
}

pub type Id = u64;

pub fn id(of: impl Hash) -> Id {
    let mut h = DefaultHasher::new();
    of.hash(&mut h);
    h.finish()
}

/// What happened to a thing on screen.
#[derive(Clone, Copy, Default, Debug)]
pub struct Response {
    pub hovered: bool,
    pub held: bool,
    pub clicked: bool,
}

/// What happened since the last pass.
#[derive(Clone, Default, Debug)]
pub struct Input {
    /// In points. `None` outside the window.
    pub pointer: Option<[f32; 2]>,
    pub pressed: Option<Button>,
    pub released: Option<Button>,
    /// Lists scroll by this many points.
    pub scroll: f32,
    pub keys: Vec<Key>,
    pub text: String,
    pub mods: Mods,
}

pub struct Ui {
    pub letters: Letters,
    pub quads: Vec<Quad>,
    pub input: Input,
    /// Pixels per point.
    pub scale: f32,
    pub cursor: Cursor,
    /// The colour of what one works on. What is active is lit in it.
    pub light: Color,
    clips: Vec<Area>,
    /// What the pressed button started on.
    held: Option<Id>,
    /// Things below a window that wants all attention do not react.
    pub blocked: bool,
    /// The pointer is over the interface, not the board.
    pub covered: bool,
    motions: HashMap<Id, (f32, u32)>,
    scrolls: HashMap<Id, f32>,
    pass: u32,
    dt: f32,
    /// What Enter presses, and everything that can be pressed, from the last pass and this one.
    focus: Option<Id>,
    stops: Vec<(Id, Area)>,
    new_stops: Vec<(Id, Area)>,
    /// Enter was pressed on the focus.
    entered: bool,
    /// Those that slide, and by how much the arrow keys moved the focus.
    sliders: Vec<Id>,
    nudged: f32,
    /// Something still moves, so another frame is needed.
    pub moving: bool,
}

/// How fast small changes of colour and place settle, per second.
const SETTLE: f32 = 22.0;
/// Height of a bar over a name, times the letter size.
const BAR_HEIGHT: f32 = 0.84;
/// Height of a capital letter, times the letter size.
const CAPITALS: f32 = 0.712;

/// The words of a text. A number and its unit are one, so they stay on one line.
fn words(text: &str) -> Vec<String> {
    const UNITS: [&str; 10] = ["mm", "µm", "A", "mA", "V", "W", "Ω", "°C", "ms", "s"];
    let mut all: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let is_unit = UNITS.contains(&word.trim_end_matches(['.', ',', ':', ';', ')']));
        match all.last_mut() {
            Some(last) if is_unit && last.ends_with(|c: char| c.is_ascii_digit()) => {
                last.push(' ');
                last.push_str(word);
            }
            _ => all.push(word.to_owned()),
        }
    }
    all
}

impl Ui {
    pub fn new(letters: Letters) -> Ui {
        Ui {
            letters,
            quads: Vec::new(),
            input: Input::default(),
            scale: 1.0,
            cursor: Cursor::Arrow,
            light: theme::TEXT,
            clips: Vec::new(),
            held: None,
            blocked: false,
            covered: false,
            motions: HashMap::new(),
            scrolls: HashMap::new(),
            pass: 0,
            dt: 0.0,
            focus: None,
            stops: Vec::new(),
            new_stops: Vec::new(),
            entered: false,
            sliders: Vec::new(),
            nudged: 0.0,
            moving: false,
        }
    }

    pub fn begin(&mut self, window: Area, dt: f32) {
        self.quads.clear();
        self.clips.clear();
        self.clips.push(window);
        self.cursor = Cursor::Arrow;
        self.blocked = false;
        self.covered = false;
        self.moving = false;
        self.dt = dt;
        self.pass = self.pass.wrapping_add(1);
    }

    /// Ends a pass: its presses and keys are used up.
    pub fn end(&mut self) {
        if self.input.released == Some(Button::Left) {
            self.held = None;
        }
        if self.input.pressed.is_some() {
            self.focus = None;
        }
        self.stops = std::mem::take(&mut self.new_stops);
        let place = self.stops.iter().find(|s| Some(s.0) == self.focus).map(|s| s.1);
        match place {
            Some(place) => {
                let line = (2.0 * self.scale).round();
                let radius = (theme::SMALL_RADIUS + 1.0) * self.scale;
                let form = [radius, line, 0.0, 0.0];
                let turn = [1.0, 0.0, 0.0, 0.0];
                // Around it, so that no letter is hidden.
                let whole = self.clips.first().copied().unwrap_or_default();
                let area = place.inset(-3.0, -3.0).overlap(whole.inset(1.0, 1.0));
                self.push(area.inset(-1.0, -1.0), form, turn, Color::CLEAR, theme::GROUND);
                self.push(area, form, turn, Color::CLEAR, theme::TEXT);
            }
            None => self.focus = None,
        }
        self.entered = false;
        self.nudged = 0.0;
        let input = &mut self.input;
        input.pressed = None;
        input.released = None;
        input.scroll = 0.0;
        input.keys.clear();
        input.text.clear();
        let pass = self.pass;
        self.motions.retain(|_, (_, seen)| *seen == pass);
    }

    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }

    fn clip(&self) -> Area {
        self.clips.last().copied().unwrap_or_default()
    }

    /// Runs `inside` with everything outside `area` hidden.
    pub fn clipped<R>(&mut self, area: Area, inside: impl FnOnce(&mut Ui) -> R) -> R {
        self.clips.push(self.clip().overlap(area));
        let out = inside(self);
        self.clips.pop();
        out
    }

    pub fn hovers(&self, area: Area) -> bool {
        let area = self.clip().overlap(area);
        !self.blocked && self.input.pointer.is_some_and(|p| area.has(p))
    }

    /// Where something that can be pressed was drawn last.
    pub fn place(&self, id: Id) -> Option<Area> {
        self.stops.iter().find(|s| s.0 == id).map(|s| s.1)
    }

    pub fn focus(&self) -> Option<Id> {
        self.focus
    }

    pub fn unfocus(&mut self) {
        self.focus = None;
    }

    /// Moves the slider that has the keys. Tells whether it is one.
    pub fn nudge(&mut self, by: f32) -> bool {
        let is_one = self.focus.is_some_and(|f| self.sliders.contains(&f));
        if is_one {
            self.nudged += by;
        }
        is_one
    }

    pub fn press_focus(&mut self) {
        self.entered = true;
    }

    /// Goes on to the next thing that can be pressed, or back.
    pub fn focus_next(&mut self, back: bool) {
        let n = self.stops.len();
        if n == 0 {
            return;
        }
        let at = self.stops.iter().position(|s| Some(s.0) == self.focus);
        let new = match (at, back) {
            (None, false) => 0,
            (None, true) => n - 1,
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
        };
        self.focus = Some(self.stops[new].0);
    }

    /// Goes to what is nearest in a direction.
    pub fn focus_towards(&mut self, way: [f32; 2]) {
        let Some(from) = self.stops.iter().find(|s| Some(s.0) == self.focus) else { return };
        // Between the edges, so that a wide thing below is not far.
        let gap = |a: f32, aw: f32, b: f32, bw: f32| (b - (a + aw)).max(a - (b + bw)).max(0.0);
        let far = |to: &Area| {
            let a = &from.1;
            let (x, y) = (gap(a.x, a.w, to.x, to.w), gap(a.y, a.h, to.y, to.h));
            let ahead = (to.x + to.w / 2.0 - a.x - a.w / 2.0) * way[0]
                + (to.y + to.h / 2.0 - a.y - a.h / 2.0) * way[1];
            let (along, across) = if way[0] == 0.0 { (y, x) } else { (x, y) };
            (ahead > 1.0 && (along > 0.0 || across == 0.0))
                .then_some(along + 3.0 * across + 0.01 * ahead)
        };
        let all = self.stops.iter().filter(|s| s.0 != from.0);
        let best = all.filter_map(|s| Some((far(&s.1)?, s.0))).min_by(|a, b| a.0.total_cmp(&b.0));
        self.focus = best.map(|b| b.1).or(self.focus);
    }

    /// Makes `area` react to the pointer, and lets the keyboard go there.
    pub fn sense(&mut self, id: Id, area: Area) -> Response {
        let mut r = self.feel(id, area);
        let seen = self.clip().overlap(area);
        // Not what is only there to be clicked beside a window.
        let whole = self.clips.first().copied().unwrap_or_default();
        let is_ground = area.w >= whole.w && area.h >= whole.h;
        if !self.blocked && !is_ground && seen.w > 2.0 && seen.h > 2.0 {
            self.new_stops.push((id, seen));
            r.clicked |= self.entered && self.focus == Some(id);
        }
        r
    }

    /// Makes `area` react to the pointer only.
    pub fn feel(&mut self, id: Id, area: Area) -> Response {
        let over = self.hovers(area);
        if over && self.input.pressed == Some(Button::Left) {
            self.held = Some(id);
        }
        let held = self.held == Some(id);
        let hovered = over && (held || self.held.is_none());
        if hovered {
            self.cursor = Cursor::Hand;
        }
        let clicked = held && over && self.input.released == Some(Button::Left);
        Response { hovered, held, clicked }
    }

    /// A number that glides to `goal`.
    pub fn glide(&mut self, id: Id, goal: f32) -> f32 {
        let (value, seen) = self.motions.entry(id).or_insert((goal, self.pass));
        *seen = self.pass;
        *value += (goal - *value) * (1.0 - (-self.dt * SETTLE).exp());
        if (goal - *value).abs() < 0.004 {
            *value = goal;
        } else {
            self.moving = true;
        }
        *value
    }

    /// Like [`Ui::glide`], but starts at 0 when it first shows.
    pub fn appear(&mut self, id: Id) -> f32 {
        self.motions.entry(id).or_insert((0.0, self.pass));
        self.glide(id, 1.0)
    }

    fn push(&mut self, area: Area, form: [f32; 4], turn: [f32; 4], fill: Color, border: Color) {
        let k = self.scale;
        let clip = self.clip();
        // Edges sit on whole pixels, so that straight lines are sharp.
        let (x, y) = ((area.x * k).round(), (area.y * k).round());
        let (r, b) = ((area.right() * k).round(), (area.bottom() * k).round());
        self.quads.push(Quad {
            area: [x, y, r - x, b - y],
            clip: [clip.x * k, clip.y * k, clip.right() * k, clip.bottom() * k],
            form,
            turn,
            fill: fill.rgba(),
            border: border.rgba(),
        });
    }

    pub fn fill(&mut self, area: Area, radius: f32, color: Color) {
        let form = [radius * self.scale, 0.0, 0.0, 0.0];
        self.push(area, form, [1.0, 0.0, 0.0, 0.0], color, Color::CLEAR);
    }

    pub fn frame(&mut self, area: Area, radius: f32, fill: Color, edge: Color) {
        let line = self.scale.round().max(1.0);
        self.push(area, [radius * self.scale, line, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], fill, edge);
    }

    pub fn shadow(&mut self, area: Area, radius: f32, soft: f32, color: Color) {
        let form = [radius * self.scale, 0.0, soft * self.scale, 0.0];
        self.push(area, form, [1.0, 0.0, 0.0, 0.0], color, Color::CLEAR);
    }

    /// A window over the design and keeps the pointer from it.
    pub fn panel(&mut self, area: Area) {
        let below = Area { y: area.y + 2.0, ..area };
        self.shadow(below, theme::RADIUS, 9.0, Color::hex(0).fade(0.5));
        self.frame(area, theme::RADIUS, theme::PANEL, theme::PANEL_EDGE);
        self.covered |= self.hovers(area);
    }

    /// Lays out text without marks.
    fn layout(&mut self, text: &str, style: TextStyle) -> Arc<Run> {
        let font = Font { size: style.size * self.scale, boldness: style.boldness };
        self.letters.run(text, font)
    }

    pub fn width(&mut self, text: &str, style: TextStyle) -> f32 {
        self.layout(&names::read(text).text, style).width / self.scale
    }

    /// Where the letter at byte `at` starts, from the start of the text.
    pub fn offset(&mut self, text: &str, at: usize, style: TextStyle) -> f32 {
        self.layout(text, style).offset(at) / self.scale
    }

    /// Writes one line in the middle of `area`'s height. What does not fit is cut with dots.
    /// Gives the width that was used.
    pub fn text(&mut self, area: Area, side: Side, text: &str, style: TextStyle) -> f32 {
        let name = names::read(text);
        let text = name.text.as_str();
        let mut run = self.layout(text, style);
        let room = area.w * self.scale;
        if run.width > room + 0.5 {
            run = self.shorten(text, style, room);
        }
        let k = self.scale;
        let x = match side {
            Side::Left => area.x * k,
            Side::Center => area.x * k + (room - run.width) / 2.0,
            Side::Right => area.right() * k - run.width,
        };
        // Capitals look right when centred.
        let baseline = (area.y + area.h / 2.0) * k + style.size * k * CAPITALS / 2.0;
        self.glyphs(&run, x, baseline, style.color);
        for bar in &name.bars {
            let (from, to) = (run.offset(bar.start), run.offset(bar.end));
            let y = baseline - style.size * k * BAR_HEIGHT;
            let area = Area::new((x + from) / k, y / k, (to - from) / k, 1.0);
            self.fill(area, 0.0, style.color);
        }
        run.width / k
    }

    /// Writes text as it is, without marks for names, around the height `y`.
    pub fn plain(&mut self, x: f32, y: f32, text: &str, style: TextStyle) {
        let run = self.layout(text, style);
        let k = self.scale;
        self.glyphs(&run, x * k, y * k + style.size * k * CAPITALS / 2.0, style.color);
    }

    /// Writes text in as many lines as it needs, `step` apart, but not below the area. Gives the
    /// height that was used.
    pub fn paragraph(&mut self, area: Area, text: &str, step: f32, style: TextStyle) -> f32 {
        let mut rest = area;
        let most = (area.h / step).max(1.0) as usize;
        for line in self.wrapped(text, area.w, most, style) {
            self.text(rest.cut_top(step), Side::Left, &line, style);
        }
        rest.y - area.y
    }

    /// Splits text into lines that fit. If there would be more than `most`, the last one is too
    /// long.
    pub fn wrapped(&mut self, text: &str, w: f32, most: usize, style: TextStyle) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        for word in words(text) {
            let n = lines.len();
            if let Some(line) = lines.last_mut() {
                let longer = format!("{line} {word}");
                if n >= most || self.width(&longer, style) <= w {
                    *line = longer;
                    continue;
                }
            }
            lines.push(word);
        }
        lines
    }

    /// Text that is being typed, with its caret. Takes the pointer to put the caret and to pick.
    pub fn typed(&mut self, id: Id, area: Area, line: &mut Line, height: f32, style: TextStyle) {
        let r = self.feel(id, area);
        if r.hovered {
            self.cursor = Cursor::Text;
        }
        let rows = line.text().split('\n').count();
        let top = area.y + (area.h - rows as f32 * height) / 2.0;
        // A long line is scrolled so far that the caret is seen.
        let mut shift = self.scrolls.get(&id).copied().unwrap_or(0.0);
        if let Some([x, y]) = self.input.pointer.filter(|_| r.held) {
            let row = ((y - top) / height).floor().clamp(0.0, rows as f32 - 1.0) as usize;
            let mut start = 0;
            let mut parts = line.text().split('\n');
            for part in parts.by_ref().take(row) {
                start += part.len() + 1;
            }
            let part = parts.next().unwrap_or("").to_owned();
            let run = self.layout(&part, style);
            let far = |at: usize| (run.offset(at) / self.scale + area.x - shift - x).abs();
            let ends = part.char_indices().map(|(i, _)| i).chain([part.len()]);
            let at = ends.min_by(|a, b| far(*a).total_cmp(&far(*b))).unwrap_or(0);
            let began = self.input.pressed == Some(Button::Left);
            line.put(start + at, !began || self.input.mods.shift);
        }
        let (caret, picked) = (line.caret(), line.picked());
        let all = line.text().to_owned();
        self.clipped(Area { x: area.x - 2.0, w: area.w + 4.0, ..area }, |ui| {
            let mut start = 0;
            for (i, part) in all.split('\n').enumerate() {
                let y = top + i as f32 * height;
                let end = start + part.len();
                let run = ui.layout(part, style);
                let k = ui.scale;
                let on = |at: usize| run.offset(at.clamp(start, end) - start) / k;
                if (start..=end).contains(&caret) {
                    shift = shift.min(on(caret)).max((on(caret) - area.w).max(0.0));
                }
                let x = area.x - if rows == 1 { shift } else { 0.0 };
                let (tall, middle) = (style.size * 1.4, y + height / 2.0);
                let (from, to) = (on(picked.start), on(picked.end));
                if picked.start < end && picked.end > start {
                    let back = Area::new(x + from, middle - tall / 2.0, to - from, tall);
                    ui.fill(back, 2.0, ui.light.fade(0.28));
                }
                let baseline = middle * k + style.size * k * CAPITALS / 2.0;
                ui.glyphs(&run, x * k, baseline, style.color);
                if (start..=end).contains(&caret) {
                    let place = Area::new(x + on(caret), middle - tall / 2.0, 1.5, tall);
                    ui.fill(place, 0.0, ui.light);
                }
                start = end + 1;
            }
        });
        self.scrolls.insert(id, shift);
    }

    fn shorten(&mut self, text: &str, style: TextStyle, room: f32) -> Arc<Run> {
        let ends: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
        let (mut low, mut high) = (0, ends.len());
        while low + 1 < high {
            let mid = (low + high) / 2;
            let cut = format!("{}…", text[..ends[mid]].trim_end());
            if self.layout(&cut, style).width <= room { low = mid } else { high = mid }
        }
        let end = ends.get(low).copied().unwrap_or(0);
        self.layout(&format!("{}…", text[..end].trim_end()), style)
    }

    fn glyphs(&mut self, run: &Run, x: f32, baseline: f32, color: Color) {
        let clip = self.clip();
        let k = self.scale;
        let clip = [clip.x * k, clip.y * k, clip.right() * k, clip.bottom() * k];
        let quads = &mut self.quads;
        self.letters.place(run, x, baseline, |at, cell| quads.push(letter(at, cell, clip, color)));
    }

    /// Writes text around a point on the board, in pixels, turned by a direction of length 1.
    pub fn label(&mut self, at: [f32; 2], along: [f32; 2], text: &str, size: f32, color: Color) {
        let font = Font { size, boldness: Boldness::Medium };
        let name = names::read(text);
        let run = self.letters.run(&name.text, font);
        let clip = self.clip();
        let k = self.scale;
        let clip = [clip.x * k, clip.y * k, clip.right() * k, clip.bottom() * k];
        let quads = &mut self.quads;
        let (x, y) = (-(run.width / 2.0).round(), (size * CAPITALS / 2.0).round());
        self.letters.place(&run, x, y, |p, cell| {
            // Turn the middle of each letter around the middle of the text.
            let half = [cell.size[0] as f32 / 2.0, cell.size[1] as f32 / 2.0];
            let m = [p[0] + half[0], p[1] + half[1]];
            let turned = [
                at[0] + m[0] * along[0] - m[1] * along[1] - half[0],
                at[1] + m[0] * along[1] + m[1] * along[0] - half[1],
            ];
            let mut q = letter(turned, cell, clip, color);
            q.turn[0] = along[0];
            q.turn[1] = along[1];
            quads.push(q);
        });
        for bar in &name.bars {
            let (from, to) = (x + run.offset(bar.start), x + run.offset(bar.end));
            let (m, up) = ((from + to) / 2.0, y - size * BAR_HEIGHT);
            let half = [(to - from) / 2.0, (size / 24.0).max(0.5)];
            quads.push(Quad {
                area: [
                    at[0] + m * along[0] - up * along[1] - half[0],
                    at[1] + m * along[1] + up * along[0] - half[1],
                    2.0 * half[0],
                    2.0 * half[1],
                ],
                clip,
                form: [0.0; 4],
                turn: [along[0], along[1], 0.0, 0.0],
                fill: color.rgba(),
                border: [0.0; 4],
            });
        }
    }

    /// A bar around a point, by the way from there to its end and to its side, with round ends.
    pub fn bar(&mut self, at: [f32; 2], along: [f32; 2], across: f32, color: Color) {
        let k = self.scale;
        let long = along[0].hypot(along[1]);
        let turn = if long > 0.0 { [along[0] / long, along[1] / long] } else { [1.0, 0.0] };
        // Never thinner than a pixel, but fainter.
        let thin = (2.0 * across * k).min(1.0);
        let (w, h) = ((2.0 * long * k).max(1.0), (2.0 * across * k).max(1.0));
        let clip = self.clip();
        self.quads.push(Quad {
            area: [at[0] * k - w / 2.0, at[1] * k - h / 2.0, w, h],
            clip: [clip.x * k, clip.y * k, clip.right() * k, clip.bottom() * k],
            form: [w.min(h) / 2.0, 0.0, 0.0, 0.0],
            turn: [turn[0], turn[1], 0.0, 0.0],
            fill: color.fade(thin.max(0.35)).rgba(),
            border: [0.0; 4],
        });
    }

    /// A straight line with round ends.
    pub fn line(&mut self, a: [f32; 2], b: [f32; 2], width: f32, color: Color) {
        let k = self.scale;
        let (dx, dy) = ((b[0] - a[0]) * k, (b[1] - a[1]) * k);
        let length = dx.hypot(dy);
        let along = if length > 0.0 { [dx / length, dy / length] } else { [1.0, 0.0] };
        let (w, h) = (length + width * k, width * k);
        let middle = [(a[0] + b[0]) / 2.0 * k, (a[1] + b[1]) / 2.0 * k];
        let clip = self.clip();
        self.quads.push(Quad {
            area: [middle[0] - w / 2.0, middle[1] - h / 2.0, w, h],
            clip: [clip.x * k, clip.y * k, clip.right() * k, clip.bottom() * k],
            form: [h / 2.0, 0.0, 0.0, 0.0],
            turn: [along[0], along[1], 0.0, 0.0],
            fill: color.rgba(),
            border: [0.0; 4],
        });
    }

    /// An icon in the middle of `area`.
    pub fn icon(&mut self, area: Area, icon: Icon, size: f32, color: Color) {
        let k = self.scale;
        let pixels = (size * k).round().max(1.0);
        let Some(cell) = self.letters.icon(icon, pixels as u32) else { return };
        let clip = self.clip();
        let clip = [clip.x * k, clip.y * k, clip.right() * k, clip.bottom() * k];
        let at = [
            ((area.x + area.w / 2.0) * k - pixels / 2.0).round(),
            ((area.y + area.h / 2.0) * k - pixels / 2.0).round(),
        ];
        self.quads.push(letter(at, cell, clip, color));
    }

    /// The logo, `size` high, at the left of `area`, with its stem in `color`. Gives how wide it is
    /// with the gap after it.
    pub fn mark(&mut self, area: Area, size: f32, color: Color) -> f32 {
        let at = Area { w: size, ..area };
        self.icon(at, Icon::Mark, size, color);
        self.icon(at, Icon::Stone, size, theme::STONE);
        size * 1.4
    }

    /// A square button with an icon.
    pub fn icon_button(&mut self, name: &str, area: Area, icon: Icon, on: bool) -> bool {
        let id = id(name);
        let r = self.sense(id, area);
        let lit = self.glide(id, if r.held { 1.0 } else { r.hovered as u8 as f32 * 0.7 });
        self.fill(area, theme::SMALL_RADIUS, theme::PRESSED.fade(lit));
        let color = if on { self.light } else { theme::QUIET.mix(theme::TEXT, lit) };
        self.icon(area, icon, 18.0, color);
        r.clicked
    }

    /// A button with a word on it.
    pub fn button(&mut self, name: &str, area: Area, label: &str, on: bool) -> bool {
        let id = id(name);
        let r = self.sense(id, area);
        let lit = self.glide(id, if r.held { 1.0 } else { r.hovered as u8 as f32 * 0.7 });
        let (back, color) = if on {
            (theme::PRESSED, theme::TEXT)
        } else {
            (theme::PRESSED.fade(lit), theme::QUIET.mix(theme::TEXT, lit))
        };
        self.fill(area, theme::SMALL_RADIUS, back);
        self.text(area, Side::Center, label, text(theme::BODY, color).medium());
        r.clicked
    }

    /// The button for what one most likely wants.
    pub fn main_button(&mut self, label: &str, area: Area) -> bool {
        self.main_button_wide(label, area, 0.0)
    }

    /// The same with room at the right for something else.
    pub fn main_button_wide(&mut self, label: &str, area: Area, extra: f32) -> bool {
        let r = self.sense(id(("main", label)), area);
        let lit = self.glide(id(("main lit", label)), r.hovered as u8 as f32);
        self.fill(area, theme::SMALL_RADIUS, theme::QUIET.mix(theme::TEXT, 0.75 + lit * 0.25));
        let words = Area { w: area.w - extra, ..area };
        self.text(words, Side::Center, label, text(theme::BODY, theme::INK).semibold());
        r.clicked
    }

    /// A button beside the main one.
    pub fn side_button(&mut self, name: &str, area: Area, label: &str) -> bool {
        self.frame(area, theme::SMALL_RADIUS, Color::CLEAR, theme::CONTROL);
        self.button(name, area, label, false)
    }

    /// A line with a box that can be ticked. Gives `true` if it was clicked.
    pub fn check(&mut self, name: &str, area: Area, label: &str, on: bool) -> bool {
        let r = self.sense(id(("check", name)), area);
        let lit = self.glide(id(("check lit", name)), r.hovered as u8 as f32);
        let square = Area::new(area.x, area.y + (area.h - 16.0) / 2.0, 16.0, 16.0);
        let edge = theme::CONTROL.mix(theme::TEXT, lit);
        let (back, edge) = if on { (theme::TEXT, theme::TEXT) } else { (theme::FIELD, edge) };
        self.frame(square, theme::SMALL_RADIUS, back, edge);
        if on {
            self.icon(square, Icon::Check, 12.0, theme::INK);
        }
        let mut words = area;
        words.cut_left(26.0);
        let color = theme::QUIET.mix(theme::TEXT, if on { 1.0 } else { lit });
        self.text(words, Side::Left, label, text(theme::BODY, color));
        r.clicked
    }

    /// A bar with a handle, for a value from 0 to 1. Gives the new one if it is moved: dragged, or by
    /// the arrow keys to the left and right.
    pub fn slider(&mut self, name: &str, area: Area, value: f32) -> Option<f32> {
        let id = id(("slider", name));
        let r = self.sense(id, area);
        if !self.sliders.contains(&id) {
            self.sliders.push(id);
        }
        let lit = self.glide(id, if r.held || r.hovered { 1.0 } else { 0.0 });
        let handle = 6.0;
        let way = Area::new(area.x + handle, area.y + area.h / 2.0 - 1.5, area.w - 2.0 * handle, 3.0);
        let x = way.x + way.w * value.clamp(0.0, 1.0);
        self.fill(way, 1.5, theme::CONTROL);
        self.fill(Area { w: x - way.x, ..way }, 1.5, theme::QUIET.mix(theme::TEXT, lit));
        let knob = Area::new(x - handle, area.y + area.h / 2.0 - handle, 2.0 * handle, 2.0 * handle);
        self.frame(knob, handle, theme::QUIET.mix(theme::TEXT, lit), theme::PANEL);
        let to = match self.input.pointer.filter(|_| r.held) {
            Some([x, _]) => (x - way.x) / way.w.max(1.0),
            None if self.focus == Some(id) && self.nudged != 0.0 => value + self.nudged,
            None => return None,
        };
        let to = to.clamp(0.0, 1.0);
        (to != value).then_some(to)
    }

    /// A list that scrolls. `inside` draws at the given offset and gives the whole height.
    pub fn scrolled(&mut self, name: &str, area: Area, inside: impl FnOnce(&mut Ui, Area) -> f32) {
        let id = id(("scroll", name));
        let mut goal = self.scrolls.get(&id).copied().unwrap_or(0.0);
        if self.hovers(area) {
            goal = (goal - self.input.scroll).max(0.0);
        }
        let at = self.glide(id, goal);
        let content = Area { y: area.y - at, ..area };
        let height = self.clipped(area, |ui| inside(ui, content));
        let most = (height - area.h).max(0.0);
        self.scrolls.insert(id, goal.min(most));
        if most > 0.0 {
            let size = (area.h * area.h / height).max(24.0);
            let y = area.y + (area.h - size) * (at / most).clamp(0.0, 1.0);
            let bar = Area::new(area.right() - 4.0, y, 3.0, size);
            self.fill(bar, 1.5, theme::FAINT.fade(0.6));
        }
    }

    /// Scrolls a list so that the part from `top` to `bottom` is seen.
    pub fn reveal(&mut self, name: &str, room: f32, top: f32, bottom: f32) {
        let at = self.scrolls.entry(id(("scroll", name))).or_insert(0.0);
        *at = at.min(top).max(bottom - room).max(0.0);
    }
}

fn letter(at: [f32; 2], cell: Cell, clip: [f32; 4], color: Color) -> Quad {
    Quad {
        area: [at[0], at[1], cell.size[0] as f32, cell.size[1] as f32],
        clip,
        form: [0.0, 0.0, 0.0, 1.0],
        turn: [1.0, 0.0, cell.at[0] as f32, cell.at[1] as f32],
        fill: color.rgba(),
        border: [0.0; 4],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Area = Area::new(0.0, 0.0, 400.0, 300.0);
    const PLACE: Area = Area::new(10.0, 10.0, 100.0, 30.0);

    fn pass(ui: &mut Ui, at: [f32; 2], press: bool, release: bool) -> Response {
        ui.input.pointer = Some(at);
        ui.input.pressed = press.then_some(Button::Left);
        ui.input.released = release.then_some(Button::Left);
        ui.begin(WINDOW, 0.01);
        let r = ui.sense(1, PLACE);
        ui.end();
        r
    }

    #[test]
    fn a_click_needs_press_and_release_on_the_same_thing() {
        let mut ui = Ui::new(Letters::new(|| {}));
        let (on, off) = ([20.0, 20.0], [200.0, 200.0]);
        assert!(!pass(&mut ui, on, true, false).clicked);
        assert!(pass(&mut ui, on, false, true).clicked);
        pass(&mut ui, off, true, false);
        assert!(!pass(&mut ui, on, false, true).clicked);
        pass(&mut ui, on, true, false);
        assert!(!pass(&mut ui, off, false, true).clicked);
    }

    #[test]
    fn long_text_is_cut_to_fit() {
        let mut ui = Ui::new(Letters::new(|| {}));
        ui.begin(WINDOW, 0.01);
        let style = text(13.0, theme::TEXT);
        let used = ui.text(PLACE, Side::Left, "a rather long name that does not fit", style);
        assert!(used <= PLACE.w && used > PLACE.w * 0.7, "{used}");
        let narrow = Area { w: 1.0, ..PLACE };
        ui.text(narrow, Side::Left, "ab", style);
    }

    #[test]
    fn lists_do_not_scroll_past_their_end() {
        let mut ui = Ui::new(Letters::new(|| {}));
        let mut top = 0.0;
        for _ in 0..200 {
            ui.input.pointer = Some([20.0, 20.0]);
            ui.input.scroll = -50.0;
            ui.begin(WINDOW, 0.1);
            ui.scrolled("list", PLACE, |_, a| {
                top = a.y;
                130.0
            });
            ui.end();
        }
        assert!((top - (10.0 - 100.0)).abs() < 50.5, "{top}");
        assert_eq!(ui.scrolls.values().next(), Some(&100.0));
    }
}
