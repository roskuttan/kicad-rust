//! Packages as footprints.

use crate::draw;
use crate::layers::{Layers, number};
use crate::rules::DesignRules;
use crate::values::{Rot, description, placeholder};
use crate::xml::Node;
use ecad_geom::{Angle, Chain, Geometry, Nm, Pt, pt};
use ecad_import::board::*;
use ecad_import::{Level, Report, Sides, file_name};
use std::collections::{BTreeMap, HashSet};

/// What everything on a board is measured with.
pub struct Table<'a> {
    pub layers: &'a Layers,
    pub rules: &'a DesignRules,
    /// How many copper layers there are is not known.
    pub library: bool,
}

/// Lines without a width of their own.
pub const THIN: Nm = 100_000;

/// Variables of Eagle in texts, by KiCad's names.
pub fn variable(name: &str) -> String {
    let ours = match name {
        "NAME" | "PART" => "REFERENCE",
        "MODULE" => "SHEETNAME",
        "DRAWING_NAME" => "PROJECTNAME",
        "LAST_DATE_TIME" | "PLOT_DATE_TIME" => "CURRENT_DATE",
        "SHEETNR" | "SHEETNR_TOTAL" => "#",
        "SHEETS" | "SHEETS_TOTAL" => "##",
        "SHEET" | "SHEET_TOTAL" => return "${#}/${##}".to_owned(),
        "SHEET_HEADLINE" => "SHEETNAME",
        "GATE" => "UNIT",
        "ASSEMBLY_VARIANT" => "VARIANT",
        other => other,
    };
    format!("${{{ours}}}")
}

impl Table<'_> {
    /// Copper that forbids or allows other things around a drawing. `None` if the layer is not
    /// one of those.
    fn keepout(&self, layer: u32) -> Option<(LayerSet, Keepout)> {
        let none =
            Keepout { tracks: false, vias: false, pads: false, copper: false, footprints: false };
        let copper = Keepout { tracks: true, vias: true, copper: true, ..none };
        Some(match layer {
            number::TOP_RESTRICT => (LayerSet::of(&[Layer::F_CU]), copper),
            number::BOTTOM_RESTRICT => (LayerSet::of(&[Layer::B_CU]), copper),
            number::VIA_RESTRICT => (self.copper(), Keepout { vias: true, ..none }),
            _ => return None,
        })
    }

    pub fn copper(&self) -> LayerSet {
        if self.library { LayerSet::ALL_COPPER } else { self.layers.copper_set() }
    }

    /// Areas that forbid something, if the drawing is one.
    pub fn keepouts(&self, n: &Node) -> Vec<Zone> {
        let cutout = n.name == "polygon" && n.str("pour") == "cutout";
        let found = match self.keepout(n.layer()) {
            Some(found) => found,
            None if cutout => {
                let Some(layer) = self.layers.get(n.layer()).filter(|l| l.is_copper()) else {
                    return Vec::new();
                };
                let none = Keepout {
                    tracks: false,
                    vias: false,
                    pads: false,
                    copper: true,
                    footprints: false,
                };
                (LayerSet::of(&[layer]), none)
            }
            None => return Vec::new(),
        };
        zones_of(n, found)
    }

    fn pad_shape(&self, n: &Node, side: usize) -> i64 {
        let own = match n.str("shape") {
            "square" => 0,
            "octagon" => 2,
            "long" => return 3,
            "offset" => return 4,
            _ => 1,
        };
        let first = self.rules.shapes[2];
        if n.yes("first") == Some(true) && first >= 0 {
            return first;
        }
        let rule = self.rules.shapes[side];
        if rule >= 0 { rule } else { own }
    }

    /// The copper of a pad with this diameter on the front or the back.
    fn pad_copper(&self, shape: i64, size: Nm) -> Copper {
        let plain = |shape| Copper { shape, size: pt(size, size), offset: Pt::default() };
        let long = |by: f64| (size as f64 * (1.0 + by.max(0.0))).round() as Nm;
        match shape {
            0 => plain(PadShape::Rect),
            2 => plain(PadShape::Chamfered {
                radius: 0.0,
                chamfer: 1.0 - std::f64::consts::FRAC_1_SQRT_2,
                corners: Corners {
                    top_left: true,
                    top_right: true,
                    bottom_left: true,
                    bottom_right: true,
                },
            }),
            3 => {
                let size = pt(long(self.rules.elongation), size);
                Copper { shape: PadShape::Oval, size, offset: Pt::default() }
            }
            4 => {
                let wide = long(self.rules.offset_elongation);
                let offset = pt((wide - size) / 2, 0);
                Copper { shape: PadShape::Oval, size: pt(wide, size), offset }
            }
            _ => plain(PadShape::Circle),
        }
    }

    fn pad(&self, n: &Node) -> Option<Pad> {
        let hole = n.length("drill").filter(|d| *d > 0)?;
        let given = n.length("diameter").unwrap_or(0);
        let size = |side: usize| {
            let own = hole + 2 * self.rules.pad_ring[side].of(hole);
            // Rings inside only follow the pad's own size if the rules say so.
            if side != 1 || self.rules.use_diameter & 2 != 0 { own.max(given) } else { own }
        };
        let front = self.pad_copper(self.pad_shape(n, 0), size(0));
        let back = self.pad_copper(self.pad_shape(n, 1), size(2));
        // Pads inside are always round.
        let inner = self.pad_copper(1, size(1));
        let copper = if front == back && (self.library || self.layers.copper.len() < 3) {
            Stack::Same(front.clone())
        } else {
            Stack::FrontInnerBack { front: front.clone(), inner, back }
        };
        let mut layers = self.copper();
        if n.yes("stop") != Some(false) {
            layers.insert(Layer::F_MASK);
            layers.insert(Layer::B_MASK);
        }
        Some(Pad {
            kind: PadKind::ThroughHole,
            hole: Some(Hole { size: pt(hole, hole), slot: false }),
            angle: Angle(n.rot().degrees),
            copper,
            mask_margin: self.mask_margin(front.size),
            connect: (n.yes("thermals") == Some(false)).then_some(Connect::Solid),
            ..Pad::smd(pad_name(n), n.at(), Pt::default(), layers)
        })
    }

    /// `None` if it is what the whole board has.
    fn mask_margin(&self, size: Pt) -> Option<Nm> {
        match self.rules.mask.fixed() {
            Some(_) => None,
            None => Some(self.rules.mask.of(size.x.min(size.y))),
        }
    }

    fn smd(&self, n: &Node) -> Option<Pad> {
        let size = pt(n.length("dx")?.abs(), n.length("dy")?.abs());
        let layer = self.layers.get(n.layer()).filter(|l| l.is_copper())?;
        if size.x == 0 || size.y == 0 {
            return None;
        }
        let short = size.x.min(size.y);
        let (mask, paste) = if layer == Layer::B_CU {
            (Layer::B_MASK, Layer::B_PASTE)
        } else {
            (Layer::F_MASK, Layer::F_PASTE)
        };
        let mut layers = LayerSet::of(&[layer]);
        if n.yes("stop") != Some(false) {
            layers.insert(mask);
        }
        if n.yes("cream") != Some(false) {
            layers.insert(paste);
        }
        let rule = self.rules.roundness.of(short) as f64 / short as f64;
        let own = n.number("roundness").unwrap_or(0.0) / 100.0;
        // The part of half the shorter side.
        let round = own.max(rule).clamp(0.0, 1.0);
        let shape = match round {
            0.0 => PadShape::Rect,
            1.0 if size.x == size.y => PadShape::Circle,
            1.0 => PadShape::Oval,
            r => PadShape::RoundRect { radius: r / 2.0 },
        };
        let paste = self.rules.paste;
        Some(Pad {
            angle: Angle(n.rot().degrees),
            copper: Stack::Same(Copper { shape, size, offset: Pt::default() }),
            mask_margin: self.mask_margin(size),
            paste_margin: (paste.fixed().is_none()).then(|| -paste.of(short)),
            connect: (n.yes("thermals") == Some(false)).then_some(Connect::Solid),
            ..Pad::smd(pad_name(n), n.at(), size, layers)
        })
    }

    /// A hole without copper.
    pub fn hole(&self, n: &Node, at: Pt) -> Option<Pad> {
        let hole = n.length("drill").filter(|d| *d > 0)?;
        let mut layers = self.copper();
        layers.insert(Layer::F_MASK);
        layers.insert(Layer::B_MASK);
        let circle =
            Copper { shape: PadShape::Circle, size: pt(hole, hole), offset: Pt::default() };
        Some(Pad {
            kind: PadKind::Mechanical,
            hole: Some(Hole { size: pt(hole, hole), slot: false }),
            mask_margin: self.mask_margin(circle.size),
            copper: Stack::Same(circle),
            ..Pad::smd("", at, Pt::default(), layers)
        })
    }

    /// A package as it lies in its library.
    pub fn footprint(&self, n: &Node, report: &mut Report) -> Footprint {
        let name = n.str("name");
        let mut f = Footprint {
            key: name.to_owned(),
            name: file_name(name),
            description: n.child("description").map(|d| description(&d.text)).unwrap_or_default(),
            ..Footprint::default()
        };
        let mut fields = [None, None];
        for c in &n.children {
            match c.name.as_str() {
                "pad" => f.pads.extend(self.pad(c)),
                "smd" => f.pads.extend(self.smd(c)),
                "hole" => f.pads.extend(self.hole(c, c.at())),
                "text" => self.text(c, &mut f, &mut fields),
                "wire" | "circle" | "rectangle" | "polygon" => self.draw(c, &mut f, report),
                "frame" => {
                    if let Some(layer) = self.layers.get(c.layer()) {
                        let border = draw::border(c);
                        let line = |(a, b)| Drawing::line(Geometry::Line(a, b), THIN, layer);
                        f.drawings.extend(border.lines.into_iter().map(line));
                    }
                }
                "dimension" => {
                    let text = "Dimensions inside packages";
                    report.item(Level::Lost, text, name);
                }
                _ => {}
            }
        }
        f.join_copper();
        let [reference, value] = fields;
        let hidden = |text: &str| Text::hidden(text, false);
        let field = |name: &str, text| Field { name: name.to_owned(), text };
        f.fields = vec![
            field("Reference", reference.unwrap_or_else(|| hidden("REF**"))),
            field("Value", value.unwrap_or_else(|| hidden(&f.name))),
        ];
        let through = f.pads.iter().filter(|p| p.kind == PadKind::ThroughHole).count();
        f.mounting = match (through, f.pads.iter().any(|p| p.kind == PadKind::Smd)) {
            (0, true) => Mounting::Smd,
            (0, false) => Mounting::Other,
            _ => Mounting::ThroughHole,
        };
        f
    }

    fn text(&self, n: &Node, f: &mut Footprint, fields: &mut [Option<Text>; 2]) {
        let Some(layer) = self.layers.get(n.layer()) else { return };
        // Letters would cut the board.
        let layer = if layer == Layer::EDGE { Layer::DWGS } else { layer };
        let own = match placeholder(&n.text).as_deref() {
            Some("NAME") => Some((&mut fields[0], "REF**")),
            Some("VALUE") => Some((&mut fields[1], f.name.as_str())),
            _ => None,
        };
        if let Some((field @ None, text)) = own {
            *field = Some(draw::placed_text(n, text.to_owned(), layer));
            return;
        }
        let content = draw::content(n, variable);
        if !content.trim().is_empty() {
            let mut text = draw::placed_text(n, content, layer);
            draw::center(&mut text);
            f.texts.push(text);
        }
    }

    fn draw(&self, n: &Node, f: &mut Footprint, report: &mut Report) {
        let zones = self.keepouts(n);
        if !zones.is_empty() {
            f.zones.extend(zones);
            return;
        }
        let layer = n.layer();
        if layer == number::MILLING {
            match draw::drawing(n, Layer::EDGE, THIN) {
                Some(d) if d.fill != ecad_geom::Fill::None => {}
                Some(d) => f.drawings.push(d),
                None => {}
            }
            return;
        }
        let Some(target) = self.layers.get(layer) else {
            if !(number::TOP_RESTRICT..=number::VIA_RESTRICT).contains(&layer) {
                return;
            }
            let text = "Lines on restrict layers, which enclose nothing";
            report.item(Level::Lost, text, f.name.as_str());
            return;
        };
        let Some(mut d) = draw::drawing(n, target, THIN) else { return };
        if target == Layer::EDGE {
            d.fill = ecad_geom::Fill::None;
            d.width = if d.width > 0 { d.width } else { THIN };
        }
        f.drawings.push(d);
    }
}

fn pad_name(n: &Node) -> String {
    n.str("name").trim().to_owned()
}

/// The areas a drawing covers, as zones that forbid something.
pub fn zones_of(n: &Node, (layers, keepout): (LayerSet, Keepout)) -> Vec<Zone> {
    let outlines: Vec<Vec<Chain>> = match n.name.as_str() {
        "polygon" => match draw::polygon(n) {
            Some(chain) => {
                draw::grown(&chain, draw::width(n)).into_iter().map(|c| vec![c]).collect()
            }
            None => Vec::new(),
        },
        _ => {
            let area = draw::area(n).unwrap_or_default();
            let ring = |r: &Vec<Pt>| Chain::from_points(r.clone());
            area.polygons.iter().map(|p| p.rings().map(ring).collect()).collect()
        }
    };
    let zone = |outline| Zone { keepout: Some(keepout), ..Zone::new(outline, layers) };
    outlines.into_iter().map(zone).collect()
}

/// Puts a footprint of a library on the board.
pub fn place(library: &Footprint, at: Pt, rot: Rot, sides: &Sides) -> Footprint {
    let mut f = library.clone();
    f.position = at;
    f.angle = Angle(rot.degrees).normalized();
    if rot.mirror {
        f.flip(sides);
        f.angle = Angle(180.0 - rot.degrees).normalized();
    }
    let turn = f.angle;
    for t in f.fields.iter_mut().map(|f| &mut f.text).chain(&mut f.texts) {
        t.angle = (t.angle + turn).normalized();
    }
    f
}

/// The footprints of a design. No two have the same name.
#[derive(Default)]
pub struct Packages {
    /// By the library, its place on the web and the package.
    all: BTreeMap<(String, String, String), Footprint>,
    names: HashSet<String>,
}

impl Packages {
    /// Adds the packages in the libraries of a board or a schematic that are not there yet.
    pub fn add(&mut self, node: &Node, table: &Table, report: &mut Report) {
        for library in node.list("libraries", "library") {
            self.add_library(library, table, report);
        }
    }

    pub fn add_library(&mut self, library: &Node, table: &Table, report: &mut Report) {
        for p in library.list("packages", "package") {
            let key = [library.str("name"), library.str("urn"), p.str("name")];
            let key = key.map(str::to_owned).into();
            if self.all.contains_key(&key) {
                continue;
            }
            let mut f = table.footprint(p, report);
            f.library = library.str("name").to_owned();
            // Libraries can have several versions of a package.
            let own = f.name.clone();
            let mut i = 1;
            while !self.names.insert(f.name.to_lowercase()) {
                i += 1;
                f.name = format!("{own}_{i}");
            }
            if own != f.name && f.fields[1].text.text == own {
                f.fields[1].text.text.clone_from(&f.name);
            }
            self.all.insert(key, f);
        }
    }

    pub fn find(&self, library: &str, urn: &str, package: &str) -> Option<&Footprint> {
        let exact = self.all.get(&(library.to_owned(), urn.to_owned(), package.to_owned()));
        let same = |k: &&(String, String, String)| k.0 == library && k.2 == package;
        exact.or_else(|| self.all.get(self.all.keys().find(same)?))
    }

    pub fn footprints(&self) -> impl Iterator<Item = &Footprint> {
        self.all.values()
    }
}
