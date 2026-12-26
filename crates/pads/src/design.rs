//! What a board of PADS says, whichever kind of file it was in. Lengths are nanometres, y goes up
//! and angles go against the clock.

use ecad_geom::Vec2;
use std::collections::{BTreeMap, HashMap};

/// Where a corner of a line lies, and how it goes on from there.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Corner {
    pub at: Vec2,
    /// The way to the next corner is this arc.
    pub arc: Option<Arc>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Arc {
    pub center: Vec2,
    /// Degrees, against the clock if positive.
    pub sweep: f64,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Shape {
    Path { corners: Vec<Corner>, closed: bool },
    Circle { center: Vec2, radius: f64 },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PieceKind {
    /// Lines that are drawn: an outline or an open line.
    Line,
    /// A filled area, or a line of copper if its path is open.
    Copper,
    /// A hole in the copper of the same item.
    CopperHole,
    /// A hole in the board.
    BoardHole,
    Keepout,
    /// Parts of dimensions.
    Base,
    Arrow,
    ArrowHead,
    Extension,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Piece {
    pub kind: PieceKind,
    pub shape: Shape,
    pub width: f64,
    /// 0 is solid.
    pub style: i32,
    pub layer: i32,
    pub limits: Limits,
    /// The pin that the copper belongs to, in the order of the pins.
    pub pin: Option<usize>,
    /// Pieces with the same number belong together: the first is an area and the others are holes.
    pub tag: u32,
}

/// What is forbidden in a keepout.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Limits {
    pub parts: bool,
    /// Parts must not be higher than this.
    pub height: Option<f64>,
    pub tracks: bool,
    pub copper: bool,
    pub vias: bool,
    pub tests: bool,
}

impl Limits {
    pub fn read(letters: &str, height: f64) -> Limits {
        let has = |c| letters.contains(c);
        Limits {
            parts: has('P'),
            height: has('H').then_some(height),
            tracks: has('R'),
            copper: has('C') || has('R'),
            vias: has('V'),
            tests: has('T'),
        }
    }

    pub fn all() -> Limits {
        Limits { tracks: true, copper: true, vias: true, ..Limits::default() }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ItemKind {
    Lines,
    Board,
    Copper,
    CopperHole,
    Keepout,
}

/// Things drawn on the board that belong together.
#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub name: String,
    pub kind: ItemKind,
    pub pieces: Vec<Piece>,
    pub texts: Vec<Text>,
    pub net: Option<String>,
    pub reuse: Option<String>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Along {
    #[default]
    Start,
    Middle,
    End,
}

/// How a text looks and where it is.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Text {
    pub at: Vec2,
    pub angle: f64,
    pub layer: i32,
    pub height: f64,
    pub width: f64,
    pub mirrored: bool,
    /// Start is left.
    pub across: Along,
    /// Start is the lower edge.
    pub up: Along,
    /// The name of a font of the system. `None` if it is drawn with lines.
    pub font: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub text: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Show {
    Nothing,
    Value,
    Name,
    /// The name and the value.
    Both,
}

/// Where an attribute of a part is written. The text of `look` is the name of the attribute.
#[derive(Clone, PartialEq, Debug)]
pub struct Label {
    pub look: Text,
    pub show: Show,
    /// Always to be read from below or from the right.
    pub upright: bool,
}

/// The shape of a pad on one layer, or on several.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Copper {
    /// -2 is the side of the part, -1 the other side and 0 all layers between them.
    pub layer: i32,
    pub size: f64,
    pub form: Form,
}

/// A corner radius below zero cuts the corners off.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Form {
    Round,
    Square {
        corner: f64,
    },
    Ring {
        inner: f64,
    },
    /// The size is the width of the finger.
    Finger {
        round: bool,
        angle: f64,
        length: f64,
        offset: f64,
        corner: f64,
    },
    /// What connects the pad to a plane.
    Thermal {
        round: bool,
        angle: f64,
        outer: f64,
        spoke: f64,
        spokes: u32,
    },
    /// The hole in a plane.
    Anti {
        round: bool,
    },
    Odd,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Stack {
    pub drill: f64,
    pub plated: bool,
    pub slot: Option<Slot>,
    pub rows: Vec<Copper>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Slot {
    pub angle: f64,
    pub length: f64,
    pub offset: f64,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ViaType {
    pub name: String,
    pub stack: Stack,
    /// The first and the last layer. 0 for all.
    pub from: i32,
    pub to: i32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Pin {
    pub name: String,
    pub at: Vec2,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Decal {
    pub name: String,
    pub pieces: Vec<Piece>,
    pub texts: Vec<Text>,
    pub labels: Vec<Label>,
    pub pins: Vec<Pin>,
    /// 0 is for all pins without one of their own, 1 for the first pin.
    pub stacks: BTreeMap<usize, Stack>,
    pub values: Vec<(String, String)>,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct PartType {
    pub name: String,
    /// The footprints it can have. The first one is the usual one.
    pub decals: Vec<String>,
    /// The kind of part as three letters, like RES.
    pub family: String,
    pub gates: Vec<Vec<GatePin>>,
    /// Pins that always have the same net.
    pub signals: Vec<(String, String)>,
    /// The pins of the footprint in its order, for parts whose pins have letters.
    pub names: Vec<String>,
    pub values: Vec<(String, String)>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct GatePin {
    pub number: String,
    pub swap: i32,
    /// U unknown, S source, B both ways, C open collector, T three states, L load, Z terminator,
    /// P power, G ground.
    pub kind: char,
    pub name: String,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Part {
    pub name: String,
    pub kind: String,
    /// The footprint, if it is not one of the part type.
    pub decal: Option<String>,
    /// Which footprint of the part type it is.
    pub alternate: usize,
    pub at: Vec2,
    pub angle: f64,
    pub fixed: bool,
    pub back: bool,
    pub cluster: Option<i64>,
    pub labels: Vec<Label>,
    pub reuse: Option<String>,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Net {
    pub name: String,
    /// The part and the number of the pin.
    pub pins: Vec<(String, String)>,
    pub routes: Vec<Vec<Point>>,
}

/// A corner of a track. The layer, width and arc are those of the way to the next one.
#[derive(Clone, PartialEq, Debug)]
pub struct Point {
    pub at: Vec2,
    pub layer: i32,
    pub width: f64,
    /// This point is the center of an arc, which goes against the clock if this is true.
    pub center: Option<bool>,
    pub via: Option<String>,
    pub fixed: bool,
    /// Drops towards the last point and towards the next one: width and length in hundredths.
    pub drops: (Option<Drop>, Option<Drop>),
    pub jumper: Option<String>,
    pub reuse: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Drop {
    pub width: f64,
    pub length: f64,
}

/// A layer that says that there is no copper to the next point.
pub const UNROUTED: i32 = 0;
/// The layer of the last point.
pub const LAST: i32 = 65;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PourKind {
    /// The border as somebody drew it.
    Border,
    /// Copper.
    Poured,
    /// A hole in it.
    Hole,
    /// Spokes to pads and vias.
    Spokes,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Pour {
    pub name: String,
    pub kind: PourKind,
    pub pieces: Vec<Piece>,
    pub owner: Option<String>,
    pub net: Option<String>,
    pub grid: f64,
    /// The lowest is the strongest.
    pub priority: i32,
    pub flags: u32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Test {
    pub at: Vec2,
    /// On a via of its own, not on a pin.
    pub via: bool,
    pub back: bool,
    pub net: String,
    pub symbol: String,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Jumper {
    pub name: String,
    pub labels: Vec<Label>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum LayerKind {
    Copper,
    #[default]
    Unknown,
    Mask,
    Paste,
    Silk,
    Assembly,
    Document,
    Drill,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct LayerInfo {
    pub name: String,
    pub kind: LayerKind,
    pub plane: Plane,
    pub nets: Vec<String>,
    /// The layers that belong to this one: mask, paste, silkscreen, assembly.
    pub others: Vec<(LayerKind, String)>,
    pub part_side: bool,
    /// Of the insulation below it.
    pub thickness: Option<f64>,
    pub epsilon: Option<f64>,
    pub copper: Option<f64>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Plane {
    #[default]
    No,
    /// All copper but what is cut out.
    Negative,
    Split,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FilmKind {
    Routing,
    Plane,
    Silk,
    Paste,
    Mask,
    Assembly,
    Drill,
    Other,
}

/// How a film for the factory is made up of layers.
#[derive(Clone, PartialEq, Debug)]
pub struct Film {
    pub name: String,
    pub kind: FilmKind,
    /// The layer it is for.
    pub layer: i32,
    /// How much larger pads are.
    pub oversize: f64,
    pub layers: Vec<FilmLayer>,
    /// Outlines of the parts on the front and on the back.
    pub outlines: (bool, bool),
}

/// What of a layer is on a film.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct FilmLayer {
    pub layer: i32,
    pub pads: bool,
    pub vias: bool,
    pub tracks: bool,
    pub copper: bool,
    pub lines: bool,
    pub texts: bool,
    pub names: bool,
    pub types: bool,
    pub values: bool,
    pub tests: bool,
}

/// What a rule is about.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Scope {
    All,
    Class(String),
    Net(String),
    /// Two pins.
    Pair(String, String),
    Group(String),
    Part(String),
    Decal(String),
    Other(String),
}

#[derive(Clone, PartialEq, Debug)]
pub struct RuleSet {
    pub of: Vec<Scope>,
    pub against: Vec<Scope>,
    /// 0 is for all.
    pub layer: i32,
    pub kind: RuleKind,
    /// Lengths where the key is a distance.
    pub values: Vec<(String, Value)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RuleKind {
    Clearance,
    HighSpeed,
    Route,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Value {
    /// In the unit of the file, and the same in nanometres.
    Number(f64, f64),
    Word(String),
}

impl RuleSet {
    /// A length.
    pub fn length(&self, key: &str) -> Option<f64> {
        self.values.iter().find(|v| v.0 == key).and_then(|v| match v.1 {
            Value::Number(_, nm) => Some(nm),
            Value::Word(_) => None,
        })
    }

    pub fn number(&self, key: &str) -> Option<f64> {
        self.values.iter().find(|v| v.0 == key).and_then(|v| match v.1 {
            Value::Number(n, _) => Some(n),
            Value::Word(_) => None,
        })
    }

    pub fn words<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a str> {
        self.values.iter().filter(move |v| v.0 == key).filter_map(|v| match &v.1 {
            Value::Word(w) => Some(w.as_str()),
            Value::Number(..) => None,
        })
    }
}

/// Two nets that run next to each other.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Twins {
    pub nets: (String, String),
    /// 0 is for all layers.
    pub layers: Vec<(i32, f64, f64)>,
}

/// Whom an attribute belongs to.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Owner {
    Board,
    Part(String),
    PartType(String),
    Decal(String),
    Net(String),
    Class(String),
    Pin(String),
    Other(String),
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Unit {
    #[default]
    Mil,
    Mm,
    Inch,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Design {
    /// The version of the program, as it writes it.
    pub version: String,
    pub job: String,
    pub unit: Unit,
    /// The length of one unit of the file.
    pub step: f64,
    /// The number of copper layers.
    pub copper: i32,
    pub layers: BTreeMap<i32, LayerInfo>,
    /// The spokes of poured copper, those to holes and those to other pads.
    pub spokes: (f64, f64),
    pub drill_oversize: f64,
    pub hatch_grid: f64,
    pub films: Vec<Film>,
    pub texts: Vec<Text>,
    pub items: Vec<Item>,
    pub vias: Vec<ViaType>,
    pub decals: Vec<Decal>,
    pub types: HashMap<String, PartType>,
    pub parts: Vec<Part>,
    pub nets: Vec<Net>,
    pub pours: Vec<Pour>,
    pub tests: Vec<Test>,
    pub jumpers: Vec<Jumper>,
    /// Names of the groups that parts can belong to.
    pub clusters: Vec<(String, i64)>,
    pub classes: Vec<(String, Vec<String>)>,
    pub groups: Vec<(String, Vec<String>)>,
    pub rules: Vec<RuleSet>,
    pub twins: Vec<Twins>,
    pub values: Vec<(Owner, String, String)>,
    /// Sections and things that could not be read, and how many of each.
    pub skipped: BTreeMap<String, usize>,
}

impl Design {
    pub fn values_of<'a>(&'a self, owner: &'a Owner) -> impl Iterator<Item = (&'a str, &'a str)> {
        self.values.iter().filter(move |v| v.0 == *owner).map(|v| (v.1.as_str(), v.2.as_str()))
    }
}
