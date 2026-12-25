//! The parts of a board as Altium stores them.

use crate::props::Props;
use crate::reader::Reader;
use ecad_geom::{Nm, Pt};

/// Stands for "none" in links between records.
const NONE: u16 = u16::MAX;

/// What the records of all copper and drawings start with.
#[derive(Clone, Debug, Default)]
pub struct Head {
    pub layer: u32,
    flags: (u8, u8),
    pub net: Option<usize>,
    pub polygon: Option<usize>,
    pub component: Option<usize>,
}

fn link(v: u16) -> Option<usize> {
    (v != NONE).then_some(v as usize)
}

impl Head {
    fn read(r: &mut Reader) -> Head {
        let layer = r.u8() as u32;
        let flags = (r.u8(), r.u8());
        let (net, polygon, component) = (link(r.u16()), link(r.u16()), link(r.u16()));
        r.skip(4);
        Head { layer, flags, net, polygon, component }
    }

    pub fn locked(&self) -> bool {
        self.flags.0 & 0x04 == 0
    }

    pub fn keepout(&self) -> bool {
        self.flags.1 == 2
    }

    /// Part of the outline of a polygon, not copper.
    pub fn is_outline(&self) -> bool {
        self.flags.0 & 0x02 != 0
    }

    pub fn is_teardrop(&self) -> bool {
        self.flags.0 & 0x10 != 0
    }

    pub fn tented(&self) -> (bool, bool) {
        (self.flags.0 & 0x20 != 0, self.flags.0 & 0x40 != 0)
    }

    /// Takes the layer's newer number where it says more than the old one.
    fn newer_layer(&mut self, v7: u32) {
        self.layer = newer_layer(self.layer, v7);
    }
}

pub const MECHANICAL: u32 = 0x0102_0000;

/// Newer files give layers another number. It only matters for mechanical layers above 16, for
/// which the old number has no place.
pub fn newer_layer(v6: u32, v7: u32) -> u32 {
    if v7 > MECHANICAL + 16 && v7 <= MECHANICAL + 1024 { v7 } else { v6 }
}

/// Things a keepout does not let in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Forbids(pub u8);

impl Forbids {
    pub const ALL: Forbids = Forbids(0x1f);
    pub const COPPER: Forbids = Forbids(4);

    pub fn vias(self) -> bool {
        self.0 & 1 != 0
    }
    pub fn tracks(self) -> bool {
        self.0 & 2 != 0
    }
    pub fn copper(self) -> bool {
        self.0 & 4 != 0
    }
    pub fn pads(self) -> bool {
        self.0 & (8 | 16) != 0
    }
}

#[derive(Clone, Debug)]
pub struct Arc {
    pub head: Head,
    pub center: Pt,
    pub radius: Nm,
    /// Counter-clockwise from start to end, in degrees.
    pub start: f64,
    pub end: f64,
    pub width: Nm,
    pub forbids: Forbids,
}

#[derive(Clone, Debug)]
pub struct Track {
    pub head: Head,
    pub start: Pt,
    pub end: Pt,
    pub width: Nm,
    pub forbids: Forbids,
}

/// A filled rectangle.
#[derive(Clone, Debug)]
pub struct FillRect {
    pub head: Head,
    pub a: Pt,
    pub b: Pt,
    pub angle: f64,
    pub forbids: Forbids,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum StackMode {
    #[default]
    Simple,
    TopMidBottom,
    Full,
}

impl StackMode {
    fn from(v: u8) -> StackMode {
        match v {
            1 => StackMode::TopMidBottom,
            2 => StackMode::Full,
            _ => StackMode::Simple,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Via {
    pub head: Head,
    pub position: Pt,
    pub diameter: Nm,
    pub hole: Nm,
    pub start_layer: u32,
    pub end_layer: u32,
    pub mode: StackMode,
    /// Top, 30 inner layers, bottom.
    pub diameters: Vec<Nm>,
    /// How much larger the openings of the solder mask are, if the via says so itself.
    pub mask: Option<(Nm, Nm)>,
    /// That is measured from the hole, not from the copper.
    pub mask_from_hole: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PadShape {
    Round,
    Rect,
    Octagon,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HoleShape {
    Round,
    Square,
    Slot,
}

/// The copper of a pad on one layer.
#[derive(Clone, Copy, Debug)]
pub struct PadLayer {
    pub shape: PadShape,
    pub size: Pt,
    pub offset: Pt,
    /// Radius of the corners in percent of the largest there can be, if it is a rounded rectangle.
    pub corner: Option<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Expansion {
    None,
    Rule,
    Manual(Nm),
}

#[derive(Clone, Debug)]
pub struct Pad {
    pub head: Head,
    pub name: String,
    pub position: Pt,
    pub angle: f64,
    pub mode: StackMode,
    /// Top, 30 inner layers, bottom.
    pub layers: Vec<PadLayer>,
    pub hole: Nm,
    pub hole_shape: HoleShape,
    pub slot: Nm,
    /// Relative to the pad.
    pub slot_angle: f64,
    pub plated: bool,
    pub paste: Expansion,
    pub mask: Expansion,
    pub die_length: Nm,
    /// In seconds.
    pub die_delay: f64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TextKind {
    Stroke,
    TrueType,
    Barcode { code39: bool },
}

#[derive(Clone, Debug)]
pub struct Text {
    pub head: Head,
    pub text: String,
    pub position: Pt,
    pub height: Nm,
    /// 1 is the usual one, 2 has no serifs, 3 has serifs.
    pub stroke_font: u16,
    pub angle: f64,
    pub mirrored: bool,
    pub stroke_width: Nm,
    pub is_comment: bool,
    pub is_designator: bool,
    pub kind: TextKind,
    pub bold: bool,
    pub italic: bool,
    pub font: String,
    /// Letters are cut out of a filled box.
    pub inverted: bool,
    pub border: Nm,
    /// The box has a size of its own.
    pub inverted_box: bool,
    pub size: Pt,
    /// 1 to 9: left top, left middle, left bottom, center top and so on. 3 if it is not said.
    pub justification: u8,
    pub in_frame: bool,
    pub offset: Nm,
    pub offset_border: bool,
    pub barcode_margin: Pt,
    pub barcode_inverted: bool,
}

/// A corner of an outline. The edge from it to the next one may be an arc.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Vertex {
    pub position: Pt,
    pub arc: Option<VertexArc>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct VertexArc {
    pub center: Pt,
    pub radius: Nm,
    pub start: f64,
    pub end: f64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RegionKind {
    Copper,
    PolygonCutout,
    Dashed,
    Unknown,
    Cavity,
    BoardCutout,
}

#[derive(Clone, Debug)]
pub struct Region {
    pub head: Head,
    pub kind: RegionKind,
    pub shape_based: bool,
    pub forbids: Forbids,
    pub sub_polygon: Option<usize>,
    pub outline: Vec<Vertex>,
    pub holes: Vec<Vec<Pt>>,
    pub props: Props,
}

/// A 3D body.
#[derive(Clone, Debug)]
pub struct Body {
    pub component: Option<usize>,
    pub props: Props,
    pub outline: Vec<Pt>,
}

/// The kinds of binary records, by their first byte.
pub mod kind {
    pub const ARC: u8 = 1;
    pub const PAD: u8 = 2;
    pub const VIA: u8 = 3;
    pub const TRACK: u8 = 4;
    pub const TEXT: u8 = 5;
    pub const FILL: u8 = 6;
    pub const REGION: u8 = 11;
    pub const BODY: u8 = 12;
}

/// What the ends of arcs, tracks and fills have in common: the layer's newer number and what a
/// keepout forbids.
fn tail(r: &mut Reader, head: &mut Head, before: usize) -> Forbids {
    let left = r.left();
    if left >= before + 4 {
        r.skip(before);
        head.newer_layer(r.u32());
    }
    if left >= before + 5 { Forbids(r.u8() & 0x1f) } else { Forbids(0) }
}

impl Arc {
    pub fn read(r: &mut Reader) -> Option<Arc> {
        let mut r = r.part();
        let mut head = Head::read(&mut r);
        let (center, radius) = (r.position(), r.length());
        let (start, end, width) = (r.f64(), r.f64(), r.length());
        r.skip(2);
        let failed = r.failed;
        let forbids = tail(&mut r, &mut head, 5);
        (!failed).then_some(Arc { head, center, radius, start, end, width, forbids })
    }
}

impl Track {
    pub fn read(r: &mut Reader) -> Option<Track> {
        let mut r = r.part();
        let mut head = Head::read(&mut r);
        let (start, end, width) = (r.position(), r.position(), r.length());
        let failed = r.failed;
        // The number of a piece of a polygon, and one byte.
        r.skip(r.left().min(3));
        let forbids = tail(&mut r, &mut head, 5);
        (!failed).then_some(Track { head, start, end, width, forbids })
    }
}

impl FillRect {
    pub fn read(r: &mut Reader) -> Option<FillRect> {
        let mut r = r.part();
        let mut head = Head::read(&mut r);
        let (a, b, angle) = (r.position(), r.position(), r.f64());
        let failed = r.failed;
        let forbids = tail(&mut r, &mut head, 5);
        (!failed).then_some(FillRect { head, a, b, angle, forbids })
    }
}

impl Via {
    pub fn read(r: &mut Reader) -> Option<Via> {
        let mut r = r.part();
        let all = r.left();
        let head = Head::read(&mut r);
        let (position, diameter, hole) = (r.position(), r.length(), r.length());
        let (start_layer, end_layer) = (r.u8() as u32, r.u8() as u32);
        let mut via = Via {
            head,
            position,
            diameter,
            hole,
            start_layer,
            end_layer,
            mode: StackMode::Simple,
            diameters: Vec::new(),
            mask: None,
            mask_from_hole: false,
        };
        if r.failed {
            return None;
        }
        if all <= 74 {
            return Some(via);
        }
        // Thermal relief, which the zones know too.
        r.skip(1 + 4 + 1 + 1 + 4 + 4 + 4 + 4);
        let front = r.length();
        r.skip(8);
        let manual = r.u8() & 0x02 != 0;
        via.mask_from_hole = r.u8() & 0x01 != 0;
        r.skip(6);
        via.mode = StackMode::from(r.u8());
        via.diameters = (0..32).map(|_| r.length()).collect();
        let mut back = front;
        if all >= 246 {
            r.skip(38);
            let same = r.u8() & 0x01 != 0;
            let own = r.length();
            if !same {
                back = own;
            }
        }
        via.mask = manual.then_some((front, back));
        (!r.failed).then_some(via)
    }
}

impl Pad {
    pub fn read(r: &mut Reader) -> Option<Pad> {
        let name = r.part().short_text();
        r.part();
        r.part();
        r.part();
        let mut p = r.part();
        let mut s = r.part();
        let r = &mut p;
        let all = r.left();
        let head = Head::read(r);
        let position = r.position();
        let sizes = [r.size(), r.size(), r.size()];
        let hole = r.length();
        let shape = |v: u8| match v {
            2 => PadShape::Rect,
            3 => PadShape::Octagon,
            _ => PadShape::Round,
        };
        let shapes = [shape(r.u8()), shape(r.u8()), shape(r.u8())];
        let angle = r.f64();
        let plated = r.yes();
        r.skip(1);
        let mode = StackMode::from(r.u8());
        r.skip(23);
        let (paste, mask) = (r.length(), r.length());
        r.skip(7);
        let expansion = |mode: u8, own: Nm| match mode {
            0 => Expansion::None,
            2 => Expansion::Manual(own),
            _ => Expansion::Rule,
        };
        let (paste, mask) = (expansion(r.u8(), paste), expansion(r.u8(), mask));
        if r.failed {
            return None;
        }
        let (mut die_length, mut die_delay) = (0, 0.0);
        if all >= 202 {
            r.skip(3 + 8 + 4 + 40);
            die_length = r.length();
            r.skip(32);
            die_delay = r.f64();
        }

        let plain = |i: usize| PadLayer {
            shape: shapes[i],
            size: sizes[i],
            offset: Pt::default(),
            corner: None,
        };
        let mut layers = vec![plain(1); 32];
        layers[0] = plain(0);
        layers[31] = plain(2);
        let (mut hole_shape, mut slot, mut slot_angle) = (HoleShape::Round, 0, 0.0);
        if s.left() >= 596 {
            let widths: Vec<Nm> = (0..29).map(|_| s.length()).collect();
            let heights: Vec<Nm> = (0..29).map(|_| s.length()).collect();
            // Mid layer 1 is in the main part.
            for i in 0..29 {
                layers[i + 2].size = ecad_geom::pt(widths[i], heights[i]);
                layers[i + 2].shape = shape(s.u8());
            }
            s.skip(1);
            hole_shape = match s.u8() {
                1 => HoleShape::Square,
                2 => HoleShape::Slot,
                _ => HoleShape::Round,
            };
            slot = s.length();
            slot_angle = s.f64();
            let x: Vec<Nm> = (0..32).map(|_| s.length()).collect();
            let y: Vec<Nm> = (0..32).map(|_| s.length()).collect();
            s.skip(1);
            let rounded: Vec<bool> = (0..32).map(|_| s.u8() == 9).collect();
            for (i, l) in layers.iter_mut().enumerate() {
                l.offset = ecad_geom::pt(x[i], -y[i]);
                let radius = s.u8();
                l.corner = rounded[i].then_some(radius.min(100));
            }
            // Records of simple pads have nothing here for the inner layers.
            for l in &mut layers[2..31] {
                if l.size == Pt::default() {
                    l.size = sizes[1];
                    l.shape = shapes[1];
                }
            }
        }
        Some(Pad {
            head,
            name,
            position,
            angle,
            mode,
            layers,
            hole,
            hole_shape,
            slot,
            slot_angle,
            plated,
            paste,
            mask,
            die_length,
            die_delay,
        })
    }
}

impl Text {
    /// `table` has the texts with all their letters.
    pub fn read(r: &mut Reader, table: &dyn Fn(u32) -> Option<String>) -> Option<Text> {
        let mut p = r.part();
        let mut old = r.part();
        let r = &mut p;
        let all = r.left();
        let head = Head::read(r);
        let mut t = Text {
            head,
            text: String::new(),
            position: r.position(),
            height: r.length(),
            stroke_font: r.u16(),
            angle: r.f64(),
            mirrored: r.yes(),
            stroke_width: r.length(),
            is_comment: false,
            is_designator: false,
            kind: TextKind::Stroke,
            bold: false,
            italic: false,
            font: String::new(),
            inverted: false,
            border: 0,
            inverted_box: false,
            size: Pt::default(),
            justification: 3,
            in_frame: false,
            offset: 0,
            offset_border: false,
            barcode_margin: Pt::default(),
            barcode_inverted: false,
        };
        if r.failed {
            return None;
        }
        let mut index = None;
        if all >= 123 {
            (t.is_comment, t.is_designator) = (r.yes(), r.yes());
            r.skip(1);
            let mut kind = r.u8();
            (t.bold, t.italic) = (r.yes(), r.yes());
            t.font = r.wide_text(64);
            t.inverted = r.yes();
            t.border = r.length();
            index = Some(r.u32());
            r.skip(4);
            t.inverted_box = r.yes();
            t.size = r.size();
            t.justification = r.u8();
            t.offset = r.length();
            let left = r.left();
            let mut code39 = false;
            if left >= 93 {
                r.skip(8);
                t.barcode_margin = r.size();
                r.skip(4);
                code39 = r.u8() == 0;
                r.skip(1);
                t.barcode_inverted = r.yes();
                kind = r.u8();
                // The font of the text under the bars.
                r.skip(64 + 1);
                let v7 = r.u32();
                t.head.newer_layer(v7);
            }
            if left >= 103 {
                t.in_frame = r.yes();
                t.offset_border = r.yes();
                r.skip(8);
            } else {
                t.in_frame = t.size.x != 0 && t.size.y != 0;
            }
            // Without this mark the number before is not right.
            if left < 115 || !r.yes() || !(1..=9).contains(&t.justification) {
                t.justification = 3;
            }
            t.kind = match kind {
                1 => TextKind::TrueType,
                2 => TextKind::Barcode { code39 },
                _ => TextKind::Stroke,
            };
        }
        // Only these can be inverted.
        if t.kind != TextKind::TrueType {
            (t.inverted, t.inverted_box) = (false, false);
        }
        t.text = index.and_then(table).unwrap_or_else(|| old.short_text()).replace("\r\n", "\n");
        Some(t)
    }
}

impl Region {
    /// `exact` records give corners as numbers with a fraction and have no arcs.
    pub fn read(r: &mut Reader, exact: bool) -> Option<Region> {
        let mut r = r.part();
        let mut head = Head::read(&mut r);
        r.skip(1);
        let holes = r.u16();
        r.skip(2);
        let props = Props::parse(r.part().bytes_left());
        if r.failed || props.is_empty() {
            return None;
        }
        if let Some(l) = props.get("V7_LAYER").and_then(layer_number) {
            head.newer_layer(l);
        }
        let kind = match props.int("KIND").unwrap_or(0) {
            0 if props.yes("ISBOARDCUTOUT") => RegionKind::BoardCutout,
            0 => RegionKind::Copper,
            1 => RegionKind::PolygonCutout,
            2 => RegionKind::Dashed,
            4 => RegionKind::Cavity,
            _ => RegionKind::Unknown,
        };
        let count = r.u32() as usize + usize::from(!exact);
        let mut outline = Vec::new();
        for _ in 0..count {
            if r.is_empty() {
                break;
            }
            outline.push(if exact {
                Vertex { position: r.exact_position(), arc: None }
            } else {
                let round = r.yes();
                let (position, center) = (r.position(), r.position());
                let (radius, start, end) = (r.length(), r.f64(), r.f64());
                let arc = round.then_some(VertexArc { center, radius, start, end });
                Vertex { position, arc }
            });
        }
        let holes = (0..holes)
            .map(|_| {
                let n = r.u32() as usize;
                (0..n.min(r.left() / 16)).map(|_| r.exact_position()).collect()
            })
            .collect();
        let forbids =
            props.int("KEEPOUTRESTRICTIONS").map_or(Forbids::ALL, |v| Forbids(v as u8 & 0x1f));
        let sub_polygon =
            props.int("SUBPOLYINDEX").filter(|v| (0..0xffff).contains(v)).map(|v| v as usize);
        (!r.failed).then_some(Region {
            head,
            kind,
            shape_based: props.yes("ISSHAPEBASED"),
            forbids,
            sub_polygon,
            outline,
            holes,
            props,
        })
    }
}

impl Body {
    pub fn read(r: &mut Reader) -> Option<Body> {
        let mut r = r.part();
        let head = Head::read(&mut r);
        r.skip(5);
        let props = Props::parse(r.part().bytes_left());
        if r.failed || props.is_empty() {
            return None;
        }
        let mut outline = Vec::new();
        if r.left() >= 4 {
            let n = r.u32() as usize;
            if r.left() >= n.saturating_mul(16) {
                outline = (0..n).map(|_| r.exact_position()).collect();
            }
        }
        Some(Body { component: head.component, props, outline })
    }
}

/// The number of a layer from its name in properties.
pub fn layer_number(name: &str) -> Option<u32> {
    let name = name.trim().to_ascii_uppercase();
    let numbered = |prefix: &str, first: u32, count: u32| {
        let n: u32 = name.strip_prefix(prefix)?.parse().ok()?;
        (1..=count).contains(&n).then(|| first + n - 1)
    };
    Some(match name.as_str() {
        "TOP" => layer::TOP,
        "BOTTOM" => layer::BOTTOM,
        "TOPOVERLAY" => layer::TOP_OVERLAY,
        "BOTTOMOVERLAY" => layer::BOTTOM_OVERLAY,
        "TOPPASTE" => layer::TOP_PASTE,
        "BOTTOMPASTE" => layer::BOTTOM_PASTE,
        "TOPSOLDER" => layer::TOP_SOLDER,
        "BOTTOMSOLDER" => layer::BOTTOM_SOLDER,
        "DRILLGUIDE" => layer::DRILL_GUIDE,
        "KEEPOUT" => layer::KEEP_OUT,
        "DRILLDRAWING" => layer::DRILL_DRAWING,
        "MULTILAYER" => layer::MULTI,
        _ => {
            return numbered("MID", 2, 30)
                .or_else(|| numbered("PLANE", layer::PLANE_1, 16))
                .or_else(|| numbered("MECHANICAL", layer::MECHANICAL_1, 16))
                .or_else(|| numbered("MECHANICAL", MECHANICAL + 1, 1024));
        }
    })
}

/// Altium's numbers for layers.
pub mod layer {
    pub const TOP: u32 = 1;
    pub const BOTTOM: u32 = 32;
    pub const TOP_OVERLAY: u32 = 33;
    pub const BOTTOM_OVERLAY: u32 = 34;
    pub const TOP_PASTE: u32 = 35;
    pub const BOTTOM_PASTE: u32 = 36;
    pub const TOP_SOLDER: u32 = 37;
    pub const BOTTOM_SOLDER: u32 = 38;
    pub const PLANE_1: u32 = 39;
    pub const DRILL_GUIDE: u32 = 55;
    pub const KEEP_OUT: u32 = 56;
    pub const MECHANICAL_1: u32 = 57;
    pub const DRILL_DRAWING: u32 = 73;
    pub const MULTI: u32 = 74;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layers_have_names() {
        assert_eq!(layer_number("Mid30"), Some(31));
        assert_eq!(layer_number("PLANE2"), Some(40));
        assert_eq!(layer_number("MECHANICAL16"), Some(72));
        assert_eq!(layer_number("MECHANICAL17"), Some(MECHANICAL + 17));
        assert_eq!(layer_number("NOLAYER"), None);
    }

    #[test]
    fn short_records_are_refused() {
        for n in 0..60u32 {
            let mut data = n.to_le_bytes().to_vec();
            data.resize(4 + n as usize, 0);
            assert!(Via::read(&mut Reader::new(&data)).is_none() == (n < 31), "{n}");
            assert!(Region::read(&mut Reader::new(&data), true).is_none());
        }
    }
}
