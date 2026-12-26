//! The properties of items that conditions can ask for, such as `A.Width`.

use crate::context::Context;
use crate::item::Item;
use crate::local::{Facts, ZoneConnection};
use crate::pattern::same_ignoring_case;
use crate::value::Value;
use ecad_board::{
    Barcode, Dimension, DimensionKind, Fill, Footprint, Geometry, HAlign, Keepout, Layer, LineStyle, NetId, Pad,
    PadKind, PadShape, PadStack, Pour, Shape, Target, Text, Track, VAlign, Via, ViaKind, Zone,
};
use ecad_geom::{Pt, pt};
use std::borrow::Cow;

macro_rules! properties {
    ($($name:ident $text:literal,)*) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum Property {
            $($name,)*
            /// One that KiCad knows and this crate does not yet.
            Unsupported(&'static str),
        }

        const NAMES: &[(&str, Property)] = &[$(($text, Property::$name),)*];
    };
}

properties! {
    Parent "Parent",
    PositionX "Position X",
    PositionY "Position Y",
    Layer "Layer",
    Locked "Locked",
    Net "Net",
    NetClass "Net Class",
    StartX "Start X",
    StartY "Start Y",
    EndX "End X",
    EndY "End Y",
    Width "Width",
    Height "Height",
    Soldermask "Soldermask",
    MaskMargin "Soldermask Margin Override",
    PasteMargin "Solderpaste Margin Override",
    PasteRatio "Solderpaste Margin Ratio Override",
    ClearanceOverride "Clearance Override",
    ZoneConnection "Zone Connection Style",
    ThermalSpoke "Thermal Relief Spoke Width",
    ThermalGap "Thermal Relief Gap",
    Diameter "Diameter",
    Hole "Hole",
    LayerTop "Layer Top",
    LayerBottom "Layer Bottom",
    ViaType "Via Type",
    FrontTenting "Front Tenting",
    BackTenting "Back Tenting",
    Orientation "Orientation",
    PadType "Pad Type",
    PadShape "Pad Shape",
    PadNumber "Pad Number",
    PinName "Pin Name",
    PinType "Pin Type",
    SizeX "Size X",
    SizeY "Size Y",
    CornerRatio "Corner Radius Ratio",
    CornerRadius "Corner Radius Size",
    HoleShape "Hole Shape",
    HoleSizeX "Hole Size X",
    HoleSizeY "Hole Size Y",
    Fabrication "Fabrication Property",
    DieLength "Pad To Die Length",
    Priority "Priority",
    Name "Name",
    KeepoutTracks "Keep Out Tracks",
    KeepoutVias "Keep Out Vias",
    KeepoutPads "Keep Out Pads",
    KeepoutFills "Keep Out Zone Fills",
    KeepoutFootprints "Keep Out Footprints",
    Clearance "Clearance",
    MinimumWidth "Minimum Width",
    PadConnections "Pad Connections",
    Reference "Reference",
    Value "Value",
    Datasheet "Datasheet",
    Description "Description",
    LibraryLink "Library Link",
    LibraryDescription "Library Description",
    Keywords "Keywords",
    ComponentClass "Component Class",
    FootprintType "Footprint Type",
    NotInSchematic "Not in Schematic",
    NotInPositions "Exclude From Position Files",
    NotInBom "Exclude From Bill of Materials",
    NotInSimulation "Exclude From Simulation",
    NotPopulated "Do not Populate",
    NoCourtyard "Exempt From Courtyard Requirement",
    CenterX "Center X",
    CenterY "Center Y",
    Radius "Radius",
    LineWidth "Line Width",
    LineStyle "Line Style",
    Fill "Fill",
    ShapeKind "Shape",
    Angle "Angle",
    Text "Text",
    Italic "Italic",
    Bold "Bold",
    Mirrored "Mirrored",
    Visible "Visible",
    HAlign "Horizontal Justification",
    VAlign "Vertical Justification",
    Knockout "Knockout",
    KeepUpright "Keep Upright",
}

/// The rest of KiCad's list. Rules that use them are read, but never hold for them.
const UNSUPPORTED: &[&str] = &[
    "Affects Cursor Snap", "Affects Placement", "Affects Routing", "Allow Teardrops To Span Two Tracks",
    "Arc End Angle", "Arc Start Angle", "Arrow Direction", "Arrow Length", "Associated Layer",
    "Auto Thickness", "Automatically Update Net", "Back Covering", "Back Plugging",
    "Back Post-machining", "Back Post-machining Angle", "Back Post-machining Depth",
    "Back Post-machining Size", "Backdrill Mode", "Backdrills", "Barcode Type", "Best Length Ratio",
    "Best Width Ratio", "Border", "Border Color", "Border Style", "Border Width",
    "Bottom Backdrill Must-Cut", "Bottom Backdrill Size", "Bottom Counterbore Depth",
    "Bottom Countersink Angle", "Bottom Post-machining", "Bottom Post-machining Size", "Capped",
    "Capping", "Castellated", "Cell Separators", "Color", "Column Separators", "Column Width",
    "Copper Layers", "Copper-filled", "Corner Radius", "Corner Radius %", "Crossbar Height",
    "Curved Teardrops", "Decimal Places", "Drill", "Driving", "Ellipse Rotation", "Enable",
    "Enable Teardrops", "End Layer", "End Length", "End Shape", "End Stroke Width", "End Width", "Error Correction", "Extension Line Offset",
    "Extension Line Overshoot", "Extent X", "Extent Y", "External Border", "Fill Color", "Fill Mode", "Filling",
    "Font", "Font Name", "Font Size", "Front Covering", "Front Plugging", "Front Post-machining",
    "Front Post-machining Angle", "Front Post-machining Depth", "Front Post-machining Size",
    "Grid Type", "Guarded Net", "Guide Cross", "Hatch Gap", "Hatch Minimum Hole Ratio",
    "Hatch Orientation", "Hatch Width", "Header Border", "Hole Span", "Hyperlink", "Initial Side",
    "Keep Aligned with Dimension", "Layout", "Leader Length", "Line Color", "Line Thickness", "Major Radius",
    "Margin Bottom", "Margin Left", "Margin Right", "Margin Top", "Margin X", "Margin Y",
    "Max Amplitude", "Max Length", "Max Width", "Max Width Ratio", "Min Amplitude", "Min Spacing",
    "Minimum Island Area", "Minor Radius", "Mode", "Non-plated Holes", "Number Box", "Offset X",
    "Offset Y", "Opacity", "Outline Slots", "Override Custom Rules", "Override Text",
    "Pad To Die Delay", "Phi Extent", "Phi Spacing", "Pitch", "Plated Holes", "Precision",
    "Prefer Zone Connections", "Prefix", "Radius Extent", "Radius Spacing", "Remove Islands",
    "Rounded", "Row Height", "Row Separators", "Scale", "Scale X", "Scale Y", "Seed",
    "Separators Color", "Separators Style", "Separators Width", "Show Text", "Show Totals",
    "Simulation Electrical Type", "Single-sided", "Size", "Slots", "Smoothing Amount",
    "Smoothing Effort", "Source Name", "Source Type", "Spacing X", "Spacing Y", "Start Layer", "Start Length", "Start Shape", "Start Stroke Width", "Start Width",
    "Style", "Suffix", "Suppress Trailing Zeroes", "Symbol Size", "Target Delay", "Target Length",
    "Target Skew", "Target Skew Delay", "Text Frame", "Text Position", "Text Size",
    "Thermal Relief Spoke Angle", "Thermal Spoke Template", "Thickness", "Thieving Element Size",
    "Thieving Gap", "Thieving Line Width", "Thieving Orientation", "Thieving Pattern",
    "Thieving Stagger", "Tick Interval", "Top Backdrill Must-Cut", "Top Backdrill Size",
    "Top Counterbore Depth", "Top Countersink Angle", "Top Post-machining",
    "Top Post-machining Size", "Transform Offset X", "Transform Offset Y", "Tuning Mode", "Units",
    "Units Format", "Update Order", "Use Netclass Values", "Value Mode", "Via Diameter", "Via Hole",
    "Vias",
];


impl Property {
    /// Finds a property by its name, with spaces written as underscores.
    pub fn from_name(name: &str) -> Option<Property> {
        let name = name.replace('_', " ");
        let name = match () {
            _ if same_ignoring_case(&name, "Origin X") => "Start X",
            _ if same_ignoring_case(&name, "Origin Y") => "Start Y",
            _ => &name,
        };
        let known = NAMES.iter().find(|(n, _)| same_ignoring_case(n, name)).map(|(_, p)| *p);
        known.or_else(|| {
            let found = UNSUPPORTED.iter().find(|n| same_ignoring_case(n, name));
            found.map(|n| Property::Unsupported(n))
        })
    }

    /// An item's value. Parts of a footprint answer with their footprint's if they have no such
    /// property themselves.
    pub(crate) fn of<'a>(self, item: Item<'a>, cx: &Context<'_, 'a>) -> Value<'a> {
        let own = self.own(item, cx);
        let footprint = || self.of_footprint(item.footprint()?, cx);
        own.or_else(footprint).unwrap_or(Value::Undefined)
    }

    /// `None` if items of this kind never have the property, which is not the same as when only
    /// this one does not.
    fn own<'a>(self, item: Item<'a>, cx: &Context<'_, 'a>) -> Option<Value<'a>> {
        if let Item::Footprint(f) = item {
            return self.of_footprint(f, cx);
        }
        if let Some(net) = item.net_field() {
            let net = net.unwrap_or(NetId::NONE);
            let is_conductor = match item {
                Item::Zone(_, z) => {
                    let is_thieving = matches!(z.pour, Pour::Thieving(_));
                    z.keepout.is_none() && z.layers.iter().any(Layer::is_copper) && !is_thieving
                }
                Item::Pad(_, p) => p.kind != PadKind::Mechanical,
                _ => true,
            };
            let has_net = match item {
                Item::Shape(_, s) => s.layers.iter().any(Layer::is_copper),
                _ => is_conductor,
            };
            match self {
                // Files no longer number their nets. KiCad counts them in the same way.
                Property::Net if has_net => return Some(Value::Number(f64::from(net.0))),
                Property::NetClass if is_conductor => {
                    return Some(Value::Text((&cx.known.nets.class(net).name).into()));
                }
                Property::Net | Property::NetClass => return Some(Value::Undefined),
                _ => {}
            }
        }
        match (self, item) {
            (_, Item::Board | Item::Footprint(_)) => None,
            (Property::Parent, _) => Some(match item.footprint() {
                Some(f) => text(f.reference()),
                None => text(&cx.known.board_id),
            }),
            (_, Item::Pad(_, p)) => self.of_pad(p, cx),
            (_, Item::Track(t)) => self.of_track(t),
            (_, Item::Via(v)) => self.of_via(v),
            (_, Item::Zone(_, z)) => self.of_zone(z, cx),
            (_, Item::Shape(_, s)) => self.of_shape(s, item, cx),
            (_, Item::Text(f, t)) => self.of_text(t, f.is_some(), item, cx),
            (_, Item::TextBox(_, t)) => match self {
                Property::PositionX => Some(Value::size(t.corners[0].x)),
                Property::PositionY => Some(Value::size(t.corners[0].y)),
                Property::KeepUpright => None,
                _ => self.of_text(&t.text, false, item, cx),
            },
            (_, Item::Dimension(f, d)) => self.of_dimension(d, f.is_some(), item, cx),
            (_, Item::Barcode(_, b)) => self.of_barcode(b),
            (_, Item::Target(t)) => self.of_target(t, cx),
            (Property::PositionX | Property::StartX, Item::Table(_, t)) => {
                Some(Value::size(t.cells.first().map_or(0, |c| c.content.corners[0].x)))
            }
            (Property::PositionY | Property::StartY, Item::Table(_, t)) => {
                Some(Value::size(t.cells.first().map_or(0, |c| c.content.corners[0].y)))
            }
            (Property::Layer, Item::Other(_, "grid_item", _)) => Some(Value::Undefined),
            (Property::Layer, _) => Some(Value::Layer(item.main_layer(cx.board))),
            (Property::Locked, _) => {
                let node = Facts::of(cx.board, item.node()?);
                Some(Value::flag(node.flag("locked")))
            }
            _ => None,
        }
    }

    fn of_track<'a>(self, t: &Track) -> Option<Value<'a>> {
        let outer = |v| Some(if t.layer.is_outer_copper() { v } else { Value::Undefined });
        match self {
            Property::Width => Some(Value::size(t.width)),
            Property::StartX => Some(Value::size(t.start.x)),
            Property::StartY => Some(Value::size(t.start.y)),
            Property::EndX => Some(Value::size(t.end.x)),
            Property::EndY => Some(Value::size(t.end.y)),
            Property::Layer => Some(Value::Layer(Some(t.layer))),
            Property::Locked => Some(Value::flag(t.locked)),
            Property::Soldermask => outer(Value::flag(t.mask_opening)),
            Property::MaskMargin => outer(Value::or_null(t.mask_margin.map(f64::from))),
            _ => None,
        }
    }

    fn of_via<'a>(self, v: &Via) -> Option<Value<'a>> {
        let tenting = |own: Option<bool>| {
            Value::name(match own {
                None => "From board stackup",
                Some(true) => "Tented",
                Some(false) => "Not tented",
            })
        };
        Some(match self {
            Property::PositionX => Value::size(v.position.x),
            Property::PositionY => Value::size(v.position.y),
            Property::Locked => Value::flag(v.locked),
            Property::Diameter => Value::size(v.size_on(Layer::F_CU)),
            Property::Hole => Value::size(v.drill),
            Property::LayerTop => Value::Layer(Some(v.top)),
            Property::LayerBottom => Value::Layer(Some(v.bottom)),
            Property::ViaType => Value::name(match v.kind {
                ViaKind::Through => "Through",
                ViaKind::Blind => "Blind",
                ViaKind::Buried => "Buried",
                ViaKind::Micro => "Micro",
            }),
            Property::FrontTenting => tenting(v.tented.0),
            Property::BackTenting => tenting(v.tented.1),
            Property::Layer => Value::Undefined,
            _ => return None,
        })
    }

    fn of_pad<'a>(self, p: &'a Pad, cx: &Context<'_, 'a>) -> Option<Value<'a>> {
        let front = p.stack.on(Layer::F_CU);
        let plain = matches!(p.stack, PadStack::Same(_));
        let if_plain = |v| if plain { v } else { Value::Undefined };
        let ratio = match front.shape {
            PadShape::RoundRect { radius_ratio } | PadShape::ChamferedRect { radius_ratio, .. } => Some(radius_ratio),
            _ => None,
        };
        let short_side = f64::from(front.size.x.min(front.size.y));
        let facts = Facts::of(cx.board, p.node);
        let joint = || cx.known.locals.joint(p, None);
        let connected = p.kind != PadKind::Mechanical;
        let word = |head| facts.text(head).map_or(text(""), Value::Text);
        Some(match self {
            Property::PositionX => Value::size(p.position.x),
            Property::PositionY => Value::size(p.position.y),
            // The footprint's.
            Property::Layer | Property::Locked => return None,
            Property::Orientation => Value::Number(p.angle.normalized().0),
            Property::PadType => Value::name(match p.kind {
                PadKind::ThroughHole => "Through-hole",
                PadKind::Smd => "SMD",
                PadKind::Connector => "Edge connector",
                PadKind::Mechanical => "NPTH, mechanical",
                PadKind::NonComponent => "Non-component",
            }),
            Property::PadShape => if_plain(Value::name(match front.shape {
                PadShape::Circle => "Circle",
                PadShape::Rect => "Rectangle",
                PadShape::Oval => "Oval",
                PadShape::Trapezoid { .. } => "Trapezoid",
                PadShape::RoundRect { .. } => "Rounded rectangle",
                PadShape::ChamferedRect { .. } => "Chamfered rectangle",
                PadShape::Custom { .. } => "Custom",
            })),
            Property::SizeX => if_plain(Value::size(front.size.x)),
            Property::SizeY if matches!(front.shape, PadShape::Circle) => Value::Undefined,
            Property::SizeY => if_plain(Value::size(front.size.y)),
            Property::CornerRatio => ratio.map_or(Value::Undefined, Value::Number),
            Property::CornerRadius => ratio.map_or(Value::Undefined, |r| {
                Value::size(ecad_geom::round(r * short_side))
            }),
            Property::PadNumber if connected => text(&p.number),
            Property::PadNumber => Value::Undefined,
            Property::PinName => word("pinfunction"),
            Property::PinType => Value::PinType(facts.text("pintype").unwrap_or_default()),
            Property::HoleShape => Value::name(match p.drill {
                Some(d) if d.slot => "Oblong",
                Some(_) => "Round",
                None => "Undefined",
            }),
            Property::HoleSizeX => Value::size(p.drill.map_or(0, |d| d.size.x)),
            Property::HoleSizeY => match p.drill {
                Some(d) if !d.slot => Value::Undefined,
                d => Value::size(d.map_or(0, |d| d.size.y)),
            },
            Property::Fabrication => Value::name(match facts.text("property").as_deref() {
                Some("pad_prop_bga") => "BGA pad",
                Some("pad_prop_fiducial_glob") => "Fiducial, global to board",
                Some("pad_prop_fiducial_loc") => "Fiducial, local to footprint",
                Some("pad_prop_testpoint") => "Test point pad",
                Some("pad_prop_heatsink") => "Heatsink pad",
                Some("pad_prop_castellated") => "Castellated pad",
                Some("pad_prop_mechanical") => "Mechanical pad",
                Some("pad_prop_pressfit") => "Press-fit pad",
                _ => "None",
            }),
            Property::DieLength if connected => Value::size(facts.size("die_length").unwrap_or(0)),
            Property::DieLength => Value::Undefined,
            Property::ClearanceOverride => Value::or_null(p.clearance.map(f64::from)),
            Property::MaskMargin => Value::or_null(p.margins.mask.map(f64::from)),
            Property::PasteMargin => Value::or_null(p.margins.paste.map(f64::from)),
            Property::PasteRatio => Value::or_null(p.margins.paste_ratio),
            Property::ZoneConnection => Value::name(ZoneConnection::name(joint().connection)),
            Property::ThermalSpoke => Value::size(joint().spoke.unwrap_or(0)),
            Property::ThermalGap => Value::or_null(joint().gap.map(f64::from)),
            _ => return None,
        })
    }

    fn of_zone<'a>(self, z: &'a Zone, cx: &Context<'_, 'a>) -> Option<Value<'a>> {
        let local = cx.known.locals.zone(z.node);
        let first = z.outline.first().and_then(|o| o.points().first()).copied().unwrap_or_default();
        let is_copper = z.keepout.is_none() && z.layers.iter().any(Layer::is_copper);
        let is_thieving = matches!(z.pour, Pour::Thieving(_));
        let filled = |v| if is_copper { v } else { Value::Undefined };
        let poured = |v| if is_copper && !is_thieving { v } else { Value::Undefined };
        let keepout = |f: fn(Keepout) -> bool| z.keepout.map_or(Value::Undefined, |k| Value::flag(f(k)));
        Some(match self {
            Property::PositionX => Value::size(first.x),
            Property::PositionY => Value::size(first.y),
            Property::Locked => Value::flag(Facts::of(cx.board, z.node).flag("locked")),
            Property::Layer if is_thieving => Value::Layer(z.layers.iter().next()),
            Property::Layer => Value::Undefined,
            Property::Name => text(&z.name),
            Property::Priority => filled(Value::Number(f64::from(z.priority))),
            Property::Clearance => filled(Value::size(z.clearance)),
            Property::MinimumWidth => filled(Value::size(z.min_thickness)),
            Property::PadConnections => poured(Value::name(ZoneConnection::name(Some(local.connection)))),
            Property::ThermalGap => poured(Value::size(local.gap)),
            Property::ThermalSpoke => poured(Value::size(local.spoke)),
            Property::KeepoutTracks => keepout(|k| k.tracks),
            Property::KeepoutVias => keepout(|k| k.vias),
            Property::KeepoutPads => keepout(|k| k.pads),
            Property::KeepoutFills => keepout(|k| k.copper),
            Property::KeepoutFootprints => keepout(|k| k.footprints),
            _ => return None,
        })
    }

    fn of_footprint<'a>(self, f: &'a Footprint, cx: &Context<'_, 'a>) -> Option<Value<'a>> {
        let facts = Facts::of(cx.board, f.node);
        let word = |head| facts.text(head).map_or(text(""), Value::Text);
        let has = |name| Value::flag(f.has_attribute(name));
        let local = cx.known.locals.footprint(f);
        Some(match self {
            Property::Parent => text(&cx.known.board_id),
            Property::PositionX => Value::size(f.transform.translate.x),
            Property::PositionY => Value::size(f.transform.translate.y),
            Property::Layer => Value::Layer(Some(f.side)),
            Property::Locked => Value::flag(f.locked),
            Property::Orientation => Value::Number(f.transform.rotate.0),
            Property::Reference => text(f.reference()),
            Property::Value => text(f.value()),
            Property::Datasheet => text(f.field("Datasheet").unwrap_or_default()),
            Property::Description => match f.field("Description") {
                Some(d) => text(d),
                None => facts.property("ki_description").map_or(text(""), Value::Text),
            },
            Property::Height => Value::size(facts.size("height").unwrap_or(0)),
            Property::LibraryLink => text(&f.lib_id),
            Property::LibraryDescription => word("descr"),
            Property::Keywords => word("tags"),
            Property::ComponentClass => Value::Text(cx.known.classes_of(f).join(",").into()),
            Property::FootprintType => Value::name(match () {
                _ if f.has_attribute("smd") => "SMD",
                _ if f.has_attribute("through_hole") => "Through hole",
                // Files of KiCad 5 did not name it.
                _ if f.attributes.is_empty() && cx.board.version < 20200826 => "Through hole",
                _ => "Unspecified",
            }),
            Property::NotInSchematic => has("board_only"),
            // KiCad 5 called parts virtual that neither list should have.
            Property::NotInPositions if f.has_attribute("virtual") => Value::flag(true),
            Property::NotInPositions => has("exclude_from_pos_files"),
            Property::NotInBom if f.has_attribute("virtual") => Value::flag(true),
            Property::NotInBom => has("exclude_from_bom"),
            Property::NotInSimulation => has("exclude_from_sim"),
            Property::NotPopulated => has("dnp"),
            Property::NoCourtyard => has("allow_missing_courtyard"),
            Property::ClearanceOverride => {
                Value::or_null(local.and_then(|l| l.clearance).map(f64::from))
            }
            Property::PasteMargin => Value::or_null(f.margins.paste.map(f64::from)),
            Property::PasteRatio => Value::or_null(f.margins.paste_ratio),
            Property::ZoneConnection => {
                Value::name(ZoneConnection::name(local.and_then(|l| l.connection)))
            }
            _ => return None,
        })
    }

    fn of_shape<'a>(self, s: &Shape, item: Item<'a>, cx: &Context<'_, 'a>) -> Option<Value<'a>> {
        let ends = match &s.geometry {
            Geometry::Line(a, b) | Geometry::Bezier([a, _, _, b]) => Some((*a, *b)),
            Geometry::Rect { a, b, .. } => Some((pt(a.x.min(b.x), a.y.min(b.y)), pt(a.x.max(b.x), a.y.max(b.y)))),
            Geometry::Arc(a) if a.circle().is_some_and(|c| c.sweep < 0.0) => Some((a.end, a.start)),
            Geometry::Arc(a) => Some((a.start, a.end)),
            Geometry::Polygon(_) | Geometry::Circle { .. } | Geometry::Ellipse { .. } => None,
        };
        let at = match &s.geometry {
            Geometry::Polygon(p) => p.points().first().copied(),
            Geometry::Ellipse { center, .. } => Some(*center),
            _ => None,
        };
        let circle = match &s.geometry {
            Geometry::Circle { center, radius } => Some((*center, *radius)),
            _ => None,
        };
        let outer = s.layers.iter().any(Layer::is_outer_copper);
        let size = |v: Option<i32>| v.map_or(Value::Undefined, Value::size);
        let rect = ends.filter(|_| matches!(s.geometry, Geometry::Rect { .. }));
        Some(match self {
            Property::PositionX => size(at.map(|p| p.x)),
            Property::PositionY => size(at.map(|p| p.y)),
            Property::StartX => size(ends.map(|e| e.0.x)),
            Property::StartY => size(ends.map(|e| e.0.y)),
            Property::EndX => size(ends.map(|e| e.1.x)),
            Property::EndY => size(ends.map(|e| e.1.y)),
            Property::CenterX => size(circle.map(|c| c.0.x)),
            Property::CenterY => size(circle.map(|c| c.0.y)),
            Property::Radius => size(circle.map(|c| c.1)),
            Property::Width => size(rect.map(|(a, b)| b.x - a.x)),
            Property::Height => size(rect.map(|(a, b)| b.y - a.y)),
            Property::LineWidth => Value::size(s.width.max(0)),
            Property::LineStyle => Value::name(style_name(s.style)),
            Property::Angle => match &s.geometry {
                Geometry::Arc(a) if a.start == a.end => Value::Number(360.0),
                Geometry::Arc(a) => a.circle().map_or(Value::Undefined, |c| {
                    let (start, end) = ends.unwrap_or_default();
                    let center = c.center.round();
                    let at = |p: Pt| f64::from(p.y - center.y).atan2(f64::from(p.x - center.x)).to_degrees();
                    let sweep = at(end) - at(start);
                    Value::Number(if sweep <= 0.0 { sweep + 360.0 } else { sweep })
                }),
                _ => Value::Undefined,
            },
            Property::ShapeKind => Value::name(match &s.geometry {
                Geometry::Line(..) => "Segment",
                Geometry::Rect { .. } => "Rectangle",
                Geometry::Arc(_) => "Arc",
                Geometry::Circle { .. } => "Circle",
                Geometry::Polygon(_) => "Polygon",
                Geometry::Bezier(_) => "Bezier",
                Geometry::Ellipse { arc: None, .. } => "Ellipse",
                Geometry::Ellipse { .. } => "Elliptical Arc",
            }),
            Property::Fill if matches!(
                s.geometry,
                Geometry::Line(..) | Geometry::Arc(_) | Geometry::Bezier(_) | Geometry::Ellipse { arc: Some(_), .. }
            ) => Value::Undefined,
            Property::Fill => Value::name(match s.fill {
                Fill::None => "None",
                Fill::Solid => "Solid",
                Fill::Hatch => "Hatch",
                Fill::ReverseHatch => "Reverse Hatch",
                Fill::CrossHatch => "Cross-hatch",
            }),
            Property::Layer => Value::Layer(item.main_layer(cx.board)),
            Property::Locked => Value::flag(s.locked),
            Property::Soldermask if outer => {
                Value::flag(s.layers.iter().any(|l| l == Layer::F_MASK || l == Layer::B_MASK))
            }
            Property::MaskMargin if outer => Value::or_null(s.mask_margin.map(f64::from)),
            Property::Soldermask | Property::MaskMargin => Value::Undefined,
            _ => return None,
        })
    }

    fn of_text<'a>(self, t: &'a Text, in_footprint: bool, item: Item<'a>, cx: &Context<'_, 'a>) -> Option<Value<'a>> {
        Some(match self {
            Property::PositionX => Value::size(t.position.x),
            Property::PositionY => Value::size(t.position.y),
            Property::Layer => Value::Layer(Some(t.layer)),
            Property::Locked => Value::flag(Facts::of(cx.board, item.node()?).flag("locked")),
            Property::Orientation => Value::Number(t.angle.normalized().0),
            Property::Text => text(&t.text),
            Property::Width => Value::size(t.size.x),
            Property::Height => Value::size(t.size.y),
            Property::Italic => Value::flag(t.italic),
            Property::Bold => Value::flag(t.bold),
            Property::Mirrored => Value::flag(t.mirror),
            // Hidden texts of footprints are fields without a name.
            Property::Visible if t.field.is_some() || in_footprint && !t.visible => Value::flag(t.visible),
            Property::Visible => Value::Undefined,
            Property::HAlign => Value::name(match t.h_align {
                HAlign::Left => "Left",
                HAlign::Center => "Center",
                HAlign::Right => "Right",
            }),
            Property::VAlign => Value::name(match t.v_align {
                VAlign::Top => "Top",
                VAlign::Center => "Center",
                VAlign::Bottom => "Bottom",
            }),
            Property::Knockout => Value::flag(t.knockout),
            Property::KeepUpright if in_footprint => Value::flag(t.keep_upright),
            Property::KeepUpright => Value::Undefined,
            Property::Name => match (&t.field, item) {
                (Some(name), _) => text(name),
                (None, Item::Text(Some(f), _)) if !t.visible => {
                    let is_extra = |x: &&Text| match x.field.as_deref() {
                        Some("Reference" | "Value" | "Datasheet" | "Description" | "Footprint") => false,
                        Some(_) => true,
                        None => !x.visible,
                    };
                    let before = f.texts.iter().take_while(|x| x.node != t.node).filter(is_extra).count();
                    Value::Text(format!("Field{}", 4 + before).into())
                }
                _ => return None,
            },
            _ => return None,
        })
    }

    fn of_dimension<'a>(
        self, d: &'a Dimension, in_footprint: bool, item: Item<'a>, cx: &Context<'_, 'a>,
    ) -> Option<Value<'a>> {
        let is_leader = matches!(d.kind, DimensionKind::Leader { .. });
        Some(match self {
            Property::PositionX => Value::size(d.start.x),
            Property::PositionY => Value::size(d.start.y),
            Property::Locked => Value::flag(d.locked),
            Property::Text if is_leader => text(d.format.instead.as_deref().unwrap_or_default()),
            Property::Text | Property::VAlign | Property::Knockout | Property::Visible => Value::Undefined,
            Property::KeepUpright if !in_footprint => Value::flag(d.text.keep_upright),
            _ => return self.of_text(&d.text, in_footprint, item, cx),
        })
    }

    fn of_barcode<'a>(self, b: &'a Barcode) -> Option<Value<'a>> {
        Some(match self {
            Property::PositionX => Value::size(b.position.x),
            Property::PositionY => Value::size(b.position.y),
            Property::Layer => Value::Layer(Some(b.layer)),
            Property::Locked => Value::flag(b.locked),
            Property::Orientation => Value::Number(b.angle.0),
            Property::Text => text(&b.text.text),
            Property::Width => Value::size(b.size.x),
            Property::Height => Value::size(b.size.y),
            Property::Knockout => Value::flag(b.knockout),
            _ => return None,
        })
    }

    fn of_target<'a>(self, t: &Target, cx: &Context<'_, 'a>) -> Option<Value<'a>> {
        Some(match self {
            Property::PositionX => Value::size(t.position.x),
            Property::PositionY => Value::size(t.position.y),
            Property::Layer => Value::Layer(Some(t.layer)),
            Property::Locked => Value::flag(Facts::of(cx.board, t.node).flag("locked")),
            Property::Width => Value::size(t.width),
            _ => return None,
        })
    }
}


fn text(s: &str) -> Value<'_> {
    Value::Text(Cow::Borrowed(s))
}

fn style_name(style: LineStyle) -> &'static str {
    match style {
        LineStyle::Solid => "Solid",
        LineStyle::Dash => "Dashed",
        LineStyle::Dot => "Dotted",
        LineStyle::DashDot => "Dash-Dot",
        LineStyle::DashDotDot => "Dash-Dot-Dot",
    }
}
