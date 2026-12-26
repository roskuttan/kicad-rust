//! What is on a page of a PDF: words with their places, and straight lines.

use hayro_cmap::BfString;
use hayro_interpret::font::{Glyph, GlyphIdentifier, GlyphRun, OutlineGlyph};
use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, SoftMask, interpret_page,
};
use hayro_syntax::Pdf;
use kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape};
use std::collections::HashMap;
use std::fmt;

/// Letters that belong together. Places are in points from the top left corner, down.
#[derive(Clone, PartialEq, Debug)]
pub struct Word {
    pub text: String,
    /// From the left to the right end, seen the way the text is written.
    pub from: f64,
    pub to: f64,
    /// The line that the letters stand on.
    pub base: f64,
    /// Of the letters.
    pub size: f64,
    /// Quarter turns against the clock. For turned text, `from`, `to` and `base` are those after
    /// it is turned back around the corner of the page.
    pub turns: u8,
    /// There is a line over it: the signal is active when it is low.
    pub has_bar: bool,
}

impl Word {
    /// The room it takes on the page.
    pub fn area(&self) -> Rect {
        let (a, b) = (self.base - 0.75 * self.size, self.base + 0.2 * self.size);
        let (from, to) = (self.from, self.to);
        match self.turns {
            0 => Rect::new(from, a, to, b),
            1 => Rect::new(a, -to, b, -from),
            2 => Rect::new(-to, -b, -from, -a),
            _ => Rect::new(-b, from, -a, to),
        }
    }

    pub fn middle(&self) -> Point {
        self.area().center()
    }
}

/// A line that is drawn exactly across or down.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rule {
    /// The place that all of it has in common: `y` of a line that goes across.
    pub at: f64,
    pub from: f64,
    pub to: f64,
}

#[derive(Clone, Default, Debug)]
pub struct Page {
    pub size: (f64, f64),
    pub words: Vec<Word>,
    pub across: Vec<Rule>,
    pub down: Vec<Rule>,
    /// Closed shapes and curves, by the room they take.
    pub shapes: Vec<Rect>,
    /// Letters that the file gives no meaning.
    pub unknown: usize,
}

/// The file is no PDF that can be read.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct NotAPdf(pub String);

impl fmt::Display for NotAPdf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "this PDF cannot be read: {}", self.0)
    }
}

impl std::error::Error for NotAPdf {}

/// Reads all pages.
pub fn read(data: Vec<u8>) -> Result<Vec<Page>, NotAPdf> {
    let pdf = Pdf::new(data).map_err(|e| NotAPdf(format!("{e:?}")))?;
    let cache = InterpreterCache::new();
    let mut out = Vec::new();
    for page in pdf.pages().iter() {
        let (w, h) = page.render_dimensions();
        let (w, h) = (w as f64, h as f64);
        // Already with the top left corner as the origin.
        let start = Affine::new(page.initial_transform(true).as_coeffs());
        let room = Rect::new(0.0, 0.0, w, h);
        let settings = InterpreterSettings::default();
        let mut context = Context::new(start, room, &cache, pdf.xref(), settings);
        let mut sheet =
            Sheet { page: Page { size: (w, h), ..Page::default() }, ..Sheet::default() };
        interpret_page(page, &mut context, &mut sheet);
        out.push(sheet.done());
    }
    Ok(out)
}

/// One letter as it is drawn.
struct Letter {
    text: String,
    from: f64,
    to: f64,
    base: f64,
    size: f64,
    turns: u8,
    has_bar: bool,
}

#[derive(Default)]
struct Sheet {
    /// Which shapes of letters have a line above them.
    barred: HashMap<GlyphIdentifier, bool>,
    page: Page,
    letters: Vec<Letter>,
}

/// Points nearer than this are the same place.
const NEAR: f64 = 0.7;

impl Sheet {
    fn line(&mut self, a: Point, b: Point) {
        let (dx, dy) = ((a.x - b.x).abs(), (a.y - b.y).abs());
        if dy < 0.3 && dx > 1.5 {
            let at = (a.y + b.y) / 2.0;
            self.page.across.push(Rule { at, from: a.x.min(b.x), to: a.x.max(b.x) });
        } else if dx < 0.3 && dy > 1.5 {
            let at = (a.x + b.x) / 2.0;
            self.page.down.push(Rule { at, from: a.y.min(b.y), to: a.y.max(b.y) });
        }
    }

    fn path(&mut self, path: &BezPath, is_filled: bool) {
        let room = path.bounding_box();
        if is_filled && room.width().min(room.height()) < 1.6 {
            // Many programs draw lines as thin boxes.
            let m = room.center();
            if room.width() > room.height() {
                self.line(Point::new(room.x0, m.y), Point::new(room.x1, m.y));
            } else {
                self.line(Point::new(m.x, room.y0), Point::new(m.x, room.y1));
            }
            return;
        }
        let (mut start, mut now) = (Point::ZERO, Point::ZERO);
        let mut is_closed = false;
        for part in path.elements() {
            let next = match *part {
                PathEl::MoveTo(p) => {
                    (start, now) = (p, p);
                    continue;
                }
                PathEl::LineTo(p) => {
                    if !is_filled {
                        self.line(now, p);
                    }
                    p
                }
                PathEl::QuadTo(_, p) | PathEl::CurveTo(_, _, p) => {
                    is_closed = true;
                    p
                }
                PathEl::ClosePath => {
                    is_closed = true;
                    if !is_filled {
                        self.line(now, start);
                    }
                    start
                }
            };
            now = next;
        }
        if is_closed || (now - start).hypot() < 0.1 {
            self.page.shapes.push(room);
        }
    }

    fn done(self) -> Page {
        let Sheet { mut page, letters, .. } = self;
        page.across = joined(page.across);
        page.down = joined(page.down);
        let mut words = words(letters);
        words.iter_mut().for_each(|w| set_bars(w, &page));
        page.words = words.into_iter().map(|w| w.0).collect();
        page
    }
}

/// Lines that go on from each other become one.
fn joined(mut all: Vec<Rule>) -> Vec<Rule> {
    all.sort_by(|a, b| a.at.total_cmp(&b.at).then(a.from.total_cmp(&b.from)));
    let mut out: Vec<Rule> = Vec::new();
    for r in all {
        let same = out.iter_mut().rev().take_while(|o| r.at - o.at < NEAR);
        let found = same.into_iter().find(|o| r.from <= o.to + NEAR && r.to >= o.from - NEAR);
        match found {
            Some(o) => (o.from, o.to) = (o.from.min(r.from), o.to.max(r.to)),
            None => out.push(r),
        }
    }
    out
}

/// A line above a word, or above some of its letters: the signal is active when it is low.
fn set_bars(open: &mut Open, page: &Page) {
    let (w, letters) = (&mut open.0, &mut open.1);
    if w.turns == 0 && w.text.chars().any(char::is_alphabetic) {
        let (low, high) = (w.base - 1.25 * w.size, w.base - 0.62 * w.size);
        let long = w.to - w.from;
        // Much longer lines belong to a table.
        let near = page.across.iter().filter(|r| {
            (low..high).contains(&r.at)
                && r.from > w.from - 0.35 * w.size
                && r.to < w.to + 0.5 * w.size
        });
        for r in near {
            if r.from < w.from + 0.35 * w.size && r.to > w.from + 0.5 * long {
                letters.iter_mut().for_each(|l| l.has_bar = true);
                continue;
            }
            // It has to end where letters end.
            let under = |l: &Letter| (r.from..r.to).contains(&(0.5 * (l.from + l.to)));
            let first = letters.iter().find(|l| under(l)).map(|l| l.from);
            let last = letters.iter().rev().find(|l| under(l)).map(|l| l.to);
            if let (Some(from), Some(to)) = (first, last)
                && (from - r.from).abs().max((to - r.to).abs()) < 0.2 * w.size
            {
                letters.iter_mut().filter(|l| under(l)).for_each(|l| l.has_bar = true);
            }
        }
    }
    let is_sign = |l: &Letter| l.text.chars().any(char::is_alphanumeric);
    w.has_bar = letters.iter().any(is_sign) && letters.iter().all(|l| l.has_bar || !is_sign(l));
    if w.has_bar || !letters.iter().any(|l| l.has_bar) {
        return;
    }
    // Only some letters, such as the Q of `1Q`.
    w.text.clear();
    let mut is_open = false;
    for l in letters {
        if l.has_bar != is_open {
            w.text += if l.has_bar { "~{" } else { "}" };
            is_open = l.has_bar;
        }
        w.text += &l.text;
    }
    if is_open {
        w.text.push('}');
    }
}

/// A word and its letters.
type Open = (Word, Vec<Letter>);

/// Puts letters together. Files write most words in one go, but some move single letters.
fn words(letters: Vec<Letter>) -> Vec<Open> {
    let mut out: Vec<Open> = Vec::new();
    // A space ends a word, wherever the next letter is.
    let mut is_open = false;
    for l in letters {
        if l.text.trim().is_empty() {
            is_open = false;
            continue;
        }
        if is_open && let Some((w, all)) = out.last_mut() {
            let size = w.size.max(l.size);
            let gap = l.from - w.to;
            let same = w.turns == l.turns && (l.base - w.base).abs() < 0.45 * size;
            // A small number above the line points to a note.
            let is_note = l.size < 0.8 * w.size && l.base < w.base - 0.15 * w.size;
            // Some drawings hide a second number beside each number, in smaller letters.
            if same && is_hidden(w, &l.text, (l.from, l.to), l.base, l.size) {
                if l.size > w.size {
                    (w.from, w.to, w.base, w.size) = (l.from, l.to, l.base, l.size);
                    *all = vec![l];
                }
                continue;
            }
            if same && !is_note && (-0.35 * size..0.16 * size).contains(&gap) {
                w.text += &l.text;
                w.to = w.to.max(l.to);
                if l.size > w.size {
                    (w.size, w.base) = (l.size, l.base);
                }
                all.push(l);
                continue;
            }

            // Text that is drawn twice to look bold.
            if same && gap < -0.35 * size && w.text.ends_with(&l.text) && (w.to - l.to).abs() < 1.0
            {
                continue;
            }
        }
        is_open = true;
        let word = Word {
            text: l.text.clone(),
            from: l.from,
            to: l.to,
            base: l.base,
            size: l.size,
            turns: l.turns,
            has_bar: false,
        };
        out.push((word, vec![l]));
    }
    // The rest of a word that was written later.
    out.sort_by(|(a, _), (b, _)| {
        let line = |w: &Word| (w.turns, (w.base / 1.5).round() as i64);
        line(a).cmp(&line(b)).then(a.from.total_cmp(&b.from))
    });
    let mut all: Vec<Open> = Vec::new();
    for (w, letters) in out {
        if let Some((last, before)) = all.last_mut() {
            let size = last.size.max(w.size);
            let same = last.turns == w.turns && (last.base - w.base).abs() < 0.1 * size;
            if same && (last.text == w.text) && (last.from - w.from).abs() < 0.3 * size {
                continue;
            }
            let is_twin = is_hidden(last, &w.text, (w.from, w.to), w.base, w.size);
            if same && !is_twin && (-0.3 * size..0.08 * size).contains(&(w.from - last.to)) {
                last.text += &w.text;
                last.to = last.to.max(w.to);
                before.extend(letters);
                continue;
            }
        }
        all.push((w, letters));
    }
    let is_twin = |i: usize| {
        let w = &all[i].0;
        let near = all[..i].iter().rev().take(12).chain(all[i + 1..].iter().take(12));
        w.text.len() == 1
            && near
                .filter(|o| o.0.turns == w.turns && o.0.size > w.size)
                .any(|o| is_hidden(&o.0, &w.text, (w.from, w.to), w.base, w.size))
    };
    let twins: Vec<bool> = (0..all.len()).map(is_twin).collect();
    let mut twins = twins.into_iter();
    all.retain(|_| !twins.next().unwrap_or_default());
    all
}

/// Whether a digit is the same number as this word once more, beside it in another size.
fn is_hidden(w: &Word, text: &str, (from, to): (f64, f64), base: f64, size: f64) -> bool {
    let large = w.size.max(size);
    w.text == text
        && text.len() == 1
        && text.as_bytes()[0].is_ascii_digit()
        && (w.size - size).abs() > 0.05 * large
        && w.size.min(size) > 0.8 * large
        && (w.base - base).abs() < 0.25 * large
        && from < w.to + 0.1 * large
        && to > w.from - 0.1 * large
}

/// Some fonts have letters with a line above them, but the file says only which letter it is.
fn is_barred(glyph: &OutlineGlyph) -> bool {
    let mut path = BezPath::new();
    let mut all = Vec::new();
    for part in glyph.outline().elements() {
        if matches!(part, PathEl::MoveTo(_)) && !path.is_empty() {
            all.push(std::mem::take(&mut path).bounding_box());
        }
        path.push(*part);
    }
    if !path.is_empty() {
        all.push(path.bounding_box());
    }
    let wide = all.iter().copied().reduce(|a, b| a.union(b)).map_or(0.0, |r| r.width());
    // Accents are not as wide, and only capital letters are lower than this.
    all.len() > 1
        && all.iter().any(|r| r.y0 > 700.0 && r.height() < 130.0 && r.width() > 0.7 * wide)
}

/// Characters that look the same but would not be found.
fn plain(text: &str) -> String {
    let one = |c: char| match c {
        '\u{2010}'..='\u{2015}' | '\u{2212}' | '\u{ad}' => "-".to_owned(),
        '\u{a0}' | '\u{2000}'..='\u{200b}' | '\u{202f}' | '\u{3000}' => " ".to_owned(),
        '\u{fb00}' => "ff".to_owned(),
        '\u{fb01}' => "fi".to_owned(),
        '\u{fb02}' => "fl".to_owned(),
        '\u{2126}' => "Ω".to_owned(),
        '\u{b5}' => "μ".to_owned(),
        '\u{2018}' | '\u{2019}' => "'".to_owned(),
        // Small signs.
        '\u{fe62}' => "+".to_owned(),
        '\u{fe63}' => "-".to_owned(),
        // Full width letters of Japanese makers.
        '\u{ff01}'..='\u{ff5e}' => {
            char::from_u32(c as u32 - 0xfee0).map(String::from).unwrap_or_default()
        }
        c if c.is_control() => " ".to_owned(),
        c => c.to_string(),
    };
    text.chars().map(one).collect()
}

impl<'a> Device<'a> for Sheet {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, mode: &DrawMode) {
        let is_filled = matches!(mode, DrawMode::Fill(_));
        self.path(&(props.transform * path), is_filled);
    }

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        for glyph in run.glyphs() {
            let t = props.transform * glyph.transform();
            let at = t * Point::ZERO;
            // The way that the text goes, and that its letters stand.
            let [a, b, c, d, ..] = t.as_coeffs();
            let along = a.hypot(b);
            let turns = match () {
                () if a.abs() >= b.abs() => {
                    if a >= 0.0 {
                        0
                    } else {
                        2
                    }
                }
                () if b < 0.0 => 1,
                () => 3,
            };
            let wide = match &**glyph {
                Glyph::Outline(g) => g.advance_width(),
                Glyph::Type3(g) => g.advance_width(),
            };
            let text = match glyph.as_unicode() {
                Some(BfString::Char(c)) => plain(&c.to_string()),
                Some(BfString::String(s)) => plain(&s),
                None => {
                    self.page.unknown += 1;
                    '\u{fffd}'.to_string()
                }
            };
            let has_bar = match &**glyph {
                Glyph::Outline(g) if text.chars().all(|c| c.is_ascii_alphanumeric()) => {
                    *self.barred.entry(g.identifier()).or_insert_with(|| is_barred(g))
                }
                _ => false,
            };
            let (from, base) = match turns {
                0 => (at.x, at.y),
                1 => (-at.y, at.x),
                2 => (-at.x, -at.y),
                _ => (at.y, -at.x),
            };
            let unit = match &**glyph {
                Glyph::Outline(_) => 1000.0,
                Glyph::Type3(_) => 1.0,
            };
            let size = c.hypot(d) * unit;
            let to = from + wide.map_or(0.5 * size, |w| w as f64 * along);
            self.letters.push(Letter { text, from, to, base, size, turns, has_bar });
        }
    }

    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}
