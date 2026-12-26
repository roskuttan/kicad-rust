use ecad_edit::History;
use crate::layer::{Layer, LayerSet};
use crate::read::Names;
use crate::variants::Difference;
pub use ecad_barcode::{Correction, Kind as BarcodeKind};
use ecad_geom::{Angle, Arc, Chain, Nm, Pt, Transform};
pub use ecad_geom::{EndShape, Fill, Geometry, HAlign, LineEnd, LineStyle, Stroke, VAlign};
use ecad_project::{Pictures, Project, Variant};
use ecad_sexpr::{Doc, NodeId};
use std::path::PathBuf;

/// Index into [`Board::nets`]. Net 0 is "no net".
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, Default)]
pub struct NetId(pub u32);

impl NetId {
    pub const NONE: NetId = NetId(0);
}

/// Boards that this one took the place of, or that took its place and were taken back.
#[derive(Clone, Debug, Default)]
pub(crate) struct Swaps {
    pub before: Option<std::sync::Arc<Swap>>,
    pub after: Option<std::sync::Arc<Swap>>,
}

/// The other board, and the name of the change between the two.
#[derive(Clone, Debug)]
pub(crate) struct Swap {
    pub label: String,
    pub board: Board,
}

/// A board. All positions are in board coordinates, including those of parts of footprints.
///
/// Every item knows its node in [`Board::doc`], which still holds the whole file, so what this
/// model does not cover is never lost on save.
#[derive(Clone, Debug)]
pub struct Board {
    pub doc: Doc,
    /// The file format's date, such as 20241229.
    pub version: u32,
    pub generator: String,
    pub thickness: Nm,
    pub margins: Margins,
    /// Openings in the solder mask that would leave less than this between them are joined.
    pub mask_min_width: Nm,
    /// Whether solder mask covers vias on the front and on the back.
    pub tented: (bool, bool),
    /// Lengths of dashes and gaps, in line widths.
    pub dash_ratio: f64,
    pub gap_ratio: f64,
    /// Shifts the patterns of zones on some layers.
    pub pattern_offsets: Vec<(Layer, Pt)>,
    pub paper: ecad_project::Paper,
    pub title: String,
    /// By the names texts use for them: `TITLE`, `ISSUE_DATE`, `REVISION`, `COMPANY`, `COMMENT1`.
    pub title_block: Vec<(String, String)>,
    /// Where the board was read from. Empty if it was not read from a file.
    pub path: PathBuf,
    /// Settings and rules to go by instead of those in the files next to the board.
    pub beside: Beside,
    pub project: Project,
    /// Names usable as `${NAME}` in texts, as the project had them when the board was saved.
    pub properties: Vec<(String, String)>,
    /// The variants that the file lists, see [`Board::variants`].
    pub(crate) listed_variants: Vec<Variant>,
    /// The chosen variant.
    pub(crate) variant: String,
    pub layers: Vec<LayerDef>,
    pub nets: Vec<String>,
    pub footprints: Vec<Footprint>,
    pub tracks: Vec<Track>,
    pub vias: Vec<Via>,
    pub zones: Vec<Zone>,
    pub shapes: Vec<Shape>,
    pub texts: Vec<Text>,
    pub text_boxes: Vec<TextBox>,
    pub tables: Vec<Table>,
    pub dimensions: Vec<Dimension>,
    pub barcodes: Vec<Barcode>,
    pub targets: Vec<Target>,
    /// Items this model does not interpret yet, with their keyword.
    pub others: Vec<(String, NodeId)>,
    pub warnings: Vec<Warning>,
    pub(crate) names: Names,
    pub(crate) history: History,
    pub(crate) swaps: Swaps,
    pub(crate) pictures: Pictures,
}

/// What the files next to a board will hold, while it is not decided yet whether they shall.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Beside {
    /// The text of the `.kicad_pro` file. `None` if the file itself counts.
    pub settings: Option<std::sync::Arc<str>>,
    /// The same for the `.kicad_dru` file.
    pub rules: Option<std::sync::Arc<str>>,
}

/// How much larger than the copper the openings are. `None` asks the next level up: pad, then
/// footprint, then board.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Margins {
    pub mask: Option<Nm>,
    pub paste: Option<Nm>,
    /// Part of the pad's size added to `paste`.
    pub paste_ratio: Option<f64>,
}

impl Margins {
    pub fn or(self, o: Margins) -> Margins {
        Margins {
            mask: self.mask.or(o.mask),
            paste: self.paste.or(o.paste),
            paste_ratio: self.paste_ratio.or(o.paste_ratio),
        }
    }
}

/// What happens to a plated hole's copper on layers where nothing connects to it.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Unconnected {
    #[default]
    Keep,
    /// Removed on inner layers only.
    KeepEnds,
    Remove,
    /// Never on inner layers, connected or not.
    EndsOnly,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Warning {
    pub node: NodeId,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct LayerDef {
    pub layer: Layer,
    pub user_name: Option<String>,
    /// `signal`, `power`, `mixed`, `jumper` or `user` and its variants.
    pub kind: String,
}

#[derive(Clone, Debug)]
pub struct Footprint {
    pub node: NodeId,
    /// `Library:Name`.
    pub lib_id: String,
    pub transform: Transform,
    /// `F.Cu` or `B.Cu`.
    pub side: Layer,
    pub locked: bool,
    /// Words from `(attr ...)`: `smd`, `through_hole`, `dnp`, `exclude_from_bom` and so on.
    pub attributes: Vec<String>,
    pub margins: Margins,
    /// Reference and value are in here too.
    pub texts: Vec<Text>,
    pub pads: Vec<Pad>,
    pub shapes: Vec<Shape>,
    pub zones: Vec<Zone>,
    pub text_boxes: Vec<TextBox>,
    pub tables: Vec<Table>,
    pub dimensions: Vec<Dimension>,
    pub barcodes: Vec<Barcode>,
    pub others: Vec<(String, NodeId)>,
    /// What is different in which variant. If one is chosen for the board, the attributes and
    /// fields above are those of it.
    pub variants: Vec<Difference>,
}

impl Board {
    /// Finds a footprint by its id or its reference.
    pub fn footprint(&self, name: &str) -> Option<&Footprint> {
        let by_id = self.footprints.iter().find(|f| self.doc_id(f.node) == Some(name));
        by_id.or_else(|| self.footprints.iter().find(|f| f.reference().eq_ignore_ascii_case(name)))
    }

    fn doc_id(&self, node: NodeId) -> Option<&str> {
        let id = self.doc.find(node, "uuid").or_else(|| self.doc.find(node, "tstamp"))?;
        Some(self.doc.raw(self.doc.arg(id, 0)?).trim_matches('"'))
    }
}

impl Footprint {
    pub fn field(&self, name: &str) -> Option<&str> {
        self.texts
            .iter()
            .find(|t| t.field.as_deref() == Some(name))
            .map(|t| t.text.as_str())
    }

    pub fn reference(&self) -> &str {
        self.field("Reference").unwrap_or("")
    }

    pub fn value(&self) -> &str {
        self.field("Value").unwrap_or("")
    }

    pub fn has_attribute(&self, name: &str) -> bool {
        self.attributes.iter().any(|a| a == name)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum PadKind {
    ThroughHole,
    Smd,
    /// Edge connector contact: no paste.
    Connector,
    /// Copper that belongs to the footprint but not to the part.
    NonComponent,
    /// Unplated hole.
    Mechanical,
}

#[derive(Clone, Debug)]
pub struct Pad {
    pub node: NodeId,
    pub number: String,
    pub kind: PadKind,
    pub position: Pt,
    /// Measured on the board, not relative to the footprint.
    pub angle: Angle,
    pub layers: LayerSet,
    pub drill: Option<Drill>,
    pub net: NetId,
    pub stack: PadStack,
    pub margins: Margins,
    pub unconnected: Unconnected,
    /// Layers where a zone joins the hole, so the copper stays. None if no fill has decided yet.
    pub zone_layers: Option<LayerSet>,
    pub clearance: Option<Nm>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Drill {
    pub size: Pt,
    /// A slot with round ends instead of a round hole.
    pub slot: bool,
}

/// The pad's copper on each layer.
#[derive(Clone, Debug)]
pub enum PadStack {
    Same(PadCopper),
    FrontInnerBack { front: PadCopper, inner: PadCopper, back: PadCopper },
    /// The first entry is the front layer's and stands in for layers that are not listed.
    Custom(Vec<(Layer, PadCopper)>),
}

impl PadStack {
    pub fn on(&self, layer: Layer) -> &PadCopper {
        match self {
            PadStack::Same(c) => c,
            PadStack::FrontInnerBack { front, inner, back } => match layer {
                Layer::B_CU | Layer::B_MASK | Layer::B_PASTE => back,
                l if l.is_copper() && l != Layer::F_CU => inner,
                _ => front,
            },
            PadStack::Custom(layers) => {
                let copper = match layer {
                    Layer::B_MASK | Layer::B_PASTE => Layer::B_CU,
                    l if l.is_copper() => l,
                    _ => Layer::F_CU,
                };
                let found = layers.iter().find(|(l, _)| *l == copper).or(layers.first());
                // The reader always stores the front layer.
                &found.expect("a pad stack is never empty").1
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct PadCopper {
    pub shape: PadShape,
    pub size: Pt,
    /// Distance from the hole to the middle of the copper, before the pad is turned.
    pub offset: Pt,
}

#[derive(Clone, Debug)]
pub enum PadShape {
    Circle,
    Rect,
    Oval,
    /// How much longer one side is than the other.
    Trapezoid { delta: Pt },
    RoundRect { radius_ratio: f64 },
    ChamferedRect { radius_ratio: f64, chamfer_ratio: f64, corners: Corners },
    /// Drawings joined with a small round or square pad, in the pad's own coordinates.
    Custom { round_anchor: bool, shapes: Vec<Shape> },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Corners {
    pub top_left: bool,
    pub top_right: bool,
    pub bottom_left: bool,
    pub bottom_right: bool,
}

impl Corners {
    pub fn any(self) -> bool {
        self.top_left || self.top_right || self.bottom_left || self.bottom_right
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Track {
    pub node: NodeId,
    pub start: Pt,
    pub end: Pt,
    /// Set for a curved track.
    pub mid: Option<Pt>,
    pub width: Nm,
    pub layer: Layer,
    pub net: NetId,
    pub locked: bool,
    /// The solder mask is open along the track.
    pub mask_opening: bool,
    /// How much wider that opening is on each side. `None` asks the board.
    pub mask_margin: Option<Nm>,
}

impl Track {
    pub fn arc(&self) -> Option<Arc> {
        self.mid.map(|mid| Arc { start: self.start, mid, end: self.end })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ViaKind {
    Through,
    Blind,
    Buried,
    Micro,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Via {
    pub node: NodeId,
    pub kind: ViaKind,
    pub position: Pt,
    pub drill: Nm,
    pub top: Layer,
    pub bottom: Layer,
    pub net: NetId,
    pub locked: bool,
    /// Overrides [`Board::tented`].
    pub tented: (Option<bool>, Option<bool>),
    pub unconnected: Unconnected,
    /// As in [`Pad::zone_layers`].
    pub zone_layers: Option<LayerSet>,
    size: Nm,
    /// Diameters on layers that differ from the first.
    pub(crate) sizes: Vec<(LayerSet, Nm)>,
}

impl Via {
    /// A through via without a size.
    pub fn new(node: NodeId) -> Via {
        Via {
            node,
            kind: ViaKind::Through,
            position: Pt::default(),
            drill: 0,
            top: Layer::F_CU,
            bottom: Layer::B_CU,
            net: NetId::NONE,
            locked: false,
            tented: (None, None),
            unconnected: Unconnected::Keep,
            zone_layers: None,
            size: 0,
            sizes: Vec::new(),
        }
    }

    /// Sets the size on the layers that do not have their own.
    pub fn set_size(&mut self, size: Nm) {
        self.size = size;
    }

    pub fn size_on(&self, layer: Layer) -> Nm {
        self.sizes.iter().find(|(set, _)| set.contains(layer)).map_or(self.size, |(_, s)| *s)
    }

    /// The layers whose size is set on its own. A via that only tells the front, the back and what
    /// is between apart has [`LayerSet::INNER_COPPER`] among them.
    pub fn sizes(&self) -> &[(LayerSet, Nm)] {
        &self.sizes
    }

    pub fn largest_size(&self) -> Nm {
        self.sizes.iter().fold(self.size, |all, s| all.max(s.1))
    }

    pub fn layers(&self) -> LayerSet {
        LayerSet::copper_span(self.top, self.bottom)
    }
}

#[derive(Clone, Debug)]
pub struct Zone {
    pub node: NodeId,
    pub name: String,
    pub net: NetId,
    pub layers: LayerSet,
    pub priority: u32,
    pub min_thickness: Nm,
    pub clearance: Nm,
    /// Outline first, then its holes.
    pub outline: Vec<Chain>,
    /// Copper as last poured. Holes are joined to the outside by a cut of zero width.
    pub fills: Vec<ZoneFill>,
    /// Set for an area that forbids things instead of holding copper.
    pub keepout: Option<Keepout>,
    /// Old boards drew the fill's edge with a pen this wide, so the copper is larger than `fills`.
    pub fill_pen: Nm,
    pub pour: Pour,
    pub corners: ZoneCorners,
    pub islands: Islands,
    /// Set for a zone that smooths the way from a track to something wider.
    pub teardrop: Option<Teardrop>,
    /// Shifts the pattern of [`Pour::Hatch`] and [`Pour::Thieving`] on some layers. Goes before
    /// [`Board::pattern_offsets`].
    pub pattern_offsets: Vec<(Layer, Pt)>,
}

/// What a zone is filled with.
#[derive(Clone, PartialEq, Debug, Default)]
pub enum Pour {
    #[default]
    Solid,
    Hatch(Hatch),
    Thieving(Thieving),
}

/// Crossed lines of copper.
#[derive(Clone, PartialEq, Debug)]
pub struct Hatch {
    pub line_width: Nm,
    /// Between two lines.
    pub gap: Nm,
    pub angle: Angle,
    /// 0 for square holes, 1 for cut corners, 2 and more for round ones.
    pub smoothing: u32,
    /// How much of a corner that takes, 1 for all of it.
    pub smoothing_ratio: f64,
    /// Holes with less than this part of a whole hole's area are filled.
    pub min_hole_ratio: f64,
}

/// Copper without a net that evens out the plating.
#[derive(Clone, PartialEq, Debug)]
pub struct Thieving {
    pub pattern: ThievingPattern,
    /// Of a dot or square.
    pub size: Nm,
    /// Between two dots, squares or lines.
    pub gap: Nm,
    pub line_width: Nm,
    /// Every other row is shifted by half a step.
    pub stagger: bool,
    pub angle: Angle,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ThievingPattern {
    #[default]
    Dots,
    Squares,
    Lines,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ZoneCorners {
    #[default]
    Sharp,
    Cut(Nm),
    Round(Nm),
}

/// What happens to pieces of copper that nothing connects to.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Islands {
    #[default]
    Remove,
    Keep,
    /// Smaller ones go. In square nanometres.
    RemoveBelow(f64),
}

/// What a teardrop widens.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Teardrop {
    /// The way into a pad or via.
    Pad,
    /// The way into a wider track.
    Track,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ZoneFill {
    pub layer: Layer,
    pub island: bool,
    pub outline: Chain,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Keepout {
    pub tracks: bool,
    pub vias: bool,
    pub pads: bool,
    pub copper: bool,
    pub footprints: bool,
}

#[derive(Clone, Debug)]
pub struct Shape {
    pub node: NodeId,
    pub geometry: Geometry,
    pub width: Nm,
    pub style: LineStyle,
    pub fill: Fill,
    pub layers: LayerSet,
    pub net: NetId,
    pub locked: bool,
    /// Grows the solder mask opening over the shape. `None` asks the board.
    pub mask_margin: Option<Nm>,
    /// What stands at the start and at the end of a line or curve.
    pub ends: [Option<LineEnd>; 2],
}

/// A cross in a circle, for lining up films.
#[derive(Clone, Debug)]
pub struct Target {
    pub node: NodeId,
    pub position: Pt,
    pub size: Nm,
    pub width: Nm,
    pub layer: Layer,
    /// The cross is an X instead of a plus.
    pub diagonal: bool,
}

#[derive(Clone, Debug)]
pub struct Text {
    pub node: NodeId,
    /// `Reference`, `Value` or another field's name. `None` for plain text.
    pub field: Option<String>,
    pub text: String,
    pub position: Pt,
    /// Measured on the board.
    pub angle: Angle,
    /// Turned by 180° where it would otherwise be upside down.
    pub keep_upright: bool,
    pub layer: Layer,
    pub visible: bool,
    pub knockout: bool,
    /// Width and height of a letter.
    pub size: Pt,
    /// Of the regular weight, also when `bold`. `None` lets the size decide.
    pub thickness: Option<Nm>,
    pub bold: bool,
    pub italic: bool,
    pub mirror: bool,
    pub h_align: HAlign,
    pub v_align: VAlign,
    pub line_spacing: f64,
    /// `None` for KiCad's own stroke font.
    pub font: Option<String>,
    /// The letters of an outline font as KiCad last drew them: outlines, each with its holes.
    pub drawn: Vec<Vec<Chain>>,
}

#[derive(Clone, Debug)]
pub struct Barcode {
    pub kind: BarcodeKind,
    /// What it says. It stands under the bars if it is visible.
    pub text: Text,
    /// Its middle, without the text.
    pub position: Pt,
    /// Measured on the board.
    pub angle: Angle,
    pub size: Pt,
    pub layer: Layer,
    /// Light on dark, with at least this much dark around it.
    pub knockout: bool,
    pub margin: Pt,
    pub locked: bool,
}

/// Text that breaks its lines to fit into a box.
#[derive(Clone, Debug)]
pub struct TextBox {
    /// Its position is where the box and the alignment put it.
    pub text: Text,
    /// Seen along the text: top left, top right, bottom right, bottom left.
    pub corners: [Pt; 4],
    /// Longest line that fits, not counting the pen.
    pub column: Nm,
    pub border: Option<Stroke>,
    pub locked: bool,
}

#[derive(Clone, Debug)]
pub struct Table {
    pub node: NodeId,
    pub layer: Layer,
    pub locked: bool,
    pub columns: usize,
    /// Row by row. Cells hidden under a larger neighbour are there too, with a span of 0.
    pub cells: Vec<Cell>,
    /// Around the table.
    pub outline: Option<Stroke>,
    /// Around the cells of the first row, instead of `row_lines` and `column_lines`.
    pub header: Option<Stroke>,
    pub row_lines: Option<Stroke>,
    pub column_lines: Option<Stroke>,
}

#[derive(Clone, Debug)]
pub struct Cell {
    pub content: TextBox,
    /// How many columns and rows it covers.
    pub span: (usize, usize),
}

/// A measured distance with its arrows. The scene works out the lines and the text.
#[derive(Clone, Debug)]
pub struct Dimension {
    pub node: NodeId,
    pub kind: DimensionKind,
    pub start: Pt,
    pub end: Pt,
    /// What it says and where it says it are only fixed for some kinds.
    pub text: Text,
    pub text_place: TextPlace,
    /// The text runs along the dimension's line.
    pub align_text: bool,
    pub format: DimensionFormat,
    pub line_width: Nm,
    pub arrow_length: Nm,
    /// Arrows point from outside at the measured part.
    pub inward: bool,
    /// Gap between the measured point and the line that starts there.
    pub extension_offset: Nm,
    /// How far that line goes past the arrows.
    pub extension_height: Nm,
    pub locked: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DimensionKind {
    Aligned { height: Nm },
    Orthogonal { height: Nm, vertical: bool },
    Leader { frame: TextFrame },
    Radial { leader: Nm },
    Center,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TextFrame {
    #[default]
    None,
    Rect,
    Circle,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TextPlace {
    #[default]
    Outside,
    Inline,
    Manual,
}

#[derive(Clone, Debug)]
pub struct DimensionFormat {
    pub prefix: String,
    pub suffix: String,
    pub units: Units,
    pub units_style: UnitsStyle,
    /// Digits after the point.
    pub precision: usize,
    /// Written instead of the measured value.
    pub instead: Option<String>,
    pub trim_zeroes: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Units {
    Inch,
    Mils,
    Mm,
    Cm,
    Um,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UnitsStyle {
    None,
    /// `1 mm`
    Bare,
    /// `1 (mm)`
    Parentheses,
}
