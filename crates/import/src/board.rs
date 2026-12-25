//! A board in terms every format can be told in. Positions are in nanometres with y pointing
//! down, angles run counter-clockwise on screen.

pub use ecad_board::{
    BarcodeKind, Corners, Correction, DimensionFormat, DimensionKind, Hatch, Islands, Keepout,
    Layer, LayerSet, PadKind, TextFrame, TextPlace, Unconnected, Units, UnitsStyle, ZoneCorners,
};
use ecad_geom::{Angle, Chain, Fill, Geometry, HAlign, LineStyle, Nm, Pt, VAlign};
use ecad_poly::Ring;

/// Index into [`Board::nets`]. Net 0 is "no net".
pub type Net = usize;

#[derive(Clone, Debug, Default)]
pub struct Board {
    /// Width and height of the page. `None` picks one that fits the board.
    pub page: Option<Pt>,
    pub title: TitleBlock,
    /// Copper from front to back, then the others.
    pub layers: Vec<LayerDef>,
    /// From front to back. Empty if the format says nothing.
    pub stackup: Vec<StackLayer>,
    pub thickness: Nm,
    pub mask_margin: Nm,
    pub paste_margin: Nm,
    /// Whether solder mask covers vias on the front and on the back.
    pub tented: (bool, bool),
    /// What drill files and positions are measured from.
    pub origin: Option<Pt>,
    /// How far places can be off because the file has few digits.
    pub precision: Nm,
    /// The first one is empty.
    pub nets: Vec<String>,
    pub footprints: Vec<Footprint>,
    /// How footprints lie in their libraries, by the same names. Of others, the first one on the
    /// board becomes the one in the library.
    pub templates: Vec<Footprint>,
    pub tracks: Vec<Track>,
    pub vias: Vec<Via>,
    pub zones: Vec<Zone>,
    pub drawings: Vec<Drawing>,
    /// The names of what several drawings make together.
    pub groups: Vec<String>,
    pub texts: Vec<Text>,
    pub dimensions: Vec<Dimension>,
    pub barcodes: Vec<Barcode>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TitleBlock {
    pub title: String,
    pub date: String,
    pub revision: String,
    pub company: String,
    pub comments: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LayerDef {
    pub layer: Layer,
    /// What it was called, if that says more than our name.
    pub name: Option<String>,
    pub kind: LayerKind,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum LayerKind {
    #[default]
    Signal,
    Power,
    Jumper,
    User,
    /// Drawings that belong to one side.
    Front,
    Back,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StackLayer {
    pub kind: StackKind,
    pub thickness: Nm,
    pub material: String,
    pub epsilon: Option<f64>,
    pub loss: Option<f64>,
    pub color: String,
}

impl StackLayer {
    /// One that says nothing yet.
    pub fn empty() -> StackLayer {
        StackLayer {
            kind: StackKind::Prepreg,
            thickness: 0,
            material: String::new(),
            epsilon: None,
            loss: None,
            color: String::new(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StackKind {
    Copper(Layer),
    Core,
    Prepreg,
    /// Solder mask, paste or silkscreen.
    Outer(Layer),
}

/// Parts of a footprint are measured from its position before it is turned, with y down. On the
/// back they are already mirrored, so they are where one sees them from the front.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Footprint {
    /// What this part's ids are made from. It has to differ from all others.
    pub key: String,
    pub library: String,
    pub name: String,
    pub description: String,
    pub position: Pt,
    pub angle: Angle,
    pub back: bool,
    pub locked: bool,
    /// Reference and value come first.
    pub fields: Vec<Field>,
    pub mounting: Mounting,
    /// Not in the schematic, such as a mounting hole.
    pub board_only: bool,
    pub not_in_bom: bool,
    pub not_in_positions: bool,
    pub not_fitted: bool,
    /// The way to its symbol: ids of the sheets and of the symbol.
    pub path: Option<String>,
    pub sheet_name: String,
    pub sheet_file: String,
    /// Which footprints fit its symbol.
    pub filters: Vec<String>,
    /// The name of each unit of its symbol, with its pins.
    pub units: Vec<(String, Vec<String>)>,
    pub pads: Vec<Pad>,
    pub drawings: Vec<Drawing>,
    pub texts: Vec<Text>,
    /// Areas that forbid something. Their outlines are in the footprint's own frame too.
    pub zones: Vec<Zone>,
    pub barcodes: Vec<Barcode>,
    pub models: Vec<Model>,
    /// Pads that are joined on purpose though their nets differ, as lists such as `1, 2`.
    pub net_ties: Vec<String>,
    /// The solder mask is open between pads on purpose.
    pub mask_bridges: bool,
    /// Component classes, which design rules can speak of.
    pub classes: Vec<String>,
    /// An index into [`Board::groups`].
    pub group: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mounting {
    Smd,
    ThroughHole,
    #[default]
    Other,
}

impl Mounting {
    /// How a part with these pads is held on the board. Holes under a pad that lies on the
    /// surface only carry heat away.
    pub fn of(pads: &[Pad]) -> Mounting {
        let on_surface =
            |n: &str| pads.iter().any(|p| p.kind == PadKind::Smd && p.number.as_str() == n);
        let mut holes = pads.iter().filter(|p| p.kind == PadKind::ThroughHole);
        if holes.any(|p| !on_surface(&p.number)) {
            Mounting::ThroughHole
        } else if pads.iter().any(|p| p.kind == PadKind::Smd) {
            Mounting::Smd
        } else {
            Mounting::Other
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: String,
    pub text: Text,
}

/// Where a 3D model stands, in millimetres and degrees, as KiCad files have it.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    /// The name in [`crate::Import::models`].
    pub file: String,
    pub offset: [f64; 3],
    pub rotate: [f64; 3],
    pub scale: [f64; 3],
    pub opacity: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pad {
    pub number: String,
    pub kind: PadKind,
    pub position: Pt,
    /// Relative to the footprint.
    pub angle: Angle,
    pub layers: LayerSet,
    pub hole: Option<Hole>,
    pub net: Net,
    pub copper: Stack,
    pub mask_margin: Option<Nm>,
    pub paste_margin: Option<Nm>,
    pub clearance: Option<Nm>,
    pub connect: Option<Connect>,
    /// Overrides what a zone says about its spokes.
    pub thermal: Option<Thermal>,
    pub unconnected: Unconnected,
    /// Length of the wire inside the part.
    pub die_length: Nm,
    /// In picoseconds.
    pub die_delay: f64,
    /// The name and the kind of its pin, as KiCad writes them.
    pub pin_name: String,
    pub pin_kind: String,
}

impl Pad {
    /// A pad without a hole that follows the board in all else.
    pub fn smd(number: impl Into<String>, position: Pt, size: Pt, layers: LayerSet) -> Pad {
        Pad {
            number: number.into(),
            kind: PadKind::Smd,
            position,
            angle: Angle::ZERO,
            layers,
            hole: None,
            net: 0,
            copper: Stack::Same(Copper { shape: PadShape::Rect, size, offset: Pt::default() }),
            mask_margin: None,
            paste_margin: None,
            clearance: None,
            connect: None,
            thermal: None,
            unconnected: Unconnected::Keep,
            die_length: 0,
            die_delay: 0.0,
            pin_name: String::new(),
            pin_kind: String::new(),
        }
    }
}

/// How a zone reaches a pad.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Thermal {
    pub gap: Nm,
    pub spoke: Nm,
    /// Of the first spoke. The others stand at right angles to it.
    pub angle: Angle,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Hole {
    pub size: Pt,
    pub slot: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stack {
    Same(Copper),
    FrontInnerBack {
        front: Copper,
        inner: Copper,
        back: Copper,
    },
    /// Front first. All copper layers of the board are there.
    Custom(Vec<(Layer, Copper)>),
}

impl Stack {
    pub fn front(&self) -> &Copper {
        match self {
            Stack::Same(c) | Stack::FrontInnerBack { front: c, .. } => c,
            Stack::Custom(all) => &all.first().expect("a stack has a front").1,
        }
    }

    pub fn each_mut(&mut self, mut f: impl FnMut(&mut Copper)) {
        match self {
            Stack::Same(c) => f(c),
            Stack::FrontInnerBack { front, inner, back } => {
                [front, inner, back].map(f).into_iter().collect()
            }
            Stack::Custom(all) => all.iter_mut().for_each(|(_, c)| f(c)),
        }
    }
}

/// The copper of a pad on one layer.
#[derive(Clone, Debug, PartialEq)]
pub struct Copper {
    pub shape: PadShape,
    pub size: Pt,
    /// From the hole to the middle of the copper, before the pad is turned.
    pub offset: Pt,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PadShape {
    Circle,
    Rect,
    Oval,
    Trapezoid {
        delta: Pt,
    },
    /// The radius as a part of the shorter side.
    RoundRect {
        radius: f64,
    },
    Chamfered {
        radius: f64,
        chamfer: f64,
        corners: Corners,
    },
    /// Drawings around the pad's position, joined with a small pad of `size`.
    Custom {
        round_anchor: bool,
        shapes: Vec<Drawing>,
    },
}

/// How a zone joins what lies in it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Connect {
    #[default]
    Thermal,
    Solid,
    /// Thermal for pads with holes, solid for the others.
    HolesThermal,
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drawing {
    pub geometry: Geometry,
    pub width: Nm,
    pub style: LineStyle,
    pub fill: Fill,
    pub layers: LayerSet,
    pub net: Net,
    pub locked: bool,
    /// Grows the solder mask opening if a mask layer is in `layers`.
    pub mask_margin: Option<Nm>,
    /// An index into [`Board::groups`], for drawings of the board.
    pub group: Option<usize>,
}

impl Drawing {
    pub fn line(geometry: Geometry, width: Nm, layer: Layer) -> Drawing {
        Drawing {
            geometry,
            width,
            style: LineStyle::Solid,
            fill: Fill::None,
            layers: LayerSet::of(&[layer]),
            net: 0,
            locked: false,
            group: None,
            mask_margin: None,
        }
    }

    pub fn filled(geometry: Geometry, layer: Layer) -> Drawing {
        Drawing { fill: Fill::Solid, ..Drawing::line(geometry, 0, layer) }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub text: String,
    pub position: Pt,
    /// On the board, also for texts of footprints.
    pub angle: Angle,
    pub layer: Layer,
    pub visible: bool,
    pub knockout: bool,
    /// Turned where it would be upside down. Only for texts of footprints.
    pub keep_upright: bool,
    /// Width and height of a letter.
    pub size: Pt,
    pub thickness: Option<Nm>,
    pub bold: bool,
    pub italic: bool,
    pub mirror: bool,
    pub h_align: HAlign,
    pub v_align: VAlign,
    /// `None` for the stroke font.
    pub font: Option<String>,
    /// Lines are broken to fit into this box. The position is then not used.
    pub frame: Option<Frame>,
    pub locked: bool,
    /// An index into [`Board::groups`], for texts of the board.
    pub group: Option<usize>,
}

/// The box of a text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// Clockwise from the top left as one reads the text.
    pub corners: [Pt; 4],
    pub margin: Nm,
    pub border: Option<Nm>,
}

impl Text {
    /// A field of a part that is not shown.
    pub fn hidden(text: impl Into<String>, back: bool) -> Text {
        let layer = if back { Layer::B_FAB } else { Layer::F_FAB };
        Text { visible: false, mirror: back, ..Text::new(text, Pt::default(), layer) }
    }

    pub fn new(text: impl Into<String>, position: Pt, layer: Layer) -> Text {
        Text {
            text: text.into(),
            position,
            angle: Angle::ZERO,
            layer,
            visible: true,
            knockout: false,
            keep_upright: false,
            size: ecad_geom::pt(1_000_000, 1_000_000),
            thickness: Some(150_000),
            bold: false,
            italic: false,
            mirror: false,
            h_align: HAlign::Center,
            v_align: VAlign::Center,
            font: None,
            frame: None,
            locked: false,
            group: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Barcode {
    pub kind: BarcodeKind,
    pub text: String,
    pub text_height: Nm,
    pub show_text: bool,
    pub position: Pt,
    pub angle: Angle,
    pub size: Pt,
    pub layer: Layer,
    pub knockout: bool,
    pub margin: Pt,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub start: Pt,
    /// Set for a curved track.
    pub mid: Option<Pt>,
    pub end: Pt,
    pub width: Nm,
    pub layer: Layer,
    pub net: Net,
    pub locked: bool,
    /// The solder mask is open along the track, wider by this much on each side.
    pub mask_opening: Option<Nm>,
    pub group: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Via {
    pub position: Pt,
    pub hole: Nm,
    pub size: Nm,
    /// Layers where the size is another one.
    pub sizes: Vec<(Layer, Nm)>,
    pub top: Layer,
    pub bottom: Layer,
    pub micro: bool,
    pub net: Net,
    pub locked: bool,
    /// Overrides [`Board::tented`].
    pub tented: (Option<bool>, Option<bool>),
    pub filled: bool,
    pub capped: bool,
    pub unconnected: Unconnected,
    pub group: Option<usize>,
}

/// How the parts of a room are chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Room {
    /// All of a sheet of the schematic, by its path.
    Sheet(String),
    /// All of a component class.
    Class(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Zone {
    pub name: String,
    pub net: Net,
    pub layers: LayerSet,
    pub locked: bool,
    pub priority: u32,
    pub clearance: Nm,
    pub min_thickness: Nm,
    pub connect: Connect,
    pub thermal_gap: Nm,
    pub spoke_width: Nm,
    /// Outline first, then its holes.
    pub outline: Vec<Chain>,
    /// The copper as the other program poured it, holes joined to the outside.
    pub fills: Vec<(Layer, Ring)>,
    /// It was poured, and nothing was left of it.
    pub empty: bool,
    pub hatch: Option<Hatch>,
    pub corners: ZoneCorners,
    pub islands: Islands,
    /// Set for an area that forbids things instead of holding copper.
    pub keepout: Option<Keepout>,
    /// A smooth end of a track.
    pub teardrop: bool,
    /// The parts that belong into a rule area.
    pub room: Option<Room>,
    pub group: Option<usize>,
}

impl Zone {
    pub fn new(outline: Vec<Chain>, layers: LayerSet) -> Zone {
        Zone {
            name: String::new(),
            net: 0,
            layers,
            locked: false,
            priority: 0,
            clearance: 200_000,
            min_thickness: 200_000,
            connect: Connect::Thermal,
            thermal_gap: 250_000,
            spoke_width: 250_000,
            outline,
            fills: Vec::new(),
            empty: false,
            hatch: None,
            corners: ZoneCorners::Sharp,
            islands: Islands::Remove,
            keepout: None,
            teardrop: false,
            room: None,
            group: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Dimension {
    pub kind: DimensionKind,
    pub start: Pt,
    pub end: Pt,
    pub layer: Layer,
    pub text: Text,
    pub text_place: TextPlace,
    /// The text runs along the line, whatever its own angle is.
    pub text_aligned: bool,
    pub format: DimensionFormat,
    pub line_width: Nm,
    pub arrow_length: Nm,
    pub inward: bool,
    pub extension_offset: Nm,
    pub extension_height: Nm,
    pub locked: bool,
    pub group: Option<usize>,
}

impl Board {
    /// The number of the net with this name, which is added if it is new.
    pub fn net(&mut self, name: &str) -> Net {
        if self.nets.is_empty() {
            self.nets.push(String::new());
        }
        self.nets.iter().position(|n| n == name).unwrap_or_else(|| {
            self.nets.push(name.to_owned());
            self.nets.len() - 1
        })
    }

    pub fn copper_layers(&self) -> impl Iterator<Item = Layer> + '_ {
        self.layers.iter().map(|l| l.layer).filter(|l| l.is_copper())
    }

    pub fn copper_set(&self) -> LayerSet {
        self.copper_layers().collect()
    }
}

impl Footprint {
    pub fn field(&self, name: &str) -> &str {
        self.fields.iter().find(|f| f.name == name).map_or("", |f| f.text.text.as_str())
    }

    pub fn reference(&self) -> &str {
        self.field("Reference")
    }

    /// Where a place on the board is for the parts of this footprint.
    pub fn local(&self, p: Pt) -> Pt {
        (p - self.position).rotated(-self.angle)
    }

    /// The other way round.
    pub fn global(&self, p: Pt) -> Pt {
        p.rotated(self.angle) + self.position
    }
}
