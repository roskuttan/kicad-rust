use crate::graphics::{Drawing, Paint, Pen, TextStyle};
use crate::variants::Difference;
use ecad_geom::{Color, Nm, Pt};
use ecad_edit::History;
use ecad_project::{BusAlias, Paper, Pictures};
use ecad_sexpr::{Doc, NodeId};

/// One schematic file. `doc` stays the source of truth, everything else is a view of it.
#[derive(Debug, Clone)]
pub struct Page {
    pub doc: Doc,
    pub version: u32,
    pub uuid: String,
    pub paper: Paper,
    /// `ISSUE_DATE`, `TITLE` and so on, under the names text variables use.
    pub title_block: Vec<(String, String)>,
    pub library: Vec<LibSymbol>,
    pub symbols: Vec<Symbol>,
    pub lines: Vec<Line>,
    pub bus_entries: Vec<BusEntry>,
    pub junctions: Vec<Mark>,
    pub no_connects: Vec<Mark>,
    pub labels: Vec<Label>,
    pub directives: Vec<Directive>,
    pub sheets: Vec<SheetSymbol>,
    /// Figures, texts, tables and rule areas.
    pub drawings: Vec<Drawing>,
    pub bus_aliases: Vec<BusAlias>,
    /// Where files before KiCad 7 keep the references: in the root page, for all pages.
    pub symbol_instances: Vec<SymbolInstance>,
    /// Page numbers by sheet path.
    pub page_numbers: Vec<(String, String)>,
    /// Things we keep but do not interpret yet.
    pub others: Vec<(String, NodeId)>,
    pub(crate) history: History,
    pub(crate) pictures: Pictures,
}

/// A symbol as the page's own copy of the library has it.
#[derive(Debug, Clone)]
pub struct LibSymbol {
    pub node: NodeId,
    pub name: String,
    pub extends: Option<String>,
    pub power: Power,
    pub reference: String,
    pub units: u32,
    pub unit_names: Vec<(u32, String)>,
    pub pins: Vec<LibPin>,
    pub drawings: Vec<Drawing>,
    /// How far inside the body the pins have their names, or 0 to have them on the pins.
    pub name_offset: Nm,
    pub names_hidden: bool,
    pub numbers_hidden: bool,
    /// Pins that share a number are joined inside the part.
    pub same_number_joined: bool,
    /// Groups of pin numbers that are joined inside the part.
    pub jumpers: Vec<Vec<String>>,
    /// Footprints, and the name of the pin map that goes with each. The name can be empty.
    pub footprints: Vec<(String, String)>,
    pub pin_maps: Vec<PinMap>,
    /// Which footprints fit, such as `R_*`.
    pub filters: Vec<String>,
    pub keywords: String,
    pub description: String,
}

/// Which pads the pins go to, for footprints that number them in their own way.
#[derive(Debug, Clone)]
pub struct PinMap {
    pub name: String,
    /// Pin number and pad number.
    pub entries: Vec<(String, String)>,
}

/// What one symbol has to say about its pin map.
#[derive(Debug, Clone, Default)]
pub struct PinMapChoice {
    /// Pins and pads have the same numbers, whatever the library says.
    pub none: bool,
    /// Goes before the map that fits the footprint.
    pub map: Option<String>,
    /// Go before every map.
    pub entries: Vec<(String, String)>,
}

/// Whether a symbol names a net, and how far that name reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Power {
    No,
    Local,
    Global,
}

#[derive(Debug, Clone)]
pub struct LibPin {
    pub node: NodeId,
    pub name: String,
    pub number: String,
    pub kind: PinKind,
    /// Where wires connect, relative to the symbol, with y down as on the page.
    pub at: Pt,
    pub angle: u16,
    pub length: Nm,
    pub hidden: bool,
    pub shape: PinShape,
    /// Height of the letters.
    pub name_size: Nm,
    pub number_size: Nm,
    /// 0 means every unit, and every body style.
    pub unit: u32,
    pub body: u32,
    pub alternates: Vec<(String, PinKind, PinShape)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinKind {
    Input,
    Output,
    Bidirectional,
    TriState,
    Passive,
    Free,
    Unspecified,
    PowerIn,
    PowerOut,
    OpenCollector,
    OpenEmitter,
    NoConnect,
}

impl PinKind {
    pub fn parse(s: &str) -> Option<PinKind> {
        Some(match s {
            "input" => PinKind::Input,
            "output" => PinKind::Output,
            "bidirectional" => PinKind::Bidirectional,
            "tri_state" => PinKind::TriState,
            "passive" => PinKind::Passive,
            "free" => PinKind::Free,
            "unspecified" => PinKind::Unspecified,
            "power_in" => PinKind::PowerIn,
            "power_out" => PinKind::PowerOut,
            "open_collector" => PinKind::OpenCollector,
            "open_emitter" => PinKind::OpenEmitter,
            "no_connect" | "unconnected" => PinKind::NoConnect,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            PinKind::Input => "input",
            PinKind::Output => "output",
            PinKind::Bidirectional => "bidirectional",
            PinKind::TriState => "tri_state",
            PinKind::Passive => "passive",
            PinKind::Free => "free",
            PinKind::Unspecified => "unspecified",
            PinKind::PowerIn => "power_in",
            PinKind::PowerOut => "power_out",
            PinKind::OpenCollector => "open_collector",
            PinKind::OpenEmitter => "open_emitter",
            PinKind::NoConnect => "no_connect",
        }
    }
}

/// The marks at the body end of a pin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinShape {
    Line,
    Inverted,
    Clock,
    InvertedClock,
    InputLow,
    ClockLow,
    OutputLow,
    FallingEdge,
    NonLogic,
}

impl PinShape {
    pub fn parse(s: &str) -> Option<PinShape> {
        Some(match s {
            "line" => PinShape::Line,
            "inverted" => PinShape::Inverted,
            "clock" => PinShape::Clock,
            "inverted_clock" => PinShape::InvertedClock,
            "input_low" => PinShape::InputLow,
            "clock_low" => PinShape::ClockLow,
            "output_low" => PinShape::OutputLow,
            "edge_clock_high" => PinShape::FallingEdge,
            "non_logic" => PinShape::NonLogic,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone)]
pub struct Symbol {
    pub node: NodeId,
    pub uuid: String,
    pub lib_id: String,
    /// Index into the page's library.
    pub lib: Option<usize>,
    pub at: Pt,
    pub turn: Turn,
    pub unit: u32,
    pub body: u32,
    pub on_board: bool,
    pub in_bom: bool,
    pub in_simulation: bool,
    pub in_position_files: bool,
    pub dnp: bool,
    pub fields: Vec<Field>,
    /// The program chose the places of the fields, and may choose again.
    pub fields_placed: bool,
    pub instances: Vec<SymbolInstance>,
    /// Pin number and the name of the alternate function chosen for it.
    pub alternates: Vec<(String, String)>,
    pub pin_map: PinMapChoice,
}

impl Symbol {
    pub fn field(&self, name: &str) -> Option<&str> {
        self.fields.iter().find(|f| f.name == name).map(|f| f.value.as_str())
    }
}

/// What differs between the uses of a page: `path` says which use this is about.
#[derive(Debug, Clone)]
pub struct SymbolInstance {
    /// The project it belongs to. Empty in files before KiCad 7.
    pub project: String,
    pub path: String,
    pub reference: String,
    pub unit: u32,
    /// Only in files before KiCad 7, and empty if not given.
    pub value: String,
    pub variants: Vec<Difference>,
}

/// A rotation by quarter turns with an optional mirroring, as a matrix of -1, 0 and 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Turn {
    pub x: (i8, i8),
    pub y: (i8, i8),
}

impl Turn {
    pub const NONE: Turn = Turn { x: (1, 0), y: (0, 1) };

    /// `degrees` is counter-clockwise. The mirroring happens after the rotation, on the page.
    pub fn new(degrees: i32, mirror: Option<Mirror>) -> Turn {
        let mut t = match degrees.rem_euclid(360) {
            90 => Turn { x: (0, 1), y: (-1, 0) },
            180 => Turn { x: (-1, 0), y: (0, -1) },
            270 => Turn { x: (0, -1), y: (1, 0) },
            _ => Turn::NONE,
        };
        match mirror {
            Some(Mirror::UpsideDown) => t.y = (-t.y.0, -t.y.1),
            Some(Mirror::LeftRight) => t.x = (-t.x.0, -t.x.1),
            None => {}
        }
        t
    }

    /// The angle and the mirroring that [`Turn::new`] makes this from, as KiCad picks them.
    pub fn parts(self) -> (i32, Option<Mirror>) {
        let ways = [None, Some(Mirror::UpsideDown), Some(Mirror::LeftRight)];
        let all = ways.into_iter().flat_map(|m| [0, 90, 180, 270].map(|a| (a, m)));
        // Upside down and turned by half is the same as left to right, which is easier to read.
        let all = all.filter(|w| *w != (180, Some(Mirror::UpsideDown)));
        all.into_iter().find(|&(a, m)| Turn::new(a, m) == self).unwrap_or((0, None))
    }

    /// This turn, and then another one on the page.
    pub fn then(self, next: Turn) -> Turn {
        let row = |(a, b): (i8, i8)| {
            (a * self.x.0 + b * self.y.0, a * self.x.1 + b * self.y.1)
        };
        Turn { x: row(next.x), y: row(next.y) }
    }

    /// The turn that takes this one back.
    pub fn back(self) -> Turn {
        Turn { x: (self.x.0, self.y.0), y: (self.x.1, self.y.1) }
    }

    pub fn is_mirrored(self) -> bool {
        self.x.0 * self.y.1 - self.x.1 * self.y.0 < 0
    }

    pub fn apply(self, p: Pt) -> Pt {
        Pt {
            x: self.x.0 as Nm * p.x + self.x.1 as Nm * p.y,
            y: self.y.0 as Nm * p.x + self.y.1 as Nm * p.y,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mirror {
    /// `(mirror x)`
    UpsideDown,
    /// `(mirror y)`
    LeftRight,
}

#[derive(Debug, Clone)]
pub struct Field {
    pub node: NodeId,
    pub name: String,
    pub value: String,
    /// On the page.
    pub at: Pt,
    /// Before the turn of the symbol it belongs to.
    pub vertical: bool,
    pub style: TextStyle,
    pub show_name: bool,
    /// Kept out of netlists.
    pub private: bool,
    /// Stays where it is when the fields of the symbol are placed again.
    pub fixed: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct Line {
    pub node: NodeId,
    pub from: Pt,
    pub to: Pt,
    pub is_bus: bool,
    pub pen: Pen,
}

/// The short diagonal that takes one wire out of a bus.
#[derive(Debug, Clone, Copy)]
pub struct BusEntry {
    pub node: NodeId,
    pub from: Pt,
    pub to: Pt,
    pub pen: Pen,
}

/// A junction or a no-connect mark.
#[derive(Debug, Clone, Copy)]
pub struct Mark {
    pub node: NodeId,
    pub at: Pt,
    /// 0 for the size of the project. Only for junctions.
    pub diameter: Nm,
    pub color: Option<Color>,
}

#[derive(Debug, Clone)]
pub struct Label {
    pub node: NodeId,
    pub uuid: String,
    pub kind: LabelKind,
    pub text: String,
    pub at: Pt,
    pub shape: Shape,
    /// With the alignment, tells on which side of `at` the text is.
    pub vertical: bool,
    pub style: TextStyle,
    pub fields: Vec<Field>,
}

/// A flag on a wire that gives its net a class or other properties.
#[derive(Debug, Clone)]
pub struct Directive {
    pub node: NodeId,
    pub at: Pt,
    pub shape: FlagShape,
    pub length: Nm,
    pub vertical: bool,
    pub style: TextStyle,
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlagShape {
    Dot,
    Round,
    Diamond,
    Rectangle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelKind {
    Local,
    Hierarchical,
    Global,
}

/// The outline of a label or a sheet pin, which tells the direction of the signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Input,
    Output,
    Bidirectional,
    TriState,
    Passive,
}

/// A box on one page that stands for another page.
#[derive(Debug, Clone)]
pub struct SheetSymbol {
    pub node: NodeId,
    pub uuid: String,
    pub name: String,
    pub file: String,
    pub at: Pt,
    pub size: Pt,
    pub pen: Pen,
    pub fill: Paint,
    pub on_board: bool,
    pub in_bom: bool,
    pub in_simulation: bool,
    pub dnp: bool,
    pub fields: Vec<Field>,
    pub pins: Vec<SheetPin>,
    /// Page numbers by path of the page this box is on.
    pub page_numbers: Vec<(String, String)>,
    /// By the path of the page this box is on.
    pub variants: Vec<(String, Vec<Difference>)>,
}

#[derive(Debug, Clone)]
pub struct SheetPin {
    pub node: NodeId,
    pub uuid: String,
    pub name: String,
    pub at: Pt,
    pub shape: Shape,
    pub vertical: bool,
    pub style: TextStyle,
}
