//! Turns a board or a page of a schematic into two kinds of simple shape per layer: rounded bars, which a graphics card
//! draws exactly at any zoom, and triangles.

mod barcode;
mod board;
mod dimension;
mod drill;
mod ending;
mod fields;
mod flash;
mod frame;
mod knockout;
mod mask;
mod pad;
mod page;
mod sink;
mod stroke;
mod table;
mod text;

pub use barcode::BarcodeDrawing;
pub use board::{build, build_again};
pub use dimension::Drawing as DimensionDrawing;
pub use drill::{DrillRow, MARKS, TABLE, build_drill_map};
pub use ending::{LineFigure, body as line_body, curve_body, figures as line_figures};
pub use fields::{FieldPlace, field_places, keep_fields_beside, place_fields};
pub use flash::Copper;
pub use frame::{FrameNote, PageNames, board_frame_texts, build_board_frame};
pub use pad::{mask_growth, paste_growth};
pub use page::{build_page, page_words};
pub use sink::{Counts, Memory};
pub use table::table_lines;
pub use text::{shown, text_angle, text_pen, text_style};

use ecad_board::{Layer, NetId};
use ecad_geom::{Angle, Color, Nm, Pt, Rect, Vec2};
use ecad_project::Picture;
use ecad_sexpr::NodeId;
use std::ops::Range;
use std::sync::Arc;

/// Curves are drawn with straight pieces that stay this close to the true curve.
pub const TOLERANCE: f64 = 500.0;

/// A box turned any way, with round corners. Tracks, vias and most pads are one of these.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Bar {
    pub center: [i32; 2],
    /// From the centre to the middle of one end.
    pub along: [f32; 2],
    /// Half the size across.
    pub across: f32,
    pub radius: f32,
    /// Index into [`Scene::items`].
    pub item: u32,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Vertex {
    pub at: [i32; 2],
    pub item: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Surface {
    Layer(Layer),
    /// Holes with copper inside.
    PlatedHoles,
    BareHoles,
    /// On a schematic, with the colour an item has been given instead of the usual one.
    Ink(Ink, Option<Color>),
}

/// What a schematic is drawn with, from the bottom up.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Ink {
    /// The frame and title block around the page.
    Frame,
    Picture,
    SheetFill,
    BodyFill,
    NoteFill,
    RuleArea,
    Note,
    Sheet,
    SheetName,
    SheetFile,
    SheetField,
    SheetPin,
    Bus,
    Wire,
    Body,
    Pin,
    PinName,
    PinNumber,
    Reference,
    Value,
    Field,
    LocalLabel,
    GlobalLabel,
    SheetLabel,
    Flag,
    NoConnect,
    NotFitted,
    Junction,
}

impl Ink {
    pub const ALL: [Ink; 28] = [
        Ink::Frame,
        Ink::Picture,
        Ink::SheetFill,
        Ink::BodyFill,
        Ink::NoteFill,
        Ink::RuleArea,
        Ink::Note,
        Ink::Sheet,
        Ink::SheetName,
        Ink::SheetFile,
        Ink::SheetField,
        Ink::SheetPin,
        Ink::Bus,
        Ink::Wire,
        Ink::Body,
        Ink::Pin,
        Ink::PinName,
        Ink::PinNumber,
        Ink::Reference,
        Ink::Value,
        Ink::Field,
        Ink::LocalLabel,
        Ink::GlobalLabel,
        Ink::SheetLabel,
        Ink::Flag,
        Ink::NoConnect,
        Ink::NotFitted,
        Ink::Junction,
    ];

    /// Areas that lie below the lines and are left out in black and white.
    pub fn is_fill(self) -> bool {
        matches!(self, Ink::SheetFill | Ink::BodyFill | Ink::NoteFill)
    }
}

/// The shapes on one surface, in the order of their items. So each item is one piece of it.
#[derive(Clone, Debug)]
pub struct Sheet {
    pub surface: Surface,
    pub bars: Vec<Bar>,
    pub vertices: Vec<Vertex>,
    /// Three per triangle.
    pub indices: Vec<u32>,
}

impl Sheet {
    /// The bars of an item.
    pub fn bars_of(&self, item: u32) -> Range<usize> {
        let first = self.bars.partition_point(|b| b.item < item);
        let count = self.bars[first..].partition_point(|b| b.item == item);
        first..first + count
    }

    /// The triangles of an item. Its corners are three times as many indices.
    pub fn triangles_of(&self, item: u32) -> Range<usize> {
        let (all, _) = self.indices.as_chunks::<3>();
        let owner = |t: &[u32; 3]| self.vertices[t[0] as usize].item;
        let first = all.partition_point(|t| owner(t) < item);
        let count = all[first..].partition_point(|t| owner(t) == item);
        first..first + count
    }
}

/// Where a shape came from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Track(u32),
    Via(u32),
    Zone(u32),
    Shape(u32),
    Text(u32),
    TextBox(u32),
    Table(u32),
    Dimension(u32),
    Target(u32),
    Barcode(u32),
    Pad { footprint: u32, pad: u32 },
    FootprintShape { footprint: u32, shape: u32 },
    FootprintText { footprint: u32, text: u32 },
    FootprintZone { footprint: u32, zone: u32 },
    FootprintTextBox { footprint: u32, text_box: u32 },
    FootprintTable { footprint: u32, table: u32 },
    FootprintDimension { footprint: u32, dimension: u32 },
    FootprintBarcode { footprint: u32, barcode: u32 },
    /// An item of a schematic page, or a field or a sheet pin.
    Node(NodeId),
    /// Index into the page's symbols, and into the pins of its library symbol.
    Pin { symbol: u32, pin: u32 },
    /// Index into the items of the frame around the page.
    Frame(u32),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Item {
    pub source: Source,
    pub net: NetId,
}

/// A picture, which lies below the shapes of its surface.
#[derive(Clone, Debug)]
pub struct Tile {
    pub surface: Surface,
    pub center: [i32; 2],
    /// From the centre to the middle of the right edge, and to that of the bottom edge.
    pub across: [f32; 2],
    pub down: [f32; 2],
    pub opacity: f32,
    pub picture: Arc<Picture>,
    /// Index into [`Scene::items`].
    pub item: u32,
}

/// A line of text, for searching and copying. What is seen of it are its bars.
#[derive(Clone, PartialEq, Debug)]
pub struct Word {
    pub text: String,
    /// The left end of the baseline.
    pub at: Vec2,
    pub angle: Angle,
    pub width: Nm,
    /// Of a large letter.
    pub height: Nm,
}

#[derive(Clone, Debug)]
pub struct Scene {
    pub sheets: Vec<Sheet>,
    pub tiles: Vec<Tile>,
    pub items: Vec<Item>,
    pub bounds: Rect,
    /// Outlines that cross themselves so badly that their area came out wrong.
    pub bad_outlines: Vec<Source>,
}

impl Scene {
    pub fn sheet(&self, surface: Surface) -> Option<&Sheet> {
        self.sheets.iter().find(|s| s.surface == surface)
    }

    pub fn counts(&self) -> Counts {
        Counts {
            bars: self.sheets.iter().map(|s| s.bars.len()).sum(),
            triangles: self.sheets.iter().map(|s| s.indices.len() / 3).sum(),
        }
    }
}

impl Tile {
    pub fn corners(&self) -> [Pt; 4] {
        let [x, y] = self.center.map(f64::from);
        let corner = |a: f64, d: f64| {
            let along = |i: usize| a * self.across[i] as f64 + d * self.down[i] as f64;
            ecad_geom::Vec2::new(x + along(0), y + along(1)).round()
        };
        [corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)]
    }

    pub fn bounds(&self) -> Rect {
        Rect::of(self.corners())
    }
}

impl Bar {
    /// The smallest box around it, on the safe side by a nanometre.
    pub fn bounds(&self) -> Rect {
        let [x, y] = self.along.map(f64::from);
        let length = x.hypot(y);
        let (across, radius) = (self.across as f64, self.radius as f64);
        let (ux, uy) = if length > 0.0 { (x / length, y / length) } else { (1.0, 0.0) };
        let (l, a) = ((length - radius).max(0.0), (across - radius).max(0.0));
        let half = |along: f64, side: f64| (l * along.abs() + a * side.abs() + radius).ceil() as Nm + 1;
        let (hx, hy) = (half(ux, uy), half(uy, ux));
        let c = Pt { x: self.center[0], y: self.center[1] };
        Rect::of([
            Pt { x: c.x.saturating_sub(hx), y: c.y.saturating_sub(hy) },
            Pt { x: c.x.saturating_add(hx), y: c.y.saturating_add(hy) },
        ])
    }
}
