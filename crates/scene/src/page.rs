//! Draws one page of a schematic. Follows the `Plot` functions of KiCad's schematic editor.

use crate::sink::{Memory, Sink};
use crate::stroke::{Dashes, Look, bezier, path};
use crate::{Ink, Scene, Source, Surface, Word, ending};
use ecad_board::{LayerSet, NetId};
use ecad_geom::{Angle, Arc, Chain, Color, Fill, Geometry, HAlign, LineStyle, Nm, Pt, Rect, VAlign, Vec2, pt, round};
use ecad_project::DrawingRules;
use ecad_schematic::{
    Classes, Design, Directive, Drawing, DrawingKind, Field, Figure, FlagShape, Item, Label, LabelKind, LibPin,
    LibSymbol, Mark, Note, NoteBox, NetClass, Page, Paint, Part, Pen, PinKind, PinShape, PlacedPin, Power, Shape,
    SheetPin, SheetSymbol, Symbol, Table, TextStyle, Turn, unescape,
};
use ecad_text::{Align, Style, pen_width};

const MIL: Nm = 25_400;
const SYMBOL_LINE: Nm = 6 * MIL;
const WIRE: Nm = 6 * MIL;
/// One dot of a printer with 300 dots per inch.
pub(crate) const THINNEST: Nm = 84_700;
const BUS: Nm = 12 * MIL;
const NO_CONNECT: Nm = 48 * MIL;
/// Half the size of the cross on pins that must stay open.
const OPEN_PIN: Nm = 15 * MIL;
const FLAG: Nm = 20 * MIL;
/// Between a pin and its texts, beside the offset for all texts.
const PIN_TEXT_GAP: Nm = 4 * MIL;
/// The file version of KiCad 11, which has a dot at every junction.
const NEWEST: u32 = 20261130;
/// How far above its position KiCad draws plain text.
const NOTE_LIFT: Nm = 250_000;

/// Turns the page that `sheet` shows into simple shapes, one sheet of them for each ink.
/// `classes` gives wires their widths and colours.
pub fn build_page(design: &Design, classes: &Classes, sheet: usize) -> Scene {
    let mut d = Drawer { classes: Some(classes), ..Drawer::new(design, sheet) };
    d.page();
    Sink::finish(vec![d.sink], LayerSet::EMPTY, &mut Memory::default())
}

/// All that is written on a page, line by line.
pub fn page_words(design: &Design, classes: &Classes, sheet: usize) -> Vec<Word> {
    let new = Drawer::new(design, sheet);
    let mut d = Drawer { classes: Some(classes), words: Some(Vec::new()), ..new };
    d.page();
    d.words.unwrap_or_default()
}

pub(crate) struct Drawer<'a> {
    /// Collects the texts if it is there.
    pub(crate) words: Option<Vec<Word>>,
    pub sink: Sink,
    pub design: &'a Design,
    classes: Option<&'a Classes>,
    pub page: &'a Page,
    pub sheet: usize,
    rules: &'a DrawingRules,
}

/// Text that has found its place.
pub(crate) struct Line<'a> {
    pub text: &'a str,
    pub at: Pt,
    /// Degrees, counter-clockwise.
    pub angle: f64,
    pub h_align: HAlign,
    pub v_align: VAlign,
    pub size: Pt,
    pub pen: Nm,
    pub italic: bool,
    pub spacing: f64,
}

/// A symbol's place on the page.
#[derive(Clone, Copy)]
pub(crate) struct Place {
    pub at: Pt,
    pub turn: Turn,
}

impl Place {
    pub const PAGE: Place = Place { at: pt(0, 0), turn: Turn::NONE };

    fn put(self, p: Pt) -> Pt {
        self.at + self.turn.apply(p)
    }

    pub fn put_box(self, r: Rect) -> Rect {
        Rect::of([self.put(r.min), self.put(r.max)])
    }

    /// Text that was level now runs up the page, and the other way round.
    fn tips_text(self) -> bool {
        self.turn.y.0 != 0
    }
}

/// The way from a pin's or label's position to its body.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Left,
    Up,
    Right,
    Down,
}

impl Side {
    /// `vertical` text that starts at its position goes up from there.
    fn of(vertical: bool, h_align: HAlign) -> Side {
        match (vertical, h_align == HAlign::Right) {
            (true, true) => Side::Down,
            (true, false) => Side::Up,
            (false, true) => Side::Left,
            (false, false) => Side::Right,
        }
    }

    fn toward(d: Pt) -> Side {
        match d {
            Pt { x: 0, y } if y > 0 => Side::Down,
            Pt { x: 0, .. } => Side::Up,
            Pt { x, .. } if x < 0 => Side::Left,
            _ => Side::Right,
        }
    }

    /// Turns a figure that was drawn for `Left`.
    fn turn(self, p: Pt) -> Pt {
        match self {
            Side::Left => p,
            Side::Up => pt(-p.y, p.x),
            Side::Right => -p,
            Side::Down => pt(p.y, -p.x),
        }
    }

    pub fn step(self, length: Nm) -> Pt {
        self.turn(pt(-length, 0))
    }

    fn is_vertical(self) -> bool {
        matches!(self, Side::Up | Side::Down)
    }
}

fn ink(ink: Ink) -> Surface {
    Surface::Ink(ink, None)
}

fn colored(ink: Ink, color: Option<Color>) -> Surface {
    Surface::Ink(ink, color)
}

/// The pen for boxes and distances, which does not follow the project.
pub(crate) fn own_pen(s: &TextStyle) -> Nm {
    pen_width(s.size, s.thickness, s.bold)
}

pub(crate) fn text_box(text: &str, at: Pt, s: &TextStyle) -> Rect {
    ecad_text::bounds(text, at, &style(&Line {
        text,
        at,
        angle: 0.0,
        h_align: s.h_align,
        v_align: s.v_align,
        size: s.size,
        pen: own_pen(s),
        italic: s.italic,
        spacing: s.line_spacing,
    }))
}

pub(crate) fn style(l: &Line) -> Style {
    Style {
        size: l.size,
        pen: l.pen,
        angle: ecad_geom::Angle(l.angle),
        mirror: false,
        italic: l.italic,
        h_align: match l.h_align {
            HAlign::Left => Align::Start,
            HAlign::Center => Align::Center,
            HAlign::Right => Align::End,
        },
        v_align: match l.v_align {
            VAlign::Top => Align::Start,
            VAlign::Center => Align::Center,
            VAlign::Bottom => Align::End,
        },
        line_spacing: l.spacing,
    }
}

/// Draws a text, and adds it to `words`.
pub(crate) fn put_text(sink: &mut Sink, words: Option<&mut Vec<Word>>, s: Surface, l: &Line, thinnest: Nm) {
    let style = style(l);
    if let Some(words) = words {
        let lines = ecad_text::lines(l.text, l.at, &style).into_iter();
        words.extend(lines.filter(|l| !l.text.trim().is_empty()).map(|line| Word {
            text: line.text,
            at: line.start,
            angle: style.angle,
            width: line.width,
            height: style.size.y,
        }));
    }
    let pen = l.pen.max(thinnest) as f64;
    ecad_text::layout(l.text, l.at, &style, |stroke| {
        if let [p] = stroke {
            sink.disc(s, *p, pen);
        }
        for w in stroke.windows(2) {
            sink.line(s, w[0], w[1], pen);
        }
    });
}

fn swap_h(a: HAlign) -> HAlign {
    match a {
        HAlign::Left => HAlign::Right,
        HAlign::Center => HAlign::Center,
        HAlign::Right => HAlign::Left,
    }
}

fn swap_v(a: VAlign) -> VAlign {
    match a {
        VAlign::Top => VAlign::Bottom,
        VAlign::Center => VAlign::Center,
        VAlign::Bottom => VAlign::Top,
    }
}

impl<'a> Drawer<'a> {
    pub fn new(design: &'a Design, sheet: usize) -> Drawer<'a> {
        let (page, rules) = (design.page(sheet), &design.project.drawing);
        Drawer { words: None, sink: Sink::new(), design, classes: None, page, sheet, rules }
    }

    /// The pen for lines that do not name one.
    pub fn line_width(&self) -> Nm {
        self.rules.line_width
    }

    fn begin(&mut self, node: ecad_sexpr::NodeId) {
        self.sink.begin(Source::Node(node), NetId(0));
    }

    fn page(&mut self) {
        self.frame();
        let page = self.page;
        for i in page.images() {
            self.begin(i.node);
            let s = Surface::Ink(Ink::Picture, None);
            self.sink.picture(s, i.at, Angle(i.angle), i.opacity, i.scale, &i.picture);
        }
        for d in &page.drawings {
            self.page_drawing(d);
        }
        for (i, s) in page.sheets.iter().enumerate() {
            let below = self.design.below(self.sheet, i);
            self.sheet(below.and_then(|b| self.design.sheet_symbol(b)).unwrap_or(s));
        }
        for (i, l) in page.lines.iter().enumerate() {
            self.begin(l.node);
            let class = self.class(Item::Line(i as u32));
            self.wire(if l.is_bus { Ink::Bus } else { Ink::Wire }, l.from, l.to, l.pen, class);
        }
        for (i, e) in page.bus_entries.iter().enumerate() {
            self.begin(e.node);
            self.wire(Ink::Wire, e.from, e.to, e.pen, self.class(Item::BusEntry(i as u32)));
        }
        let parts = &self.design.parts[self.design.sheets[self.sheet].parts.clone()];
        for part in parts {
            self.symbol(part, self.design.symbol(part));
        }
        for (i, l) in page.labels.iter().enumerate() {
            self.label(l, self.class(Item::Label(i as u32)));
        }
        for (i, f) in page.directives.iter().enumerate() {
            self.directive(f, self.class(Item::Directive(i as u32)));
        }
        for m in &page.no_connects {
            self.begin(m.node);
            self.cross(ink(Ink::NoConnect), m.at, NO_CONNECT / 2, self.rules.line_width);
        }
        for (i, m) in page.junctions.iter().enumerate() {
            self.junction(m, self.class(Item::Junction(i as u32)));
        }
        // Older files leave some dots out. KiCad adds them when it opens one.
        if self.design.version() < NEWEST {
            for at in page.missing_junctions() {
                let mark = |node| Mark { node, at, diameter: 0, color: None };
                if let Some(on) = page.lines.iter().position(|l| l.from == at || l.to == at) {
                    let class = self.class(Item::Line(on as u32));
                    self.junction(&mark(page.lines[on].node), class);
                    continue;
                }
                // Only pins meet here.
                let points = page.connection_points();
                let is_here = |s: &&Symbol| points.get(&s.node).is_some_and(|p| p.contains(&at));
                if let Some(s) = page.symbols.iter().find(is_here) {
                    self.junction(&mark(s.node), None);
                }
            }
        }
    }

    fn class(&self, item: Item) -> Option<&'a NetClass> {
        self.classes?.of(self.sheet, item).map(|(_, class)| class)
    }

    fn wire(&mut self, i: Ink, from: Pt, to: Pt, pen: Pen, class: Option<&NetClass>) {
        let (own, usual) = match i {
            Ink::Bus => (class.and_then(|c| c.bus_width), BUS),
            _ => (class.and_then(|c| c.wire_width), WIRE),
        };
        let color = pen.color.or(class.and_then(|c| c.wire_color));
        let style = pen.style.or(class.and_then(|c| c.wire_style));
        self.stroke(colored(i, color), from, to, pen.width.or(own).unwrap_or(usual), style);
    }

    fn stroke(&mut self, s: Surface, a: Pt, b: Pt, width: Nm, style: Option<LineStyle>) {
        self.sink.drawing(s, &Geometry::Line(a, b), self.look(width, style));
    }

    pub fn look(&self, width: Nm, style: Option<LineStyle>) -> Look {
        let dashes = Dashes { dash: self.rules.dash, gap: self.rules.gap, restart: false };
        let width = if width > 0 { width.max(THINNEST) } else { width };
        Look { width, style: style.unwrap_or_default(), fill: Fill::None, dashes, grow: 0 }
    }

    pub fn line(&mut self, s: Surface, a: Pt, b: Pt, width: Nm) {
        self.sink.line(s, a.vec(), b.vec(), width as f64);
    }

    fn cross(&mut self, s: Surface, at: Pt, half: Nm, width: Nm) {
        self.line(s, at + pt(-half, -half), at + pt(half, half), width);
        self.line(s, at + pt(half, -half), at + pt(-half, half), width);
    }

    fn junction(&mut self, m: &Mark, class: Option<&NetClass>) {
        let size = match m.diameter {
            0 => round(WIRE as f64 * self.rules.junction).max(100),
            d => d,
        };
        let wire = class.and_then(|c| c.wire_width).unwrap_or(WIRE);
        // The smallest size stands for no dot at all.
        let size = if size == 100 { size } else { size.max(round(wire as f64 * 1.7)) };
        let color = m.color.or(class.and_then(|c| c.wire_color));
        self.begin(m.node);
        self.sink.disc(colored(Ink::Junction, color), m.at.vec(), size as f64);
    }

    pub fn text(&mut self, s: Surface, l: &Line) {
        put_text(&mut self.sink, self.words.as_mut(), s, l, THINNEST);
    }

    /// Text with its own alignment.
    fn styled<'t>(&self, text: &'t str, at: Pt, vertical: bool, s: &TextStyle) -> Line<'t> {
        let thickness = s.thickness.or((!s.bold).then_some(self.rules.line_width));
        Line {
            text,
            at,
            angle: if vertical { 90.0 } else { 0.0 },
            h_align: s.h_align,
            v_align: s.v_align,
            size: s.size,
            pen: pen_width(s.size, thickness, s.bold),
            italic: s.italic,
            spacing: s.line_spacing,
        }
    }

    pub fn shown(&self, text: &str, fields: &[Field]) -> String {
        self.design.shown(&unescape(text), self.sheet, fields)
    }

    fn page_drawing(&mut self, d: &Drawing) {
        self.begin(d.node);
        match &d.kind {
            DrawingKind::Figure(f) => {
                self.figure(f, Place::PAGE, (Ink::NoteFill, Ink::Note), self.rules.line_width);
            }
            DrawingKind::RuleArea(f) => {
                self.figure(f, Place::PAGE, (Ink::NoteFill, Ink::RuleArea), self.rules.line_width);
            }
            DrawingKind::Note(n) => {
                let text = self.shown(&n.text, &[]);
                let line = self.styled(&text, n.at + pt(0, -NOTE_LIFT), n.vertical, &n.style);
                self.text(colored(Ink::Note, n.style.color), &line);
            }
            DrawingKind::Box(b) => {
                let text = self.shown(&b.text, &[]);
                self.note_box(b, &text, Place::PAGE, (Ink::NoteFill, Ink::Note), self.rules.line_width);
            }
            DrawingKind::Table(t) => self.table(t),
        }
    }

    /// `inks` are for the area and for the lines.
    fn figure(&mut self, f: &Figure, place: Place, inks: (Ink, Ink), usual: Nm) {
        let (geometry, closed) = placed(&f.geometry, f.closed, place);
        self.paint(&geometry, f.fill, f.pen, inks, usual);
        let width = f.pen.width.unwrap_or(usual);
        if width <= 0 {
            return;
        }
        let s = colored(inks.1, f.pen.color);
        let look = self.look(width, f.pen.style);
        if let (false, Geometry::Polygon(chain)) = (closed, &geometry) {
            return self.open_line(s, chain.points(), &f.ends, look);
        }
        // KiCad starts the dashes of arcs at the end that lies clockwise.
        let mut geometry = geometry;
        if let (Geometry::Arc(a), [None, None]) = (&mut geometry, &f.ends)
            && (a.end - a.start).vec().cross((a.mid - a.start).vec()) < 0.0
        {
            std::mem::swap(&mut a.start, &mut a.end);
        }
        if let Some(body) = ending::body(&geometry, &f.ends, width) {
            self.sink.drawing(s, &body, look);
        }
        self.sink.line_ends(s, &geometry, &f.ends, width);
    }

    fn paint(&mut self, g: &Geometry, fill: Paint, pen: Pen, inks: (Ink, Ink), usual: Nm) {
        let s = match fill {
            Paint::None => return,
            Paint::Outline => colored(inks.1, pen.color),
            Paint::Body => ink(inks.0),
            Paint::Color(None) => ink(inks.1),
            Paint::Color(color) => colored(inks.0, color),
            Paint::Hatch(_, color) => colored(inks.1, color),
        };
        let (mut points, _) = path(g);
        if let Paint::Hatch(kind, _) = fill {
            let width = pen.width.unwrap_or(usual) / 2;
            return self.sink.hatch(s, &points, width, 40.0 * width as f64, kind);
        }
        points.dedup();
        self.sink.polygon(s, points);
    }

    fn open_line(&mut self, s: Surface, points: &[Pt], ends: &[Option<ecad_geom::LineEnd>; 2], look: Look) {
        let count = points.len().saturating_sub(1);
        for (i, w) in points.windows(2).enumerate() {
            let line = Geometry::Line(w[0], w[1]);
            let ends = [ends[0].filter(|_| i == 0), ends[1].filter(|_| i + 1 == count)];
            if let Some(body) = ending::body(&line, &ends, look.width) {
                self.sink.drawing(s, &body, look);
            }
            self.sink.line_ends(s, &line, &ends, look.width);
        }
    }

    fn note_box(&mut self, b: &NoteBox, text: &str, place: Place, inks: (Ink, Ink), usual: Nm) {
        let area = place.put_box(Rect::of([b.from, b.to]));
        let g = Geometry::Rect { a: area.min, b: area.max, radius: 0, angle: ecad_geom::Angle::ZERO };
        self.paint(&g, b.fill, b.pen, inks, usual);
        let width = b.pen.width.unwrap_or(usual);
        if width > 0 {
            let look = self.look(width, b.pen.style);
            self.sink.drawing(colored(inks.1, b.pen.color), &g, look);
        }
        let own = Rect::of([b.from, b.to]);
        let m = b.margins;
        let column = match b.vertical {
            true => own.size().1 - (m.top + m.bottom) as i64,
            false => own.size().0 - (m.left + m.right) as i64,
        };
        let text = ecad_text::wrap(text, column as Nm - own_pen(&b.style), b.style.size);
        let vertical = b.vertical != place.tips_text();
        let middle = |a: Nm, b: Nm| (a + b) / 2;
        let (left, right) = (area.min.x + m.left, area.max.x - m.right);
        let (top, bottom) = (area.min.y + m.top, area.max.y - m.bottom);
        let (h, v) = (b.style.h_align, b.style.v_align);
        let at = if vertical {
            let y = match h {
                HAlign::Left => bottom,
                HAlign::Center => middle(area.min.y, area.max.y),
                HAlign::Right => top,
            };
            let x = match v {
                VAlign::Top => left,
                VAlign::Center => middle(area.min.x, area.max.x),
                VAlign::Bottom => right,
            };
            pt(x, y)
        } else {
            let x = match h {
                HAlign::Left => left,
                HAlign::Center => middle(area.min.x, area.max.x),
                HAlign::Right => right,
            };
            let y = match v {
                VAlign::Top => top,
                VAlign::Center => middle(area.min.y, area.max.y),
                VAlign::Bottom => bottom,
            };
            pt(x, y)
        };
        let line = self.styled(&text, at, vertical, &b.style);
        self.text(colored(inks.1, b.style.color), &line);
    }

    fn table(&mut self, t: &Table) {
        const NO_LINE: Pen = Pen { width: Some(-1), style: None, color: None };
        for c in t.cells.iter().filter(|c| c.span.0 > 0 && c.span.1 > 0) {
            let text = self.shown(&c.text, &[]);
            let bare = NoteBox { pen: NO_LINE, ..c.clone() };
            self.note_box(&bare, &text, Place::PAGE, (Ink::NoteFill, Ink::Note), 0);
        }
        let rows = t.cells.len() / t.columns;
        let vertical = t.cells.first().is_some_and(|c| c.vertical);
        // Seen along the text: top left, top right, bottom right, bottom left.
        let corners = |c: &NoteBox| {
            let r = Rect::of([c.from, c.to]);
            let (a, b) = (r.min, r.max);
            match vertical {
                true => [pt(a.x, b.y), a, pt(b.x, a.y), b],
                false => [a, pt(b.x, a.y), b, pt(a.x, b.y)],
            }
        };
        let mut line = |a, b, pen: Pen| {
            let width = pen.width.unwrap_or(self.rules.line_width);
            self.stroke(colored(Ink::Note, pen.color), a, b, width, pen.style);
        };
        for (i, c) in t.cells.iter().enumerate() {
            let (row, column) = (i / t.columns, i % t.columns);
            let k = corners(c);
            let pen = |inner: bool, pen| match (row == 0 && t.header, inner) {
                (true, _) => Some(t.outline_pen),
                (_, true) => Some(pen),
                _ => None,
            };
            if c.span.0 > 0 && column + (c.span.0 as usize) < t.columns
                && let Some(pen) = pen(t.column_lines, t.line_pen)
            {
                line(k[1], k[2], pen);
            }
            if c.span.1 > 0 && row + (c.span.1 as usize) < rows
                && let Some(pen) = pen(t.row_lines, t.line_pen)
            {
                line(k[2], k[3], pen);
            }
        }
        if t.outline && t.outline_pen.width.is_none_or(|w| w > 0) && rows > 0 {
            let at = |row: usize, column: usize| corners(&t.cells[row * t.columns + column]);
            let ends = [
                at(0, 0)[0],
                at(0, t.columns - 1)[1],
                at(rows - 1, t.columns - 1)[2],
                at(rows - 1, 0)[3],
            ];
            for i in 0..4 {
                line(ends[i], ends[(i + 1) % 4], t.outline_pen);
            }
        }
    }

    fn label(&mut self, l: &Label, class: Option<&NetClass>) {
        self.begin(l.node);
        let i = match l.kind {
            LabelKind::Local => Ink::LocalLabel,
            LabelKind::Global => Ink::GlobalLabel,
            LabelKind::Hierarchical => Ink::SheetLabel,
        };
        let color = class.and_then(|c| c.wire_color);
        let s = colored(i, l.style.color.or(color));
        let side = Side::of(l.vertical, l.style.h_align);
        let text = self.label_text(l);
        let mut shift = pt(0, 0);
        match l.kind {
            LabelKind::Local => {
                let up = self.text_offset(&l.style) + own_pen(&l.style);
                let at = l.at + if l.vertical { pt(-up, 0) } else { pt(0, -up) };
                let line = self.styled(&text, at, l.vertical, &l.style);
                self.text(s, &line);
            }
            LabelKind::Hierarchical => self.port(s, l.at, l.shape, side, &text, &l.style),
            LabelKind::Global => shift = self.global_label(s, l, side, &text),
        }
        let refs = |f: &Field| f.name == "Intersheetrefs";
        let fields = l.fields.iter().filter(|f| match l.kind == LabelKind::Global && refs(f) {
            true => self.rules.sheet_refs.shown,
            false => !f.style.hidden,
        });
        let shown = |s: &Self, f: &Field| s.design.label_value(&unescape(&f.value), s.sheet, l);
        self.fields(fields, shift, shown, |_| Ink::Field, color);
    }

    /// Returns how far the text is from the label's position.
    fn global_label(&mut self, s: Surface, l: &Label, side: Side, text: &str) -> Pt {
        let size = l.style.size;
        let margin = round(self.rules.label_margin * size.y as f64);
        let room = match l.shape {
            Shape::Input | Shape::Bidirectional | Shape::TriState => size.y as i64 * 3 / 4,
            _ => 0,
        };
        // On the middle of an `E` rather than an `R`, to leave room for an overbar.
        let down = (size.y as f64 * 0.0715) as Nm;
        let step = side.step(margin + room as Nm);
        let shift = if l.vertical { pt(down, step.y) } else { pt(step.x, down) };
        let line = self.styled(text, l.at + shift, l.vertical, &l.style);
        let pen = line.pen;
        self.text(s, &line);
        self.sink.polyline(s, self.global_outline(l, side, text), pen);
        shift
    }

    fn global_outline(&self, l: &Label, side: Side, text: &str) -> [Pt; 7] {
        let size = l.style.size;
        let margin = round(self.rules.label_margin * size.y as f64);
        let half = size.y / 2 + margin;
        let own = own_pen(&l.style);
        let x = text_box(text, l.at, &l.style).size().0 as Nm + 2 * margin + own + 300;
        let y = half + own + 300;
        let (tip, tail) = match l.shape {
            Shape::Input => (half, 0),
            Shape::Output => (0, half),
            Shape::Bidirectional | Shape::TriState => (half, half),
            Shape::Passive => (0, 0),
        };
        let outline = [(tip, 0), (0, -y), (-x, -y), (-x - tail, 0), (-x, y), (0, y), (tip, 0)];
        outline.map(|(x, y)| l.at + side.turn(pt(x - tip, y)))
    }

    /// The text and the outline of a hierarchical label or a sheet pin.
    fn port(&mut self, s: Surface, at: Pt, shape: Shape, side: Side, text: &str, style: &TextStyle) {
        let away = side.step(self.text_offset(style) + style.size.x);
        let line = self.styled(text, at + away, side.is_vertical(), style);
        let pen = line.pen;
        self.text(s, &line);
        let outline: &[(Nm, Nm)] = match shape {
            Shape::Input => &[(0, 0), (-1, -1), (-2, -1), (-2, 1), (-1, 1), (0, 0)],
            Shape::Output => &[(-2, 0), (-1, 1), (0, 1), (0, -1), (-1, -1), (-2, 0)],
            Shape::Bidirectional | Shape::TriState => &[(0, 0), (-1, -1), (-2, 0), (-1, 1), (0, 0)],
            Shape::Passive => &[(0, -1), (-2, -1), (-2, 1), (0, 1), (0, -1)],
        };
        let half = style.size.y / 2;
        self.sink.polyline(s, outline.iter().map(|&(x, y)| at + side.turn(pt(x * half, y * half))), pen);
    }

    /// The room a sheet pin takes.
    pub fn port_box(&self, p: &SheetPin, text: &str) -> Rect {
        let side = Side::of(p.vertical, p.style.h_align);
        self.flag_box(p.at, side, &p.style, text)
    }

    fn flag_box(&self, at: Pt, side: Side, style: &TextStyle, text: &str) -> Rect {
        let height = style.size.y + own_pen(style) + self.text_offset(style);
        let length = text_box(text, at, style).size().0 as Nm + height;
        let back = 12 * MIL;
        Rect::of([pt(back, -height / 2), pt(back - length, height / 2)].map(|k| at + side.turn(k)))
    }

    /// The room a global or hierarchical label takes, without its fields.
    pub fn label_box(&self, l: &Label, text: &str) -> Rect {
        let side = Side::of(l.vertical, l.style.h_align);
        match l.kind {
            LabelKind::Global => Rect::of(self.global_outline(l, side, text)).grown(own_pen(&l.style) / 2),
            _ => self.flag_box(l.at, side, &l.style, text),
        }
    }

    pub fn label_text(&self, l: &Label) -> String {
        self.design.label_value(&unescape(&l.text), self.sheet, l)
    }

    pub fn text_offset(&self, s: &TextStyle) -> Nm {
        round(self.rules.text_offset * s.size.y as f64)
    }

    fn directive(&mut self, f: &Directive, class: Option<&NetClass>) {
        self.begin(f.node);
        let color = class.and_then(|c| c.wire_color);
        let s = colored(Ink::Flag, f.style.color.or(color));
        let side = Side::of(f.vertical, f.style.h_align);
        let pen = self.styled("", f.at, false, &f.style).pen;
        let put = |x, y| f.at + side.turn(pt(x, y));
        let size = match f.shape {
            FlagShape::Dot => round(FLAG as f64 * 0.7),
            FlagShape::Rectangle => round(FLAG as f64 * 0.8),
            _ => FLAG,
        };
        self.line(s, f.at, put(0, f.length - size), pen);
        let (near, far) = (f.length - size, f.length + size);
        let center = put(0, f.length);
        match f.shape {
            FlagShape::Dot => self.sink.disc(s, center.vec(), 2.0 * size as f64),
            FlagShape::Round => self.ring(s, center, size, pen),
            FlagShape::Diamond => {
                let k = [(0, near), (-2 * FLAG, f.length), (0, far), (2 * FLAG, f.length), (0, near)];
                self.sink.polyline(s, k.map(|(x, y)| put(x, y)), pen);
            }
            FlagShape::Rectangle => {
                let w = 2 * size;
                let k = [(-w, near), (-w, far), (w, far), (w, near), (-w, near)];
                self.sink.polyline(s, k.map(|(x, y)| put(x, y)), pen);
            }
        }
        let fields = f.fields.iter().filter(|f| !f.style.hidden);
        self.fields(fields, pt(0, 0), |s, o| s.shown(&o.value, &f.fields), |_| Ink::Field, color);
    }

    fn ring(&mut self, s: Surface, center: Pt, radius: Nm, pen: Nm) {
        let look = self.look(pen, None);
        self.sink.drawing(s, &Geometry::Circle { center, radius }, look);
    }

    /// Fields that are not turned with what they belong to.
    fn fields<'f>(
        &mut self,
        fields: impl Iterator<Item = &'f Field>,
        shift: Pt,
        shown: impl Fn(&Self, &Field) -> String,
        which: impl Fn(&Field) -> Ink,
        usual: Option<Color>,
    ) {
        for f in fields {
            let text = self.named(f, shown(self, f));
            if text.is_empty() {
                continue;
            }
            self.begin(f.node);
            let line = self.styled(&text, f.at + shift, f.vertical, &f.style);
            self.text(colored(which(f), f.style.color.or(usual)), &line);
        }
    }

    pub fn named(&self, f: &Field, value: String) -> String {
        if f.show_name { format!("{}: {value}", f.name) } else { value }
    }

    fn sheet(&mut self, s: &SheetSymbol) {
        self.begin(s.node);
        let (a, b) = (s.at, s.at + s.size);
        let g = Geometry::Rect { a, b, radius: 0, angle: ecad_geom::Angle::ZERO };
        let fill = match s.fill {
            Paint::Color(color) => color,
            _ => None,
        };
        self.sink.polygon(colored(Ink::SheetFill, fill), path(&g).0);
        let look = self.look(s.pen.width.unwrap_or(self.rules.line_width), None);
        self.sink.drawing(colored(Ink::Sheet, s.pen.color), &g, look);
        let index = self.page.sheets.iter().position(|o| o.node == s.node).unwrap_or(0);
        let below = self.design.below(self.sheet, index).unwrap_or(self.sheet);
        for p in &s.pins {
            self.begin(p.node);
            let side = Side::of(p.vertical, p.style.h_align);
            // An input of the page below is an outgoing arrow seen from here.
            let shape = match p.shape {
                Shape::Input => Shape::Output,
                Shape::Output => Shape::Input,
                other => other,
            };
            let text = self.design.shown(&unescape(&p.name), below, &[]);
            self.port(colored(Ink::SheetPin, p.style.color), p.at, shape, side, &text, &p.style);
        }
        let fields = s.fields.iter().filter(|f| !f.style.hidden);
        let shown = |d: &Self, f: &Field| d.shown(&f.value, &s.fields);
        self.fields(fields, pt(0, 0), shown, |f| match f.name.as_str() {
            "Sheetname" | "Sheet name" => Ink::SheetName,
            "Sheetfile" | "Sheet file" => Ink::SheetFile,
            _ => Ink::SheetField,
        }, None);
        if s.dnp && self.rules.dnp_marks {
            self.begin(s.node);
            let half = s.pen.width.unwrap_or(self.rules.line_width) / 2;
            let body = Rect::of([a, b]);
            let body = Rect { min: body.min - pt(half, half), max: body.max + pt(half, half) };
            let mut whole = body;
            for f in s.fields.iter().filter(|f| !f.style.hidden) {
                let text = self.named(f, self.shown(&f.value, &s.fields));
                whole = whole.union(self.field_box(f, &text, Place::PAGE));
            }
            for p in &s.pins {
                let text = self.design.shown(&unescape(&p.name), below, &[]);
                whole = whole.union(self.port_box(p, &text));
            }
            self.not_fitted(body, whole);
        }
    }

    /// Crosses out `body`, a little larger if the pins reach further out.
    fn not_fitted(&mut self, body: Rect, pins: Rect) {
        let reach = |a: Nm, b: Nm, c: Nm, d: Nm| (a - b).max(c - d) as f64;
        let x = reach(body.min.x, pins.min.x, pins.max.x, body.max.x);
        let y = reach(body.min.y, pins.min.y, pins.max.y, body.max.y);
        let x = (x * 0.6).max(y * 0.3);
        let y = (y * 0.6).max(x * 0.3);
        let grow = pt(round(x), round(y));
        let (a, b) = (body.min - grow, body.max + grow);
        let s = ink(Ink::NotFitted);
        self.line(s, a, b, 3 * SYMBOL_LINE);
        self.line(s, pt(b.x, a.y), pt(a.x, b.y), 3 * SYMBOL_LINE);
    }

    fn symbol(&mut self, part: &Part, s: &Symbol) {
        let place = Place { at: s.at, turn: s.turn };
        let Some(lib) = self.page.lib(s) else { return };
        let used = |unit: u32, body: u32| (unit == 0 || unit == part.unit) && (body == 0 || body == s.body);
        let drawings: Vec<&Drawing> =
            lib.drawings.iter().filter(|d| !d.private && used(d.unit, d.body)).collect();
        self.begin(s.node);
        for d in &drawings {
            self.symbol_drawing(s, d, place);
        }
        for (i, p) in lib.pins.iter().enumerate() {
            if used(p.unit, p.body) && !p.hidden {
                self.sink.begin(Source::Pin { symbol: part.symbol as u32, pin: i as u32 }, NetId(0));
                self.pin(lib, &s.place(i, p), place);
            }
        }
        for f in s.fields.iter().filter(|f| !f.style.hidden) {
            self.symbol_field(part, s, f, place, lib.power);
        }
        if s.dnp && self.rules.dnp_marks {
            self.begin(s.node);
            let pins = || lib.pins.iter().filter(|p| used(p.unit, p.body) && !p.hidden);
            let mut body = drawings.iter().fold(Rect::EMPTY, |all, d| all.union(extent(d)));
            for p in pins() {
                body.add(p.at + pin_side(p).step(p.length));
            }
            let whole = pins().fold(body, |all, p| all.union(pin_extent(p)));
            self.not_fitted(place.put_box(body), place.put_box(whole));
        }
    }

    fn symbol_drawing(&mut self, s: &Symbol, d: &Drawing, place: Place) {
        let inks = (Ink::BodyFill, Ink::Body);
        match &d.kind {
            DrawingKind::Figure(f) => self.figure(f, place, inks, SYMBOL_LINE),
            DrawingKind::Note(n) if !n.style.hidden => {
                let text = self.design.symbol_value(s, &unescape(&n.text), self.sheet);
                self.symbol_note(n, &text, place);
            }
            DrawingKind::Box(b) => {
                let text = self.design.symbol_value(s, &unescape(&b.text), self.sheet);
                self.note_box(b, &text, place, inks, SYMBOL_LINE);
            }
            _ => {}
        }
    }

    fn symbol_note(&mut self, n: &Note, text: &str, place: Place) {
        let t = place.turn;
        let vertical = n.vertical == (t.x.0 != 0);
        let mut line = self.styled(text, place.put(n.at), vertical, &n.style);
        // The text is never upside down or mirrored, so its alignment has to change instead.
        let back = match (n.vertical, vertical) {
            (false, false) => t.x.0 < 0,
            (false, true) => t.y.0 > 0,
            (true, false) => t.x.1 > 0,
            (true, true) => t.y.1 < 0,
        };
        if back {
            line.h_align = swap_h(line.h_align);
        }
        if t.is_mirrored() && !n.vertical == (t.x.0 > 0) {
            line.v_align = swap_v(line.v_align);
        }
        self.text(colored(Ink::Body, n.style.color), &line);
    }

    fn symbol_field(&mut self, part: &Part, s: &Symbol, f: &Field, place: Place, power: Power) {
        let i = match f.name.as_str() {
            "Reference" => Ink::Reference,
            "Value" => Ink::Value,
            _ => Ink::Field,
        };
        let text = self.field_text(part, s, f);
        if text.is_empty() {
            return;
        }
        self.begin(f.node);
        let area = self.field_box(f, &text, place);
        let vertical = f.vertical != place.tips_text();
        let middle = pt((area.min.x + area.max.x) / 2, (area.min.y + area.max.y) / 2);
        let mut line = self.styled(&text, middle, vertical, &f.style);
        (line.h_align, line.v_align) = (HAlign::Center, VAlign::Center);
        let s = colored(i, f.style.color);
        self.text(s, &line);
        if power == Power::Local && f.name == "Value" {
            self.local_power(s, area, vertical);
        }
    }

    /// What a field of a symbol says.
    pub fn field_text(&self, part: &Part, s: &Symbol, f: &Field) -> String {
        let value = match f.name.as_str() {
            "Reference" => unescape(&self.design.reference_with_unit(part)),
            "Value" => unescape(&part.value),
            _ => self.design.symbol_value(s, &unescape(&f.value), self.sheet),
        };
        self.named(f, value)
    }

    /// The room a field takes on the page.
    pub fn field_box(&self, f: &Field, text: &str, place: Place) -> Rect {
        let r = text_box(text, pt(0, 0), &f.style);
        let turn = |p: Pt| if f.vertical { pt(p.y, -p.x) } else { p };
        let moved = Place { at: f.at, ..place };
        Rect::of([moved.put(turn(r.min)), moved.put(turn(r.max))])
    }

    /// The pin on a map that marks power names of one sheet only.
    fn local_power(&mut self, s: Surface, area: Rect, vertical: bool) {
        let (w, h) = (area.size().0 as f64, area.size().1 as f64);
        let (a, b) = (area.min.vec(), area.max.vec());
        let (at, size) = match vertical {
            true => (Vec2::new(b.x - w / 6.0, b.y + w / 2.0), w / 1.5),
            false => (Vec2::new(a.x - h / 2.0, b.y - h / 6.0), h / 1.5),
        };
        let (pen, right) = (size / 10.0, size / 1.618_033_988_7);
        let middle = right / 2.0;
        let put = |x: f64, y: f64| {
            let p = if vertical { Vec2::new(-y, x) } else { Vec2::new(x, y) };
            let p = if vertical { Vec2::new(-p.x, -p.y) } else { p };
            at + p
        };
        let (top, bottom) = (-2.0 * size / 3.0, -size / 4.0);
        let curves = [
            [(middle, 0.0), (middle, bottom), (0.0, -size / 2.5), (0.0, top)],
            [(0.0, top), (0.0, -size * 1.15), (right, -size * 1.15), (right, top)],
            [(right, top), (right, -size / 2.5), (middle, bottom), (middle, 0.0)],
        ];
        for c in curves {
            self.sink.polyline(s, bezier(c.map(|(x, y)| put(x, y))), round(pen));
        }
        self.sink.disc(s, put(middle, top), 2.0 * size / 15.0 + pen);
    }

    fn pin(&mut self, lib: &LibSymbol, p: &PlacedPin, place: Place) {
        let pin = p.pin;
        let side = Side::toward(place.turn.apply(pin_side(pin).step(1)));
        let root = p.at + side.step(pin.length);
        let s = ink(Ink::Pin);
        self.pin_line(s, p, side, root);
        if p.kind == PinKind::NoConnect {
            self.cross(s, p.at, OPEN_PIN, SYMBOL_LINE);
        }
        self.pin_texts(lib, p, side, root, place.turn);
    }

    fn pin_line(&mut self, s: Surface, p: &PlacedPin, side: Side, root: Pt) {
        let pen = SYMBOL_LINE;
        let outer = match self.rules.pin_symbol {
            0 => p.pin.number_size / 2,
            v => v,
        };
        let inner = match (self.rules.pin_symbol, p.pin.name_size) {
            (0, 0) => p.pin.number_size / 2,
            (0, v) => v / 2,
            (v, _) => v,
        };
        // From the end at the body: `out` along the pin, and `aside` across it.
        let to = |out: Nm, aside: Nm| {
            let across = if side.is_vertical() { pt(aside, 0) } else { pt(0, aside) };
            root + side.step(-out) + across
        };
        let shape = p.shape;
        let start = match shape {
            PinShape::Inverted | PinShape::InvertedClock => {
                self.ring(s, to(outer, 0), outer, pen);
                to(2 * outer, 0)
            }
            PinShape::FallingEdge => {
                let k = [to(0, inner), to(2 * inner, 0), to(0, -inner)];
                self.sink.polyline(s, k, pen);
                k[1]
            }
            _ => root,
        };
        self.line(s, start, p.at, pen);
        if matches!(shape, PinShape::Clock | PinShape::InvertedClock | PinShape::ClockLow) {
            self.sink.polyline(s, [to(0, inner), to(-2 * inner, 0), to(0, -inner)], pen);
        }
        let far = 2 * outer;
        match shape {
            PinShape::InputLow | PinShape::ClockLow => {
                self.sink.polyline(s, [to(far, 0), to(far, -far), root], pen);
            }
            PinShape::OutputLow => self.line(s, to(0, -far), to(far, 0), pen),
            PinShape::NonLogic => self.cross(s, root, outer, pen),
            _ => {}
        }
    }

    fn pin_texts(&mut self, lib: &LibSymbol, p: &PlacedPin, side: Side, root: Pt, turn: Turn) {
        let pin = p.pin;
        let vertical = side.is_vertical();
        let pen = self.rules.line_width;
        let has_name = !lib.names_hidden && !p.name.is_empty() && pin.name_size > 0;
        let has_number = !lib.numbers_hidden && !pin.number.is_empty() && pin.number_size > 0;
        let line = |text, at, h_align, v_align, size| Line {
            text,
            at,
            angle: if vertical { 90.0 } else { 0.0 },
            h_align,
            v_align,
            size: pt(size, size),
            pen,
            italic: false,
            spacing: 1.0,
        };
        let gap = round(24.0 * self.rules.text_offset) * MIL + PIN_TEXT_GAP + pen;
        let middle = pt((root.x + p.at.x) / 2, (root.y + p.at.y) / 2);
        let aside = |d: Nm| middle + if vertical { pt(d, 0) } else { pt(0, d) };
        let inside = lib.name_offset != 0;
        if has_name {
            let l = if inside {
                let h = if matches!(side, Side::Right | Side::Up) { HAlign::Left } else { HAlign::Right };
                line(p.name, root + side.step(lib.name_offset), h, VAlign::Center, pin.name_size)
            } else {
                line(p.name, aside(-gap), HAlign::Center, VAlign::Bottom, pin.name_size)
            };
            self.text(ink(Ink::PinName), &l);
        }
        if has_number {
            let below = has_name && !inside;
            let (at, v) = if below { (aside(gap), VAlign::Top) } else { (aside(-gap), VAlign::Bottom) };
            // A stack of numbers stays on the side of the pin that the symbol was drawn for.
            let above = |s: Side| if s.is_vertical() { pt(-1, 0) } else { pt(0, -1) };
            let flip = turn.apply(above(pin_side(pin))) == -above(side);
            let other = middle + middle - at;
            let l = line(&pin.number, at, HAlign::Center, v, pin.number_size);
            self.pin_number(&l, pin.length, flip.then_some(other));
        }
    }

    /// The numbers of pins that lie on each other can take several lines, in braces.
    fn pin_number(&mut self, l: &Line, length: Nm, other_side: Option<Pt>) {
        let s = ink(Ink::PinNumber);
        let Some(all) = l.text.strip_prefix('[').and_then(|t| t.strip_suffix(']')) else {
            return self.text(s, l);
        };
        let parts: Vec<&str> = all.split(',').map(str::trim).collect();
        let size = l.size.y;
        let width = |t: &str| {
            let st = style(&Line { pen: pen_width(l.size, None, false), text: t, ..*l });
            ecad_text::bounds(t, pt(0, 0), &st).size().0 as Nm
        };
        let single = format!("[{}]", parts.join(","));
        if width(&single) <= length.max(50 * MIL) {
            return self.text(s, &Line { text: &single, ..*l });
        }
        if parts.len() < 2 {
            return self.text(s, &Line { text: &single, ..*l });
        }
        let l = &match other_side {
            Some(at) => Line { at, v_align: swap_v(l.v_align), ..*l },
            None => Line { ..*l },
        };
        let pitch = round(size as f64 * 1.3);
        let count = parts.len() as Nm;
        let first = match l.v_align {
            VAlign::Bottom => -(2 * count - 1) * pitch / 2,
            VAlign::Top => pitch / 2,
            VAlign::Center => -(count - 1) * pitch / 2,
        };
        // `along` the text, and `down` from line to line.
        let put = |along: Nm, down: Nm| l.at + if l.angle != 0.0 { pt(down, along) } else { pt(along, down) };
        let mut widest = 0;
        for (i, part) in parts.iter().enumerate() {
            widest = widest.max(width(part));
            let at = put(0, first + i as Nm * pitch);
            self.text(s, &Line { text: part, at, v_align: VAlign::Center, ..*l });
        }
        let brace = size / 3;
        let reach = widest / 2 + brace;
        let (top, bottom) = (first - 2 * brace, first + (count - 1) * pitch);
        for sign in [-1, 1] {
            let out = |by: Nm| sign * (reach + by);
            let k = [
                put(out(0), top),
                put(out(brace / 2), top),
                put(out(brace), (top + bottom) / 2),
                put(out(brace / 2), bottom),
                put(out(0), bottom),
            ];
            self.sink.polyline(s, k, l.pen);
        }
    }
}

/// The way from the pin's position to the body, before the symbol is turned.
pub(crate) fn pin_side(p: &LibPin) -> Side {
    match p.angle {
        90 => Side::Up,
        180 => Side::Left,
        270 => Side::Down,
        _ => Side::Right,
    }
}

fn pin_extent(p: &LibPin) -> Rect {
    let mut r = Rect::of([p.at, p.at + pin_side(p).step(p.length)]);
    let grow = pt(SYMBOL_LINE, SYMBOL_LINE);
    r = Rect { min: r.min - grow, max: r.max + grow };
    r
}

/// The room a drawing takes inside its symbol.
pub(crate) fn extent(d: &Drawing) -> Rect {
    match &d.kind {
        DrawingKind::Figure(f) | DrawingKind::RuleArea(f) => {
            let r = match &f.geometry {
                Geometry::Circle { center, radius } => Rect::of([*center]).grown(*radius),
                Geometry::Arc(arc) => {
                    let mut r = arc.bounds();
                    // As in KiCad, a filled arc reaches to its middle.
                    if let (true, Some(c)) = (f.fill != Paint::None, arc.circle()) {
                        r.add(c.center.round());
                    }
                    r
                }
                g => Rect::of(path(g).0),
            };
            let half = f.pen.width.unwrap_or(0).max(0) / 2;
            Rect { min: r.min - pt(half, half), max: r.max + pt(half, half) }
        }
        // KiCad turns hidden texts of symbols into fields, which do not count.
        DrawingKind::Note(n) if n.style.hidden => Rect::EMPTY,
        DrawingKind::Note(n) => {
            let r = text_box(&unescape(&n.text), pt(0, 0), &n.style);
            let turn = |p: Pt| n.at + if n.vertical { pt(p.y, -p.x) } else { p };
            Rect::of([turn(r.min), turn(r.max)])
        }
        DrawingKind::Box(b) => Rect::of([b.from, b.to]),
        DrawingKind::Table(_) => Rect::EMPTY,
    }
}

/// A figure on the page, and whether it is closed.
fn placed(g: &Geometry, closed: bool, place: Place) -> (Geometry, bool) {
    let put = |p: &Pt| place.put(*p);
    let g = match g {
        Geometry::Line(a, b) => Geometry::Line(put(a), put(b)),
        Geometry::Rect { a, b, radius, angle } => {
            Geometry::Rect { a: put(a), b: put(b), radius: *radius, angle: *angle }
        }
        Geometry::Circle { center, radius } => {
            Geometry::Circle { center: put(center), radius: *radius }
        }
        Geometry::Arc(a) => {
            Geometry::Arc(Arc { start: put(&a.start), mid: put(&a.mid), end: put(&a.end) })
        }
        Geometry::Polygon(c) => {
            Geometry::Polygon(Chain::from_points(c.points().iter().map(put).collect()))
        }
        Geometry::Bezier(p) => Geometry::Bezier(p.map(|p| place.put(p))),
        Geometry::Ellipse { .. } if place.turn == Turn::NONE => {
            let mut g = g.clone();
            if let Geometry::Ellipse { center, .. } = &mut g {
                *center = place.put(*center);
            }
            g
        }
        Geometry::Ellipse { .. } => {
            let (points, closed) = path(g);
            let points = points.iter().map(put).collect();
            return (Geometry::Polygon(Chain::from_points(points)), closed);
        }
    };
    (g, closed)
}
