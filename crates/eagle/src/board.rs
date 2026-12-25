//! Boards.

use crate::draw;
use crate::layers::{Layers, number};
use crate::package::{THIN, Table, place, variable, zones_of};
use crate::rules::DesignRules;
use crate::values::{net, placeholder, text};
use crate::xml::Node;
use ecad_geom::{Angle, Fill, Geometry, Nm, Pt, pt};
use ecad_import::board::*;
use ecad_import::{Level, NetClass, Report, Sides};
use std::collections::{BTreeMap, HashMap, HashSet};

/// A board, and what is needed to tie it to its schematic and to its rules.
pub struct Converted {
    pub board: Board,
    pub rules: DesignRules,
    pub classes: Vec<NetClass>,
    /// Distances between two classes: their numbers and the length.
    pub between: Vec<(usize, usize, Nm)>,
    /// Texts can name these.
    pub values: BTreeMap<String, String>,
    /// Names of the elements, for each footprint. Empty for holes. Schematics will need them.
    #[allow(dead_code)]
    pub elements: Vec<String>,
    pub report: Report,
}

struct Converter<'a> {
    table: Table<'a>,
    board: Board,
    sides: Sides,
    report: Report,
    /// The nets of pads, by the names of the element and of the pad.
    pads: HashMap<(&'a str, &'a str), Net>,
    classes: Vec<NetClass>,
    /// Class of a net, by the class's number in the file.
    class_numbers: Vec<(String, usize)>,
    values: BTreeMap<String, String>,
    elements: Vec<String>,
}

/// Reads a board. `drawing` is all that is in the file.
pub fn convert(drawing: &Node) -> Option<Converted> {
    let node = drawing.child("board")?;
    let mut report = Report::default();
    let rules = DesignRules::read(Some(node));
    let layers = Layers::read(drawing, &rules, &mut report);
    let mut board = Board {
        layers: layers.defs(&mut report),
        stackup: rules.stackup(&layers),
        mask_margin: rules.mask.fixed().unwrap_or(rules.mask.min),
        paste_margin: rules.paste.fixed().map_or(0, |v| -v),
        tented: (true, true),
        origin: Some(Pt::default()),
        nets: vec![String::new()],
        ..Board::default()
    };
    board.thickness = board.stackup.iter().map(|l| l.thickness).sum();
    if board.thickness == 0 {
        board.thickness = 1_600_000;
    }
    let sides = Sides::of(&board);
    let mut c = Converter {
        table: Table { layers: &layers, rules: &rules, library: false },
        board,
        sides,
        report,
        pads: HashMap::new(),
        classes: Vec::new(),
        class_numbers: Vec::new(),
        values: BTreeMap::new(),
        elements: Vec::new(),
    };
    for a in node.list("attributes", "attribute") {
        c.values.insert(a.str("name").to_uppercase(), text(a.str("value")));
    }
    let between = c.read_classes(node);
    c.read_signals(node);
    c.read_elements(node);
    c.read_plain(node);
    c.tell_leftovers(node);
    let Converter { board, report, classes, values, elements, .. } = c;
    Some(Converted { board, rules, classes, between, values, elements, report })
}

impl<'a> Converter<'a> {
    fn read_classes(&mut self, node: &Node) -> Vec<(usize, usize, Nm)> {
        let mut between = Vec::new();
        let mut wanted = Vec::new();
        for n in node.list("classes", "class") {
            let number = n.str("number").to_owned();
            let length = |k: &str| n.length(k).filter(|v| *v > 0);
            let at = self.classes.len();
            self.class_numbers.push((number, at));
            self.classes.push(NetClass {
                name: match n.str("name") {
                    "" => format!("Class {}", n.str("number")),
                    name => name.to_owned(),
                },
                track_width: length("width"),
                via_hole: length("drill"),
                ..NetClass::default()
            });
            for d in n.all("clearance") {
                if let Some(v) = d.length("value").filter(|v| *v > 0) {
                    wanted.push((at, d.str("class").to_owned(), v));
                }
            }
        }
        for (a, other, v) in wanted {
            if let Some((_, b)) = self.class_numbers.iter().find(|(n, _)| *n == other) {
                between.push((a, *b, v));
            }
        }
        between
    }

    fn read_signals(&mut self, node: &'a Node) {
        let mut airwires = HashSet::new();
        for s in node.list("signals", "signal") {
            let written = s.str("name");
            let name = net(written);
            // Names that only differ in a bar or in letters KiCad cannot tell apart stay two.
            let mut unique = if name.is_empty() { "N$".to_owned() } else { name };
            while self.board.nets.contains(&unique) {
                unique.push('_');
            }
            let id = self.board.net(&unique);
            let class = s.get("class").unwrap_or("0");
            if let Some((_, c)) = self.class_numbers.iter().find(|(n, _)| n == class) {
                self.classes[*c].nets.push(unique);
            }
            for n in &s.children {
                match n.name.as_str() {
                    "contactref" => {
                        self.pads.insert((n.str("element"), n.str("pad")), id);
                    }
                    "wire" if n.layer() == number::UNROUTED => {
                        airwires.insert(written);
                    }
                    "wire" => self.track(n, id),
                    "via" => self.via(n, id),
                    "polygon" => self.zone(n, id),
                    _ => {}
                }
            }
        }
        let mut open: Vec<&str> = airwires.into_iter().collect();
        open.sort_unstable();
        for name in open {
            let text = "Nets that are not completely routed, in the original too";
            self.report.item(Level::Info, text, name);
        }
    }

    fn track(&mut self, n: &Node, net: Net) {
        let Some(layer) = self.table.layers.get(n.layer()).filter(|l| l.is_copper()) else {
            return;
        };
        let (start, mid, end) = match draw::wire(n) {
            Geometry::Line(a, b) => (a, None, b),
            Geometry::Arc(a) => (a.start, Some(a.mid), a.end),
            _ => return,
        };
        let width = draw::width(n);
        if width == 0 || start == end {
            return;
        }
        self.board.tracks.push(Track {
            start,
            mid,
            end,
            width,
            layer,
            net,
            locked: false,
            mask_opening: None,
        });
    }

    fn via(&mut self, n: &Node, net: Net) {
        let Some(hole) = n.length("drill").filter(|d| *d > 0) else { return };
        let rules = self.table.rules;
        let given = n.length("diameter").unwrap_or(0);
        let size = |ring: usize| {
            let own = hole + 2 * rules.via_ring[ring].of(hole);
            if ring == 0 || rules.use_diameter & 16 != 0 { own.max(given) } else { own }
        };
        let extent = n.get("extent").unwrap_or("1-16");
        let mut ends = extent.split('-').filter_map(|e| self.table.layers.get(e.parse().ok()?));
        let (a, b) = (ends.next().unwrap_or(Layer::F_CU), ends.next().unwrap_or(Layer::B_CU));
        let depth = |l: Layer| l.copper_depth().unwrap_or(0);
        let (top, bottom) = if depth(a) <= depth(b) { (a, b) } else { (b, a) };
        let outer = |l: Layer| l == Layer::F_CU || l == Layer::B_CU;
        let mut sizes = Vec::new();
        if size(1) != size(0) {
            let all = LayerSet::copper_span(top, bottom);
            let inner = all.iter().filter(|l| !outer(*l) && self.table.copper().contains(*l));
            sizes.extend(inner.map(|l| (l, size(1))));
        }
        let open = n.yes("alwaysstop") == Some(true) || hole > rules.covered_vias;
        let tented = open.then_some(false);
        let shape = n.get("shape").unwrap_or("round");
        if shape != "round" {
            let text = "Vias with a shape of their own became round";
            self.report.item(Level::Changed, text, shape);
        }
        self.board.vias.push(Via {
            position: n.at(),
            hole,
            size: size(0),
            sizes,
            top,
            bottom,
            micro: false,
            net,
            locked: false,
            tented: (
                tented.filter(|_| top == Layer::F_CU),
                tented.filter(|_| bottom == Layer::B_CU),
            ),
            filled: false,
            capped: false,
            unconnected: Unconnected::Keep,
        });
    }

    fn zone(&mut self, n: &Node, net: Net) {
        if n.str("pour") == "cutout" {
            let zones = self.table.keepouts(n);
            self.board.zones.extend(zones);
            return;
        }
        let Some(layer) = self.table.layers.get(n.layer()).filter(|l| l.is_copper()) else {
            return;
        };
        let Some(outline) = draw::polygon(n) else { return };
        let width = draw::width(n).max(25_400);
        let rules = self.table.rules;
        let hatch = (n.str("pour") == "hatch").then(|| Hatch {
            line_width: width,
            gap: (n.length("spacing").unwrap_or(1_270_000) - width).max(100_000),
            angle: Angle::ZERO,
            smoothing: 0,
            smoothing_ratio: 0.1,
            min_hole_ratio: 0.3,
        });
        let rank = n.int("rank").unwrap_or(0).clamp(0, 6);
        let solid = n.yes("thermals") == Some(false);
        for outline in draw::grown(&outline, draw::width(n)) {
            self.board.zones.push(Zone {
                net,
                // 1 is the most important one there.
                priority: (6 - rank) as u32,
                clearance: n.length("isolate").unwrap_or(0),
                min_thickness: width,
                connect: if solid { Connect::Solid } else { Connect::Thermal },
                thermal_gap: rules.thermal_gap,
                spoke_width: (2 * width).min(500_000).max(width),
                hatch: hatch.clone(),
                islands: if n.yes("orphans") == Some(true) {
                    Islands::Keep
                } else {
                    Islands::Remove
                },
                ..Zone::new(vec![outline], LayerSet::of(&[layer]))
            });
        }
    }

    fn read_elements(&mut self, node: &'a Node) {
        // The library, its place on the web and the package.
        let mut packages: HashMap<(&str, &str, &str), Footprint> = HashMap::new();
        let mut names = HashSet::new();
        for library in node.list("libraries", "library") {
            for p in library.list("packages", "package") {
                let mut f = self.table.footprint(p, &mut self.report);
                f.library = library.str("name").to_owned();
                // Libraries can have several versions of a package.
                let own = f.name.clone();
                let mut i = 1;
                while !names.insert(f.name.to_lowercase()) {
                    i += 1;
                    f.name = format!("{own}_{i}");
                }
                if own != f.name && f.fields[1].text.text == own {
                    f.fields[1].text.text.clone_from(&f.name);
                }
                let key = (library.str("name"), library.str("urn"), p.str("name"));
                packages.insert(key, f);
            }
        }
        for e in node.list("elements", "element") {
            let (library, package) = (e.str("library"), e.str("package"));
            let exact = packages.get(&(library, e.str("library_urn"), package));
            let near = || packages.iter().find(|(k, _)| (k.0, k.2) == (library, package));
            let Some(template) = exact.or_else(|| near().map(|(_, f)| f)) else {
                let text = "Parts whose package is not in the file";
                self.report.item(Level::Lost, text, e.str("name"));
                continue;
            };
            let f = self.element(e, template);
            self.board.footprints.push(f);
            self.elements.push(e.str("name").to_owned());
        }
        self.board.templates = packages.into_values().collect();
    }

    fn element(&mut self, e: &Node, template: &Footprint) -> Footprint {
        let mut f = place(template, e.at(), e.rot(), &self.sides);
        let name = e.str("name");
        f.key = format!("element {name}");
        f.locked = e.yes("locked") == Some(true);
        f.not_fitted = e.yes("populate") == Some(false);
        f.fields[0].text.text = name.to_owned();
        f.fields[1].text.text = text(e.str("value"));
        // A smashed part shows only the texts that are written here.
        if e.yes("smashed") == Some(true) {
            f.fields.iter_mut().for_each(|f| f.text.visible = false);
            f.texts.retain(|t| !(t.text.starts_with("${") && t.text.ends_with('}')));
        }
        f.fields.iter_mut().for_each(|f| draw::set_upright(&mut f.text));
        for a in e.all("attribute") {
            self.attribute(a, &mut f);
        }
        for p in &mut f.pads {
            p.net = self.pads.get(&(name, p.number.as_str())).copied().unwrap_or(0);
        }
        for t in f.texts.iter().filter(|t| t.text.starts_with("${")) {
            let name = t.text.trim_start_matches("${").trim_end_matches('}');
            let own = f.fields.iter().any(|f| f.name.eq_ignore_ascii_case(name));
            let known = ["REFERENCE", "VALUE", "CURRENT_DATE", "PROJECTNAME", "LAYER"];
            if !own && !known.contains(&name) {
                self.values.entry(name.to_owned()).or_default();
            }
        }
        f
    }

    /// A value of an element, which can also be written on the board.
    fn attribute(&mut self, a: &Node, f: &mut Footprint) {
        let name = a.str("name");
        let upper = name.to_uppercase();
        let at = match upper.as_str() {
            "NAME" => 0,
            "VALUE" => 1,
            "" => return,
            _ => {
                let at = f.fields.iter().position(|f| f.name.eq_ignore_ascii_case(name));
                at.unwrap_or_else(|| {
                    let mut hidden = Text::hidden("", f.back);
                    hidden.angle = f.angle;
                    f.fields.push(Field { name: name.to_owned(), text: hidden });
                    f.fields.len() - 1
                })
            }
        };
        let field = &mut f.fields[at].text;
        if at > 1 {
            // Without a value it only says where the one of the board stands.
            let common = || self.values.get(&upper).cloned().unwrap_or_default();
            field.text = a.get("value").map_or_else(common, text);
        }
        let display = a.get("display").unwrap_or("value");
        if a.get("x").is_none() || display == "off" {
            return;
        }
        let Some(layer) = self.table.layers.get(a.layer()) else { return };
        let mut t = draw::placed_text(a, field.text.clone(), layer);
        draw::set_upright(&mut t);
        if display == "value" {
            t.position = (t.position - f.position).rotated(-f.angle);
            f.fields[at].text = t;
            return;
        }
        // The name is written too, which a field cannot do here.
        let variable = match at {
            0 => "REFERENCE".to_owned(),
            1 => "VALUE".to_owned(),
            _ => name.to_owned(),
        };
        t.text = match display {
            "name" => name.to_owned(),
            _ => format!("{name} = ${{{variable}}}"),
        };
        self.board.texts.push(Text { keep_upright: false, ..t });
        let text = "Names of values written next to parts became texts of the board";
        self.report.item(Level::Changed, text, format!("{} {name}", f.reference()));
    }

    fn read_plain(&mut self, node: &Node) {
        for n in node.all("plain").flat_map(|p| &p.children) {
            match n.name.as_str() {
                "wire" | "circle" | "rectangle" | "polygon" => self.draw(n),
                "text" => self.text(n),
                "hole" => {
                    let Some(pad) = self.table.hole(n, Pt::default()) else { continue };
                    let size = pad.hole.map_or(0, |h| h.size.x);
                    let name = format!("Hole_{}mm", ecad_geom::format_mm(size));
                    let at = n.at();
                    let field = |name: &str, text: &str| Field {
                        name: name.to_owned(),
                        text: Text::hidden(text, false),
                    };
                    self.board.footprints.push(Footprint {
                        key: format!("hole {} {}", at.x, at.y),
                        position: at,
                        fields: vec![field("Reference", ""), field("Value", &name)],
                        name,
                        pads: vec![pad],
                        board_only: true,
                        not_in_bom: true,
                        not_in_positions: true,
                        ..Footprint::default()
                    });
                    self.elements.push(String::new());
                }
                "dimension" => self.dimension(n),
                "frame" => {
                    let layer = self.table.layers.get(n.layer()).unwrap_or(Layer::DWGS);
                    let border = draw::border(n);
                    for (a, b) in border.lines {
                        self.board.drawings.push(Drawing::line(Geometry::Line(a, b), THIN, layer));
                    }
                    for (text, at) in border.texts {
                        let size = pt(border.size, border.size);
                        let text = Text { size, ..Text::new(text, at, layer) };
                        self.board.texts.push(text);
                    }
                }
                _ => {}
            }
        }
    }

    fn draw(&mut self, n: &Node) {
        let zones = self.table.keepouts(n);
        if !zones.is_empty() {
            self.board.zones.extend(zones);
            return;
        }
        let layer = n.layer();
        // Areas where no part may stand.
        let side = match layer {
            number::TOP_KEEPOUT => Some(Layer::F_CU),
            number::BOTTOM_KEEPOUT => Some(Layer::B_CU),
            _ => None,
        };
        if let Some(side) = side {
            if n.name == "wire" {
                let layer = if side == Layer::F_CU { Layer::F_FAB } else { Layer::B_FAB };
                self.board.drawings.extend(draw::drawing(n, layer, THIN));
                return;
            }
            let forbids = Keepout {
                tracks: false,
                vias: false,
                pads: false,
                copper: false,
                footprints: true,
            };
            self.board.zones.extend(zones_of(n, (LayerSet::of(&[side]), forbids)));
            return;
        }
        let target = match layer {
            number::MILLING => Some(Layer::EDGE),
            _ => self.table.layers.get(layer),
        };
        let Some(target) = target else { return };
        let Some(mut d) = draw::drawing(n, target, THIN) else { return };
        if target == Layer::EDGE {
            d.fill = Fill::None;
            d.width = if d.width > 0 { d.width } else { THIN };
        }
        self.board.drawings.push(d);
    }

    fn text(&mut self, n: &Node) {
        let Some(layer) = self.table.layers.get(n.layer()) else { return };
        // Letters would cut the board.
        let layer = if layer == Layer::EDGE { Layer::DWGS } else { layer };
        if let Some(name) = placeholder(&n.text) {
            let ours = variable(&name);
            if ours == format!("${{{name}}}") {
                self.values.entry(name).or_default();
            }
        }
        let content = draw::content(n, variable);
        if content.trim().is_empty() {
            return;
        }
        let mut t = draw::placed_text(n, content, layer);
        draw::set_upright(&mut t);
        self.board.texts.push(Text { keep_upright: false, ..t });
    }

    fn dimension(&mut self, n: &Node) {
        let Some(layer) = self.table.layers.get(n.layer()) else { return };
        let layer = if layer == Layer::EDGE { Layer::DWGS } else { layer };
        let (a, b, c) = (n.place("x1", "y1"), n.place("x2", "y2"), n.place("x3", "y3"));
        let size = n.length("textsize").unwrap_or(1_778_000).max(100_000);
        let ratio = n.number("textratio").unwrap_or(8.0).clamp(1.0, 31.0);
        let pen = (size as f64 * ratio / 100.0).round() as Nm;
        let inch = matches!(n.str("unit"), "inch" | "mil");
        let format = DimensionFormat {
            prefix: String::new(),
            suffix: String::new(),
            units: match n.str("unit") {
                "inch" => Units::Inch,
                "mil" => Units::Mils,
                "mic" => Units::Um,
                _ => Units::Mm,
            },
            units_style: if n.yes("visible") == Some(true) {
                UnitsStyle::Bare
            } else {
                UnitsStyle::None
            },
            precision: n.int("precision").unwrap_or(if inch { 3 } else { 2 }).clamp(0, 5) as usize,
            instead: None,
            trim_zeroes: false,
        };
        let along = |a: Pt, b: Pt, c: Pt| {
            // How far the line is from the points, to the left of the way from a to b.
            let (d, v) = (b - a, c - a);
            let length = a.distance(b).max(1.0);
            ((d.x as f64 * v.y as f64 - d.y as f64 * v.x as f64) / length).round() as Nm
        };
        let kind = match n.get("dtype").unwrap_or("parallel") {
            "horizontal" => DimensionKind::Orthogonal { height: c.y - a.y, vertical: false },
            "vertical" => DimensionKind::Orthogonal { height: c.x - a.x, vertical: true },
            "parallel" | "diameter" => DimensionKind::Aligned { height: along(a, b, c) },
            "radius" => DimensionKind::Radial { leader: (c.distance(b).round() as Nm).max(1) },
            "leader" => DimensionKind::Leader { frame: TextFrame::None },
            other => {
                let text = "Dimensions of kinds that KiCad does not have";
                self.report.item(Level::Lost, text, other);
                return;
            }
        };
        let leader = matches!(kind, DimensionKind::Leader { .. });
        let mut text = Text::new(if leader { " " } else { "" }, c, layer);
        text.size = pt(size - pen, size - pen);
        text.thickness = Some(pen);
        self.board.dimensions.push(Dimension {
            kind,
            start: a,
            end: b,
            layer,
            text,
            text_place: TextPlace::Outside,
            text_aligned: true,
            format,
            line_width: n.length("width").filter(|w| *w > 0).unwrap_or(THIN),
            arrow_length: 1_270_000,
            inward: false,
            extension_offset: n.length("extoffset").unwrap_or(0),
            extension_height: 580_000,
            locked: false,
        });
    }

    fn tell_leftovers(&mut self, node: &Node) {
        let libraries = || node.list("libraries", "library");
        if libraries().any(|l| l.list("packages3d", "package3d").next().is_some()) {
            let text = "The 3D models are not in the file, only links to Autodesk's servers";
            self.report.add(Level::Lost, text);
        }
    }
}
