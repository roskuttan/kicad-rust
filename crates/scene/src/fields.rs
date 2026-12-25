//! Finds places for the texts of a symbol beside its body. Follows `AUTOPLACER` in KiCad's
//! `autoplace_fields.cpp`, down to its rounding, so both programs put them at the same places.

use crate::page::{Drawer, Place, extent, own_pen, pin_side, text_box};
use ecad_edit::{EditError, with_members};
use ecad_geom::{HAlign, Nm, Pt, Rect, VAlign, pt, round};
use ecad_schematic::{
    Design, Drawing, DrawingKind, EditAll, Field, Label, LabelKind, LibPin, LibSymbol, Mirror,
    Part, PinShape, Symbol, TextStyle,
};
use ecad_sexpr::NodeId;

/// Where a field should be, and how its text should lie there. It is always centred across.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldPlace {
    pub field: NodeId,
    /// On the page.
    pub at: Pt,
    /// Before the turn of the symbol, as in [`Field::vertical`].
    pub vertical: bool,
    /// As stored: symbols that are turned or mirrored swap left and right.
    pub h_align: HAlign,
}

/// Places for the visible fields of the part with this index in [`Design::parts`].
///
/// With `avoid`, sides where other things of the page are in the way come last. KiCad does that
/// when a person asks for it, and not when it places or turns a symbol.
pub fn field_places(design: &Design, part: usize, avoid: bool) -> Vec<FieldPlace> {
    let part = &design.parts[part];
    let d = Drawer::new(design, part.sheet);
    let symbol = design.symbol(part);
    let Some(lib) = d.page.lib(symbol) else { return Vec::new() };
    Placer::new(&d, part, symbol, lib).map_or(Vec::new(), |mut p| p.run(avoid))
}

/// Puts the fields of symbols beside them, for symbols that were just added or for those a person
/// chose. See [`field_places`] for `avoid`.
pub fn place_fields(
    all: &mut EditAll,
    page: usize,
    symbols: &[NodeId],
    avoid: bool,
) -> Result<(), EditError> {
    settle(all, page, symbols, |_| Some(avoid))
}

/// Places the fields of symbols that were turned or mirrored again, if a person did not move them.
pub fn keep_fields_beside(
    all: &mut EditAll,
    page: usize,
    symbols: &[NodeId],
) -> Result<(), EditError> {
    settle(all, page, symbols, |s| s.fields_placed.then_some(false))
}

fn settle(
    all: &mut EditAll,
    page: usize,
    symbols: &[NodeId],
    how: impl Fn(&Symbol) -> Option<bool>,
) -> Result<(), EditError> {
    let design = all.refresh();
    let mut left = with_members(&design.pages[page].1.doc, symbols);
    let mut found = Vec::new();
    for (i, part) in design.parts.iter().enumerate() {
        let s = design.symbol(part);
        // A page can be used more than once. Its fields can only suit the first use.
        if design.sheets[part.sheet].page == page
            && left.remove(&s.node)
            && let Some(avoid) = how(s)
        {
            found.push((i, s.node, avoid));
        }
    }
    for (i, symbol, avoid) in found {
        // With `avoid`, the next symbol has to see where the fields of this one went.
        let design = if avoid { all.refresh() } else { all.design() };
        let places = field_places(design, i, avoid);
        let mut edit = all.page(page);
        for p in places {
            edit.put_field(p.field, p.at, p.vertical, p.h_align)?;
        }
        edit.mark_fields_placed(symbol)?;
    }
    Ok(())
}

// KiCad counts in units of 100 nm on schematics, and its roundings show in the results.
const UNIT: Nm = 100;
const MIL: i32 = 254;
const GRID: i32 = 50 * MIL;
const LINES: i32 = 100 * MIL;
const BESIDE: i32 = 25 * MIL;
const ABOVE: i32 = 15 * MIL;
const PIN_TARGET: i32 = 15 * MIL;

fn units(r: Rect) -> Rect {
    let to = |v: Nm| round(v as f64 / UNIT as f64);
    if r.is_empty() {
        r
    } else {
        Rect { min: pt(to(r.min.x), to(r.min.y)), max: pt(to(r.max.x), to(r.max.y)) }
    }
}

/// The size of a text, with the roundings that KiCad's units make.
fn text_size(text: &str, style: &TextStyle) -> Pt {
    let small = TextStyle {
        size: pt(style.size.x / UNIT, style.size.y / UNIT),
        thickness: style.thickness.map(|t| t / UNIT),
        ..style.clone()
    };
    let r = text_box(text, pt(0, 0), &small);
    pt(width(r), height(r))
}

fn on_grid(v: i32, grid: i32, up: bool) -> i32 {
    if v % grid == 0 { v } else { grid * (v / grid + up as i32) }
}

fn scaled(p: Pt, by: i32) -> Pt {
    pt(p.x.saturating_mul(by), p.y.saturating_mul(by))
}

fn width(r: Rect) -> i32 {
    r.size().0 as i32
}

fn height(r: Rect) -> i32 {
    r.size().1 as i32
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Right,
    Top,
    Left,
    Bottom,
}

impl Side {
    const ALL: [Side; 4] = [Side::Right, Side::Top, Side::Left, Side::Bottom];

    fn way(self) -> Pt {
        match self {
            Side::Right => pt(1, 0),
            Side::Top => pt(0, -1),
            Side::Left => pt(-1, 0),
            Side::Bottom => pt(0, 1),
        }
    }

    fn is_level(self) -> bool {
        matches!(self, Side::Right | Side::Left)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hit {
    Things,
    /// Only level wires, between which the fields could fit.
    LevelWires,
}

struct Obstacle {
    area: Rect,
    /// The height of a level wire.
    level: Option<i32>,
    is_line: bool,
}

struct Text<'a> {
    field: &'a Field,
    /// Lying level.
    size: Pt,
}

struct Placer<'a> {
    d: &'a Drawer<'a>,
    symbol: &'a Symbol,
    is_power: bool,
    /// Without the pins.
    body: Rect,
    /// The sides that pins are on, and the room each takes.
    pins: Vec<(Side, Rect)>,
    texts: Vec<Text<'a>>,
    /// The room for all fields together.
    size: Pt,
}

impl<'a> Placer<'a> {
    fn new(
        d: &'a Drawer<'a>,
        part: &Part,
        symbol: &'a Symbol,
        lib: &LibSymbol,
    ) -> Option<Placer<'a>> {
        let place = Place { at: symbol.at, turn: symbol.turn };
        let is_power = part.reference.starts_with('#');
        let texts: Vec<Text> = symbol
            .fields
            .iter()
            .filter(|f| !f.fixed && is_seen(part, f))
            .map(|field| Text {
                field,
                size: text_size(&d.field_text(part, symbol, field), &field.style),
            })
            .collect();
        if texts.is_empty() {
            return None;
        }
        let used = used_by(part.unit, symbol.body);
        let pins =
            lib.pins
                .iter()
                .filter(|p| used(p.unit, p.body) && (!p.hidden || is_power))
                .map(|p| {
                    let out = -symbol.turn.apply(pin_side(p).step(1));
                    let side = Side::ALL.into_iter().find(|s| s.way() == out).unwrap_or(Side::Left);
                    let own = pin_room(lib, p);
                    (
                        side,
                        units(place.put_box(Rect {
                            min: scaled(own.min, UNIT),
                            max: scaled(own.max, UNIT),
                        })),
                    )
                })
                .collect();
        let size = room(&texts, true);
        let body = units(place.put_box(symbol_room(lib, part.unit, symbol.body, false)));
        Some(Placer { d, symbol, is_power, body, pins, texts, size })
    }

    fn run(&mut self, avoid: bool) -> Vec<FieldPlace> {
        let obstacles = if avoid { self.obstacles() } else { Vec::new() };
        let (side, pins) = self.choose(avoid.then_some(&obstacles));
        let mut area = self.area(side);
        let between = avoid && self.fit_between(&mut area, side, &obstacles);

        // Fields always lie level. What is stored is turned with the symbol.
        let turn = self.symbol.turn;
        let vertical = turn.x.1 != 0;
        let flipped = turn.apply(if vertical { pt(0, -1) } else { pt(1, 0) }).x < 0;
        let align = match (pins > 0, side) {
            (true, Side::Top | Side::Bottom) | (false, Side::Right) => HAlign::Left,
            (false, Side::Left) => HAlign::Right,
            _ => HAlign::Center,
        };
        let h_align = match align {
            HAlign::Left if flipped => HAlign::Right,
            HAlign::Right if flipped => HAlign::Left,
            other => other,
        };
        let x = match align {
            HAlign::Left => area.min.x,
            HAlign::Center => area.min.x + width(area) / 2,
            HAlign::Right => area.max.x,
        };
        let mut top = area.min.y;
        let mut places = Vec::new();
        for text in &self.texts {
            let (tall, gap) = match between {
                true => (LINES / 2, LINES / 2),
                false => (text.size.y, on_grid(text.size.y, GRID, true) - text.size.y),
            };
            let mut at = pt(x, top + gap / 2 + tall / 2);
            top += gap + tall;
            match side {
                Side::Right | Side::Left => at.x = on_grid(at.x, GRID, side == Side::Right),
                Side::Top | Side::Bottom => at.y = on_grid(at.y, GRID, side == Side::Bottom),
            }
            places.push(FieldPlace {
                field: text.field.node,
                at: scaled(at, UNIT),
                vertical,
                h_align,
            });
        }
        places
    }

    fn pins_on(&self, side: Side) -> usize {
        self.pins.iter().filter(|(s, _)| *s == side).count()
    }

    /// The best side first.
    fn preferred(&self) -> [Side; 4] {
        use Side::*;
        let (angle, mirror) = self.symbol.turn.parts();
        if self.is_power {
            return match angle {
                0 => [Top, Bottom, Left, Right],
                90 => [Left, Right, Top, Bottom],
                180 => [Bottom, Top, Left, Right],
                _ => [Right, Left, Top, Bottom],
            };
        }
        let mut sides = [Right, Top, Left, Bottom];
        if mirror == Some(Mirror::UpsideDown) && matches!(angle, 0 | 180) {
            sides.swap(0, 2);
        }
        if width(self.body) as f64 / height(self.body) as f64 > 3.0 {
            sides.swap(0, 1);
            sides.swap(1, 3);
        }
        sides
    }

    /// The side for the fields, and how many pins are there.
    fn choose(&self, obstacles: Option<&Vec<Obstacle>>) -> (Side, usize) {
        let mut sides: Vec<Side> = self.preferred().into_iter().rev().collect();
        let mut best = (Side::Right, usize::MAX);
        let better = |side: Side, best: &mut (Side, usize)| {
            let pins = self.pins_on(side);
            if pins <= best.1 {
                *best = (side, pins);
            }
        };
        if let Some(obstacles) = obstacles {
            let hits = Side::ALL.map(|s| (s, self.hit(s, obstacles)));
            for kind in [Hit::Things, Hit::LevelWires] {
                sides.retain(|&side| {
                    let hit = hits.contains(&(side, Some(kind)));
                    if hit {
                        better(side, &mut best);
                    }
                    !hit
                });
            }
        }
        if let Some(&free) = sides.iter().rev().find(|&&s| self.pins_on(s) == 0) {
            return (free, 0);
        }
        for side in sides {
            better(side, &mut best);
        }
        best
    }

    /// The room for the fields on one side.
    fn area(&self, side: Side) -> Rect {
        let (w, h) = (width(self.body), height(self.body));
        let mut middle = self.body.min + pt(w / 2, h / 2);
        let mut off = pt((w + self.size.x) / 2, (h + self.size.y) / 2);
        if side.is_level() {
            off.x += BESIDE;
        } else {
            off.y += ABOVE;
        }
        let way = side.way();
        middle += pt(way.x * off.x, way.y * off.y);
        let mut at = middle - pt(self.size.x / 2, self.size.y / 2);
        let pins = self
            .pins
            .iter()
            .filter(|(s, _)| *s == side)
            .fold(Rect::EMPTY, |all, (_, r)| all.union(*r));
        if !pins.is_empty() {
            if side.is_level() {
                at.y = pins.min.y - (self.size.y + 2 * ABOVE);
            } else {
                at.x = pins.max.x + 2 * BESIDE;
            }
        }
        Rect { min: at, max: at + self.size }
    }

    fn hit(&self, side: Side, obstacles: &[Obstacle]) -> Option<Hit> {
        let area = self.area(side);
        let page = self.d.drawable();
        let mut hit = None;
        if let Some(page) = page.map(units)
            && !(page.contains(area.min) && page.contains(area.max))
        {
            hit = Some(Hit::Things);
        }
        for o in obstacles.iter().filter(|o| o.area.touches(&area)) {
            let passable = o.level.is_some() && !side.is_level() && hit != Some(Hit::Things);
            hit = Some(if passable { Hit::LevelWires } else { Hit::Things });
        }
        hit
    }

    /// Moves the fields up or down so that they lie between level wires.
    fn fit_between(&mut self, area: &mut Rect, side: Side, obstacles: &[Obstacle]) -> bool {
        if side.is_level() {
            return false;
        }
        let mut offset = None;
        for o in obstacles.iter().filter(|o| o.area.touches(area)) {
            let Some(y) = o.level.filter(|_| o.is_line) else { return false };
            let own = 3 * LINES / 2 - y % LINES;
            if *offset.get_or_insert(own) != own {
                return false;
            }
        }
        if offset.is_none() {
            return false;
        }
        self.size = room(&self.texts, false);
        let shift = pt(0, on_grid(area.min.y, LINES, side == Side::Bottom) - area.min.y);
        *area = Rect { min: area.min + shift, max: area.max + shift };
        true
    }

    /// Everything else on the page.
    fn obstacles(&self) -> Vec<Obstacle> {
        let (d, page) = (self.d, self.d.page);
        let mut areas = Vec::new();
        for part in d.design.parts.iter().filter(|p| p.sheet == d.sheet) {
            let s = d.design.symbol(part);
            if s.node == self.symbol.node {
                continue;
            }
            let place = Place { at: s.at, turn: s.turn };
            if let Some(lib) = page.lib(s) {
                areas.push(place.put_box(symbol_room(lib, part.unit, s.body, true)));
            }
            for f in s.fields.iter().filter(|f| is_seen(part, f)) {
                areas.push(d.field_box(f, &d.field_text(part, s, f), place));
            }
        }
        let pen = d.line_width();
        for m in &page.junctions {
            areas.push(Rect::of([m.at]).grown(if m.diameter > 0 {
                m.diameter / 2
            } else {
                18 * 25_400
            }));
        }
        for m in &page.no_connects {
            areas.push(Rect::of([m.at]).grown((48 * 25_400 + pen) / 2));
        }
        areas.extend(page.bus_entries.iter().map(|b| Rect::of([b.from, b.to]).grown(pen / 2)));
        areas.extend(page.labels.iter().map(|l| self.label_room(l)));
        for f in &page.directives {
            let half = 20 * 25_400;
            let end = f.length + half;
            let way = match (f.vertical, f.style.h_align == HAlign::Right) {
                (false, false) => pt(0, -1),
                (false, true) => pt(0, 1),
                (true, false) => pt(-1, 0),
                (true, true) => pt(1, 0),
            };
            let across = pt(way.y * 2 * half, way.x * 2 * half);
            let tip = f.at + scaled(way, end);
            areas.push(Rect::of([f.at, tip - across, tip + across]));
            areas.extend(self.note_fields(&f.fields));
        }
        for s in &page.sheets {
            let half = s.pen.width.unwrap_or(pen) / 2;
            areas.push(Rect::of([s.at, s.at + s.size]).grown(half));
            areas.extend(self.note_fields(&s.fields));
            areas.extend(s.pins.iter().map(|p| d.port_box(p, &p.name)));
        }
        let mut lines = Vec::new();
        for o in &page.drawings {
            match line_of(o) {
                Some((a, b)) => lines.push((a, b, pen)),
                None => areas.push(extent(o)),
            }
        }
        let wide = |l: &ecad_schematic::Line| {
            l.pen.width.filter(|&w| w > 0).unwrap_or(if l.is_bus { 2 * pen } else { pen })
        };
        lines.extend(page.lines.iter().map(|l| (l.from, l.to, wide(l))));

        let mut all: Vec<Obstacle> = areas
            .into_iter()
            .map(|r| Obstacle { area: units(r), level: None, is_line: false })
            .collect();
        all.extend(lines.into_iter().map(|(a, b, pen)| {
            let mut area = units(Rect::of([a, b]).grown(pen / 2));
            area.max += pt(1, 1);
            Obstacle { area, level: (a.y == b.y).then_some(a.y / UNIT), is_line: true }
        }));
        all
    }

    fn note_fields(&self, fields: &[Field]) -> Vec<Rect> {
        let seen = fields.iter().filter(|f| !f.style.hidden && !f.value.is_empty());
        seen.map(|f| {
            self.d.field_box(f, &self.d.named(f, self.d.shown(&f.value, fields)), Place::PAGE)
        })
        .collect()
    }

    fn label_room(&self, l: &Label) -> Rect {
        let d = self.d;
        let text = d.label_text(l);
        let turn = |p: Pt| l.at + if l.vertical { pt(p.y, -p.x) } else { p };
        let (pen, off) = (own_pen(&l.style), d.text_offset(&l.style));
        let mut r = match l.kind {
            LabelKind::Local => {
                let r = text_box(&text, pt(0, -off), &l.style).grown(pen);
                Rect::of([turn(r.min), turn(r.max), l.at])
            }
            _ => d.label_box(l, &text),
        };
        for f in self.note_fields(&l.fields) {
            r = r.union(f);
        }
        r
    }
}

/// Old files can keep the value of each use of a page apart from the field.
fn is_seen(part: &Part, f: &Field) -> bool {
    let value = if f.name == "Value" { &part.value } else { &f.value };
    !f.style.hidden && !value.is_empty()
}

/// The room for fields above each other: each on whole grid steps, or between wires.
fn room(texts: &[Text], own_height: bool) -> Pt {
    let tall = |t: &Text| if own_height { on_grid(t.size.y, GRID, true) } else { LINES };
    pt(texts.iter().map(|t| t.size.x).max().unwrap_or(0), texts.iter().map(tall).sum())
}

fn used_by(unit: u32, body: u32) -> impl Fn(u32, u32) -> bool {
    move |u, b| (u == 0 || u == unit) && (b == 0 || b == body)
}

/// A symbol's drawings and where its pins meet them, or the whole pins, before it is turned.
fn symbol_room(lib: &LibSymbol, unit: u32, body: u32, whole_pins: bool) -> Rect {
    let used = used_by(unit, body);
    let drawings = lib.drawings.iter().filter(|d| !d.private && used(d.unit, d.body));
    let mut r = drawings.fold(Rect::EMPTY, |all, d| all.union(extent(d)));
    for p in lib.pins.iter().filter(|p| used(p.unit, p.body) && !p.hidden) {
        r.add(p.at + pin_side(p).step(p.length));
        if whole_pins {
            r = r.union(Rect::of([p.at]).grown(PIN_TARGET * UNIT));
        }
    }
    if r.is_empty() { Rect::of([pt(0, 0)]) } else { r }
}

fn line_of(d: &Drawing) -> Option<(Pt, Pt)> {
    match &d.kind {
        DrawingKind::Figure(f) => match &f.geometry {
            ecad_geom::Geometry::Line(a, b) => Some((*a, *b)),
            _ => None,
        },
        _ => None,
    }
}

/// The room of a pin with its texts, in the symbol, in KiCad's units.
fn pin_room(lib: &LibSymbol, p: &LibPin) -> Rect {
    let length = p.length / UNIT;
    let centered = |at: Pt, size: Pt| {
        let min = at - pt(size.x / 2, size.y / 2);
        Rect { min, max: min + size }
    };
    let text = |s: &str, size: Nm| {
        let style = TextStyle {
            size: pt(size, size),
            thickness: None,
            bold: false,
            italic: false,
            hidden: false,
            h_align: HAlign::Center,
            v_align: VAlign::Center,
            line_spacing: 1.0,
            font: None,
            color: None,
        };
        let r = text_size(s, &style);
        // The box of a single line has room below that this one does not.
        let below = round(r.y as f64 * 0.17 / 1.17);
        pt(r.x, r.y - below)
    };
    // For a pin that goes to the right.
    let mut r = Rect::of([pt(0, 0), pt(length, 0)]);
    let outer = p.number_size / UNIT / 2;
    let inner = if p.name_size != 0 { p.name_size / UNIT / 2 } else { outer };
    let ring = centered(pt(length - outer, 0), pt(2 * outer, 2 * outer));
    let clock = Rect { min: pt(length, -inner), max: pt(length + inner, inner) };
    let low = Rect { min: pt(length - 2 * outer, -2 * outer), max: pt(length, 0) };
    r = match p.shape {
        PinShape::Inverted => r.union(ring),
        PinShape::Clock => r.union(clock),
        PinShape::InvertedClock => r.union(ring).union(clock),
        PinShape::InputLow => r.union(low),
        PinShape::ClockLow | PinShape::FallingEdge => r.union(low).union(clock),
        PinShape::NonLogic => r.union(centered(pt(length, 0), pt(2 * outer, 2 * outer))),
        PinShape::Line | PinShape::OutputLow => r,
    };
    let gap = 4 * MIL;
    let has_name = !p.hidden && !lib.names_hidden && !p.name.is_empty();
    if has_name {
        let size = text(&p.name, p.name_size);
        let inside = lib.name_offset / UNIT;
        r = r.union(match inside > 0 {
            true => centered(pt(length + size.x / 2 + inside, 0), size),
            false => centered(pt(length / 2, -size.y / 2 - gap), size),
        });
    }
    if !p.hidden && !lib.numbers_hidden && !p.number.is_empty() {
        let size = text(&p.number, p.number_size);
        let below = has_name && p.name_size > 0 && lib.name_offset == 0;
        let off = size.y / 2 + gap;
        r = r.union(centered(pt(length / 2, if below { off } else { -off }), size));
    }
    let turn = |q: Pt| match p.angle {
        90 => pt(q.y, -q.x),
        180 => pt(-q.x, q.y),
        270 => pt(q.y, q.x),
        _ => q,
    };
    let at = pt(p.at.x / UNIT, p.at.y / UNIT);
    let r = Rect::of([turn(r.min) + at, turn(r.max) + at]);
    r.union(Rect::of([at]).grown(PIN_TARGET)).grown(1)
}
