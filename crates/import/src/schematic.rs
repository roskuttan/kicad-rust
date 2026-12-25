//! A schematic in terms every format can be told in. Positions are in nanometres with y pointing
//! down, also inside symbols. Fields and texts are given as one sees them on the page.

use crate::board::TitleBlock;
pub use ecad_geom::{Color, HAlign, LineStyle, VAlign};
use ecad_geom::{Nm, Pt, Rect, pt};
pub use ecad_schematic::{
    FlagShape, LabelKind, Mirror, PinKind, PinShape, Shape as Direction, Turn,
};

#[derive(Clone, Debug, Default)]
pub struct Schematic {
    pub pages: Vec<Page>,
    /// Those that are on no other page, in their order.
    pub tops: Vec<usize>,
    /// Every symbol once. Symbols of the same name must be the same.
    pub symbols: Vec<Symbol>,
    /// Names that stand for several nets of a bus, with those nets.
    pub aliases: Vec<(String, Vec<String>)>,
    /// Versions of the product that differ in some parts.
    pub variants: Vec<String>,
    /// The page frame, as KiCad's files have it. `None` for the usual one.
    pub frame: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Page {
    /// Also the name of its file. No two pages have the same.
    pub name: String,
    pub size: Pt,
    pub title: TitleBlock,
    /// What the page is numbered with, if anything.
    pub number: String,
    pub parts: Vec<Part>,
    pub wires: Vec<Wire>,
    pub entries: Vec<Wire>,
    pub junctions: Vec<Pt>,
    pub no_connects: Vec<Pt>,
    pub labels: Vec<Label>,
    pub flags: Vec<Flag>,
    pub sheets: Vec<Sheet>,
    pub areas: Vec<Area>,
    pub figures: Vec<Figure>,
    pub texts: Vec<Text>,
    pub boxes: Vec<TextBox>,
    pub images: Vec<Image>,
}

/// A symbol on a page.
#[derive(Clone, Debug)]
pub struct Part {
    /// What its id is made from. It has to differ from all others on the page.
    pub key: String,
    pub symbol: usize,
    pub unit: u32,
    /// Which of the symbol's bodies, from 1 on.
    pub style: u32,
    pub at: Pt,
    pub turn: Turn,
    /// Reference, value, footprint, datasheet and description come first, by KiCad's names.
    pub fields: Vec<Field>,
    pub not_in_bom: bool,
    pub not_on_board: bool,
    pub not_in_positions: bool,
    pub not_fitted: bool,
    /// References on pages that are used several times: the way there, from [`Schematic::uses`],
    /// and the reference.
    pub references: Vec<(String, String)>,
    pub variants: Vec<PartVariant>,
}

impl Part {
    pub fn field(&self, name: &str) -> &str {
        self.fields.iter().find(|f| f.name == name).map_or("", |f| &f.value)
    }

    pub fn set(&mut self, name: &str, value: impl Into<String>) {
        if let Some(f) = self.fields.iter_mut().find(|f| f.name == name) {
            f.value = value.into();
        }
    }
}

/// How a part is in one version of the product.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartVariant {
    pub name: String,
    /// The use of the page it is about, from [`Schematic::uses`]. `None` for all.
    pub path: Option<String>,
    pub not_fitted: bool,
    pub fields: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Field {
    pub name: String,
    pub value: String,
    pub at: Pt,
    pub vertical: bool,
    pub style: TextStyle,
    pub hidden: bool,
    pub show_name: bool,
}

/// A line of a net or a bus, and the short lines that take a wire out of a bus.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wire {
    pub from: Pt,
    pub to: Pt,
    pub bus: bool,
    pub pen: Pen,
}

impl Wire {
    pub fn has(&self, p: Pt) -> bool {
        let (d, v) = (self.to - self.from, p - self.from);
        let (dx, dy, vx, vy) = (d.x as i64, d.y as i64, v.x as i64, v.y as i64);
        let along = dx * vx + dy * vy;
        dx * vy == dy * vx && along >= 0 && along <= dx * dx + dy * dy
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub kind: LabelKind,
    /// In KiCad's way of writing net names.
    pub name: String,
    pub at: Pt,
    /// Where the text goes from there.
    pub way: Way,
    pub direction: Direction,
    pub style: TextStyle,
}

/// One of the four ways on a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Way {
    #[default]
    Right,
    Up,
    Left,
    Down,
}

impl Way {
    pub const ALL: [Way; 4] = [Way::Right, Way::Up, Way::Left, Way::Down];

    pub fn degrees(self) -> i32 {
        self as i32 * 90
    }

    pub fn point(self, length: Nm) -> Pt {
        match self {
            Way::Right => pt(length, 0),
            Way::Up => pt(0, -length),
            Way::Left => pt(-length, 0),
            Way::Down => pt(0, length),
        }
    }

    /// The way from one point to another, or the one nearest to it.
    pub fn of(d: Pt) -> Way {
        match (d.x.abs() >= d.y.abs(), d.x >= 0, d.y >= 0) {
            (true, true, _) => Way::Right,
            (true, false, _) => Way::Left,
            (false, _, true) => Way::Down,
            (false, _, false) => Way::Up,
        }
    }

    pub fn back(self) -> Way {
        self.left().left()
    }

    /// A quarter further, against the clock.
    pub fn left(self) -> Way {
        Way::ALL[(self as usize + 1) % 4]
    }

    pub fn turned(self, turn: Turn) -> Way {
        Way::of(turn.apply(self.point(1)))
    }

    pub fn is_vertical(self) -> bool {
        matches!(self, Way::Up | Way::Down)
    }
}

/// A mark on a wire that says something about its net, such as its class.
#[derive(Clone, Debug, PartialEq)]
pub struct Flag {
    pub at: Pt,
    pub way: Way,
    pub shape: FlagShape,
    pub length: Nm,
    /// `Netclass` is the one with a meaning.
    pub fields: Vec<Field>,
}

/// An area that says something about all parts and nets in it. Flags at its border count for all
/// nets inside.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Area {
    pub corners: Vec<Pt>,
    pub pen: Pen,
    pub not_in_bom: bool,
    pub not_on_board: bool,
    pub not_fitted: bool,
}

/// A box that stands for another page.
#[derive(Clone, Debug, Default)]
pub struct Sheet {
    /// What its id is made from. It has to differ from all others on the page.
    pub key: String,
    pub page: usize,
    pub name: Field,
    pub file: Field,
    pub at: Pt,
    pub size: Pt,
    pub pen: Pen,
    pub fill: Option<Color>,
    pub pins: Vec<SheetPin>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SheetPin {
    pub name: String,
    pub at: Pt,
    /// The side of the box it is on.
    pub side: Way,
    pub direction: Direction,
    pub style: TextStyle,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Symbol {
    pub name: String,
    pub description: String,
    pub keywords: String,
    pub power: Power,
    /// Footprints that fit, such as `R_*`.
    pub filters: Vec<String>,
    pub fields: Vec<Field>,
    pub names_hidden: bool,
    pub numbers_hidden: bool,
    pub name_offset: Option<Nm>,
    pub units: u32,
    /// What its parts say about that.
    pub not_in_bom: bool,
    pub not_on_board: bool,
    /// Units that are not called A, B, C and so on.
    pub unit_names: Vec<(u32, String)>,
    /// Names of its bodies, if there are several.
    pub styles: Vec<String>,
    pub items: Vec<SymbolItem>,
}

/// Whether a symbol names a net, such as GND.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Power {
    #[default]
    No,
    /// On every page.
    Global,
    /// On its own page.
    Local,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SymbolItem {
    /// 0 is for all units and all bodies.
    pub unit: u32,
    pub style: u32,
    pub thing: SymbolThing,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SymbolThing {
    Pin(Pin),
    Figure(Figure),
    Text(Text),
    Box(TextBox),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pin {
    pub name: String,
    pub number: String,
    pub kind: PinKind,
    pub shape: PinShape,
    /// Where wires connect.
    pub at: Pt,
    /// From there to the body.
    pub way: Way,
    pub length: Nm,
    pub hidden: bool,
    /// Heights of the letters, 0 to leave them out.
    pub name_size: Nm,
    pub number_size: Nm,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Pen {
    /// 0 is the usual one, a negative one draws nothing.
    pub width: Nm,
    pub style: LineStyle,
    pub color: Option<Color>,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Paint {
    #[default]
    None,
    /// As its outline.
    Outline,
    /// As symbols usually are.
    Body,
    Color(Color),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    pub shape: Shape,
    pub pen: Pen,
    pub paint: Paint,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// Closed if it ends where it starts.
    Lines(Vec<Pt>),
    Rect {
        a: Pt,
        b: Pt,
        radius: Nm,
    },
    Circle {
        center: Pt,
        radius: Nm,
    },
    Arc {
        start: Pt,
        mid: Pt,
        end: Pt,
    },
    Bezier([Pt; 4]),
}

impl Shape {
    pub fn bounds(&self) -> Rect {
        match self {
            Shape::Lines(all) => Rect::of(all.iter().copied()),
            Shape::Rect { a, b, .. } => Rect::of([*a, *b]),
            Shape::Circle { center, radius } => Rect::of([*center]).grown(*radius),
            Shape::Arc { start, mid, end } => Rect::of([*start, *mid, *end]),
            Shape::Bezier(all) => Rect::of(*all),
        }
    }

    pub fn map(&mut self, f: impl Fn(Pt) -> Pt) {
        match self {
            Shape::Lines(all) => all.iter_mut().for_each(|p| *p = f(*p)),
            Shape::Rect { a, b, .. } => (*a, *b) = (f(*a), f(*b)),
            Shape::Circle { center, .. } => *center = f(*center),
            Shape::Arc { start, mid, end } => {
                (*start, *mid, *end) = (f(*start), f(*mid), f(*end));
            }
            Shape::Bezier(all) => all.iter_mut().for_each(|p| *p = f(*p)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Text {
    pub text: String,
    pub at: Pt,
    pub vertical: bool,
    pub style: TextStyle,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct TextBox {
    pub text: String,
    pub at: Pt,
    pub size: Pt,
    pub vertical: bool,
    pub margin: Nm,
    pub style: TextStyle,
    pub pen: Pen,
    pub fill: Option<Color>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    /// Width and height of the letters.
    pub size: Pt,
    pub bold: bool,
    pub italic: bool,
    pub color: Option<Color>,
    pub h_align: HAlign,
    pub v_align: VAlign,
}

impl Text {
    /// The same text held in the middle. Texts that are a part of a symbol are turned in another
    /// way than those on a page are, and only their middle stays where it was.
    pub fn centered(mut self) -> Text {
        let lines = self.text.lines().count().max(1) as Nm;
        let half = (self.style.size.y + (lines - 1) * (self.style.size.y * 8 / 5)) / 2;
        let up = match self.style.v_align {
            VAlign::Bottom => half,
            VAlign::Center => 0,
            VAlign::Top => -half,
        };
        self.at += if self.vertical { pt(-up, 0) } else { pt(0, -up) };
        self.style.v_align = VAlign::Center;
        self
    }
}

impl Default for TextStyle {
    fn default() -> TextStyle {
        TextStyle {
            size: pt(1_270_000, 1_270_000),
            bold: false,
            italic: false,
            color: None,
            h_align: HAlign::Left,
            v_align: VAlign::Bottom,
        }
    }
}

impl TextStyle {
    /// The same text in the frame of a symbol, so that it is on the same side of its place once
    /// the symbol is turned.
    pub fn before(&self, turn: Turn, vertical: bool) -> (bool, TextStyle) {
        let h = 1 - self.h_align as i32;
        let v = 1 - self.v_align as i32;
        // Vertical text reads from bottom to top.
        let on_page = if vertical { pt(v, -h) } else { pt(h, v) };
        let own = turn.back().apply(on_page);
        let vertical = vertical != (turn.x.0 == 0);
        let (h, v) = if vertical { (-own.y, own.x) } else { (own.x, own.y) };
        let h_align = [HAlign::Right, HAlign::Center, HAlign::Left][(h + 1) as usize];
        let v_align = [VAlign::Bottom, VAlign::Center, VAlign::Top][(v + 1) as usize];
        (vertical, TextStyle { h_align, v_align, ..self.clone() })
    }

    /// The same for a text that is part of a symbol's drawing. KiCad turns those in its own way,
    /// so that a text that is upside down stays above its place.
    pub fn before_in_symbol(&self, turn: Turn, vertical: bool) -> (bool, TextStyle) {
        let (degrees, mirror) = turn.parts();
        let (mut vertical, mut style) = (vertical, self.clone());
        let flip_h = |s: &mut TextStyle| {
            s.h_align = [HAlign::Right, HAlign::Center, HAlign::Left][s.h_align as usize];
        };
        let flip_v = |s: &mut TextStyle| {
            s.v_align = [VAlign::Bottom, VAlign::Center, VAlign::Top][s.v_align as usize];
        };
        match (mirror, vertical) {
            (Some(Mirror::LeftRight), false) | (Some(Mirror::UpsideDown), true) => {
                flip_h(&mut style);
            }
            (Some(_), _) => flip_v(&mut style),
            (None, _) => {}
        }
        for _ in 0..degrees / 90 {
            if !vertical {
                flip_h(&mut style);
            }
            vertical = !vertical;
        }
        (vertical, style)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    /// Its middle.
    pub at: Pt,
    /// How much larger it is than its pixels say.
    pub scale: f64,
    /// A PNG or JPEG file.
    pub data: Vec<u8>,
}

/// One use of a page: a page can stand for several equal circuits.
#[derive(Clone, Debug, PartialEq)]
pub struct Use {
    pub page: usize,
    /// The ids from the top page down to here, `/id/id`. It is what [`Part::references`] go by.
    pub path: String,
    /// The use above, and which of the boxes there it is.
    pub parent: Option<(usize, usize)>,
}

impl Schematic {
    /// Every use of every page, each after the one above it.
    pub fn uses(&self) -> Vec<Use> {
        let mut all: Vec<Use> = Vec::new();
        for top in &self.tops {
            self.add_use(*top, format!("/{}", self.pages[*top].id()), None, &mut all);
        }
        all
    }

    fn add_use(
        &self,
        page: usize,
        path: String,
        parent: Option<(usize, usize)>,
        all: &mut Vec<Use>,
    ) {
        let mut above = parent;
        while let Some((i, _)) = above {
            if all[i].page == page {
                return;
            }
            above = all[i].parent;
        }
        let index = all.len();
        all.push(Use { page, path: path.clone(), parent });
        let here = &self.pages[page];
        for (i, s) in here.sheets.iter().enumerate() {
            self.add_use(s.page, format!("{path}/{}", here.sheet_id(s)), Some((index, i)), all);
        }
    }

    /// The page a path from [`Schematic::uses`] leads to.
    pub fn page_at(&self, path: &str) -> Option<usize> {
        let mut ids = path.split('/').skip(1);
        let first = ids.next()?;
        let mut page = *self.tops.iter().find(|t| self.pages[**t].id() == first)?;
        for id in ids {
            let here = &self.pages[page];
            page = here.sheets.iter().find(|s| here.sheet_id(s) == id)?.page;
        }
        Some(page)
    }

    /// The reference of a part in one use of its page.
    pub fn reference<'a>(&self, part: &'a Part, path: &str) -> &'a str {
        let own = part.references.iter().find(|(p, _)| p == path);
        own.map_or_else(|| part.field("Reference"), |(_, r)| r)
    }
}

impl Page {
    pub fn id(&self) -> String {
        crate::id_from(&format!("page {}", self.name))
    }

    pub fn sheet_id(&self, sheet: &Sheet) -> String {
        crate::id_from(&format!("page {} sheet {}", self.name, sheet.key))
    }

    pub fn part_id(&self, part: &Part) -> String {
        crate::id_from(&format!("page {} part {}", self.name, part.key))
    }
}
