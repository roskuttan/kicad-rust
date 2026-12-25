use super::text::Text as Out;
use crate::board::*;
use crate::motion::{Sides, map_chain};
use ecad_geom::{Angle, Chain, Fill, Geometry, HAlign, LineStyle, Pt, VAlign, pt};
use ecad_sexpr::{Doc, id_from};
use std::collections::HashMap;

/// The format of KiCad 10, which newer ones read too.
const VERSION: &str = "20260206";

/// Layers every board has.
const USUAL: [Layer; 18] = [
    Layer::F_ADHES,
    Layer::B_ADHES,
    Layer::F_PASTE,
    Layer::B_PASTE,
    Layer::F_SILK,
    Layer::B_SILK,
    Layer::F_MASK,
    Layer::B_MASK,
    Layer::DWGS,
    Layer::CMTS,
    Layer::ECO1,
    Layer::ECO2,
    Layer::EDGE,
    Layer::MARGIN,
    Layer::F_COURTYARD,
    Layer::B_COURTYARD,
    Layer::F_FAB,
    Layer::B_FAB,
];

/// Pages KiCad knows, in millimetres.
const PAGES: [(&str, i32, i32); 5] =
    [("A4", 297, 210), ("A3", 420, 297), ("A2", 594, 420), ("A1", 841, 594), ("A0", 1189, 841)];

struct Writer<'a> {
    out: Out,
    board: &'a Board,
    /// What goes before the names of 3D models.
    models: String,
    /// Files of the library have neither nets nor ids.
    library: bool,
    /// The angle of the footprint that is being written.
    turned: Angle,
    /// Counts the items without a key of their own, for their ids.
    count: usize,
    key: String,
    /// What is in each of the board's groups.
    members: Vec<Vec<String>>,
}

fn models_folder() -> String {
    format!("${{KIPRJMOD}}/{}/", super::MODELS)
}

pub fn write(board: &Board) -> String {
    let mut w = Writer {
        out: Out::default(),
        board,
        models: models_folder(),
        library: false,
        turned: Angle::ZERO,
        count: 0,
        key: "board".to_owned(),
        members: vec![Vec::new(); board.groups.len()],
    };
    w.board();
    w.out.finish()
}

/// Every footprint once, as library, name and file, in the order of the libraries.
pub fn library(board: &Board) -> Vec<(String, String, String)> {
    let mut seen: HashMap<(&str, &str), ()> = HashMap::new();
    let (mut all, sides) = (Vec::new(), Sides::of(board));
    for f in board.templates.iter().chain(&board.footprints) {
        if !f.name.is_empty() && seen.insert((&f.library, &f.name), ()).is_none() {
            let content = footprint_file(board, &f.for_library(&sides), &models_folder());
            all.push((f.library.clone(), f.name.clone(), content));
        }
    }
    all.sort();
    all
}

/// The footprints of a library by their names. Their models have no folder.
pub fn library_docs(board: &Board) -> Vec<(String, Doc)> {
    let sides = Sides::of(board);
    let doc = |f: &Footprint| {
        let text = footprint_file(board, &f.for_library(&sides), "");
        (f.name.clone(), Doc::parse(text).expect("what is written here can be read"))
    };
    board.footprints.iter().map(doc).collect()
}

fn footprint_file(board: &Board, f: &Footprint, models: &str) -> String {
    let mut w = Writer {
        out: Out::default(),
        board,
        models: models.to_owned(),
        library: true,
        turned: Angle::ZERO,
        count: 0,
        key: f.name.clone(),
        members: Vec::new(),
    };
    w.footprint(f);
    w.out.finish()
}

fn rounded(size: Pt) -> (String, bool) {
    let (w, h) = (size.x.max(size.y), size.x.min(size.y));
    let fits = |p: &&(&str, i32, i32)| w <= p.1 * 1_000_000 && h <= p.2 * 1_000_000;
    match PAGES.iter().find(fits) {
        Some(p) => (p.0.to_owned(), size.y > size.x),
        None => (String::new(), false),
    }
}

impl Writer<'_> {
    fn id(&mut self) -> String {
        self.count += 1;
        let id = id_from(&format!("{} {}", self.key, self.count));
        if !self.library {
            self.out.str_of("uuid", &id);
        }
        id
    }

    /// The id of something that can be in one of the board's groups.
    fn id_in(&mut self, group: Option<usize>) {
        let id = self.id();
        if let Some(all) = group.and_then(|g| self.members.get_mut(g)) {
            all.push(id);
        }
    }

    fn board(&mut self) {
        let b = self.board;
        self.out.open("kicad_pcb").word_of("version", VERSION).str_of("generator", "ecad");
        self.out.str_of("generator_version", env!("CARGO_PKG_VERSION"));
        self.out
            .open("general")
            .mm_of("thickness", b.thickness)
            .yes("legacy_teardrops", b.zones.iter().any(|z| z.teardrop))
            .close();
        self.page();
        self.layers();
        self.setup();
        b.footprints.iter().for_each(|f| self.footprint(f));
        self.key = "board".to_owned();
        self.turned = Angle::ZERO;
        self.count = 0;
        b.drawings.iter().for_each(|d| self.drawing(d, "gr"));
        b.texts.iter().for_each(|t| self.text(t, "gr"));
        b.barcodes.iter().for_each(|t| self.barcode(t, Angle::ZERO));
        b.dimensions.iter().for_each(|d| self.dimension(d));
        b.tracks.iter().for_each(|t| self.track(t));
        b.vias.iter().for_each(|v| self.via(v));
        b.zones.iter().for_each(|z| self.zone(z, None));
        let members = std::mem::take(&mut self.members);
        for (name, members) in b.groups.iter().zip(&members).filter(|(_, all)| all.len() > 1) {
            self.out.open("group").str(name);
            self.id();
            self.out.open("members");
            members.iter().for_each(|id| _ = self.out.str(id));
            self.out.close().close();
        }
        self.out.yes("embedded_fonts", false).close();
    }

    fn page(&mut self) {
        let size = self.board.page.unwrap_or(pt(297_000_000, 210_000_000));
        let (name, portrait) = rounded(size);
        self.out.open("paper");
        if name.is_empty() {
            self.out.str("User").pt(size);
        } else {
            self.out.str(&name);
            if portrait {
                self.out.word("portrait");
            }
        }
        self.out.close();
        super::title_block(&mut self.out, &self.board.title);
    }

    fn layers(&mut self) {
        self.out.open("layers");
        let defs = &self.board.layers;
        let copper = defs.iter().filter(|l| l.layer.is_copper());
        let known = |l: &Layer| defs.iter().find(|d| d.layer == *l).cloned();
        let usual = USUAL
            .iter()
            .map(|l| known(l).unwrap_or(LayerDef { layer: *l, name: None, kind: LayerKind::User }));
        let users = defs.iter().filter(|l| !l.layer.is_copper() && !USUAL.contains(&l.layer));
        for l in copper.cloned().chain(usual).chain(users.cloned()) {
            self.out.open(&l.layer.index().to_string()).str(&l.layer.name());
            self.out.word(match l.kind {
                LayerKind::Signal => "signal",
                LayerKind::Power => "power",
                LayerKind::Jumper => "jumper",
                LayerKind::User => "user",
                LayerKind::Front => "front",
                LayerKind::Back => "back",
            });
            if let Some(name) = l.name.filter(|n| *n != l.layer.name()) {
                self.out.str(&name);
            }
            self.out.close();
        }
        self.out.close();
    }

    fn setup(&mut self) {
        let b = self.board;
        self.out.open("setup");
        if !b.stackup.is_empty() {
            self.stackup();
        }
        self.out.mm_of("pad_to_mask_clearance", b.mask_margin);
        if b.paste_margin != 0 {
            self.out.mm_of("pad_to_paste_clearance", b.paste_margin);
        }
        self.out.yes("allow_soldermask_bridges_in_footprints", false);
        self.out.open("tenting").yes("front", b.tented.0).yes("back", b.tented.1).close();
        if let Some(o) = b.origin {
            self.out.pt_of("aux_axis_origin", o).pt_of("grid_origin", o);
        }
        self.out.close();
    }

    fn stackup(&mut self) {
        self.out.open("stackup");
        let mut dielectrics = 0;
        for l in &self.board.stackup {
            let (name, kind) = match l.kind {
                StackKind::Copper(l) => (l.name(), "copper".to_owned()),
                StackKind::Core | StackKind::Prepreg => {
                    dielectrics += 1;
                    let kind = if l.kind == StackKind::Core { "core" } else { "prepreg" };
                    (format!("dielectric {dielectrics}"), kind.to_owned())
                }
                StackKind::Outer(l) => {
                    let side = if l.is_back() { "Bottom" } else { "Top" };
                    let what = match l {
                        Layer::F_SILK | Layer::B_SILK => "Silk Screen",
                        Layer::F_PASTE | Layer::B_PASTE => "Solder Paste",
                        _ => "Solder Mask",
                    };
                    (l.name(), format!("{side} {what}"))
                }
            };
            self.out.open("layer").str(&name).str_of("type", &kind);
            if !l.color.is_empty() {
                self.out.str_of("color", &l.color);
            }
            let paper = matches!(l.kind, StackKind::Outer(l) if matches!(l, Layer::F_SILK | Layer::B_SILK | Layer::F_PASTE | Layer::B_PASTE));
            if !paper {
                self.out.mm_of("thickness", l.thickness);
            }
            if !l.material.is_empty() {
                self.out.str_of("material", &l.material);
            }
            if let Some(e) = l.epsilon {
                self.out.number_of("epsilon_r", e);
            }
            if let Some(t) = l.loss {
                self.out.number_of("loss_tangent", t);
            }
            self.out.close();
        }
        self.out.str_of("copper_finish", "None").yes("dielectric_constraints", false).close();
    }

    fn footprint(&mut self, f: &Footprint) {
        self.key =
            if f.key.is_empty() { format!("{} {}", f.reference(), f.name) } else { f.key.clone() };
        self.count = 0;
        self.turned = f.angle;
        self.out.open("footprint");
        if self.library {
            self.out.str(&f.name).word_of("version", VERSION).str_of("generator", "ecad");
        } else if f.library.is_empty() {
            self.out.str(&f.name);
        } else {
            self.out.str(&format!("{}:{}", f.library, f.name));
        }
        if f.locked && !self.library {
            self.out.yes("locked", true);
        }
        self.out.str_of("layer", if f.back { "B.Cu" } else { "F.Cu" });
        if !self.library {
            let id = id_from(&self.key);
            self.out.str_of("uuid", &id).open("at").pt(f.position);
            if let Some(all) = f.group.and_then(|g| self.members.get_mut(g)) {
                all.push(id);
            }
            if f.angle.normalized() != Angle::ZERO {
                self.out.angle(f.angle);
            }
            self.out.close();
        }
        if !f.description.is_empty() {
            self.out.str_of("descr", &f.description);
        }
        for field in &f.fields {
            self.out.open("property").str(&field.name).str(&field.text.text);
            self.text_body(&field.text, true, true);
            self.out.close();
        }
        if !self.library {
            if !f.filters.is_empty() {
                self.out.open("property").str("ki_fp_filters").str(&f.filters.join(" ")).close();
            }
            if let Some(path) = &f.path {
                self.out.str_of("path", path);
            }
            for (name, text) in [("sheetname", &f.sheet_name), ("sheetfile", &f.sheet_file)] {
                if !text.is_empty() {
                    self.out.str_of(name, text);
                }
            }
        }
        if !f.classes.is_empty() && !self.library {
            self.out.open("component_classes");
            f.classes.iter().for_each(|c| _ = self.out.str_of("class", c));
            self.out.close();
        }
        let attributes: Vec<&str> = [
            (f.mounting == Mounting::Smd, "smd"),
            (f.mounting == Mounting::ThroughHole, "through_hole"),
            (f.board_only, "board_only"),
            (f.not_in_positions, "exclude_from_pos_files"),
            (f.not_in_bom, "exclude_from_bom"),
            (f.not_fitted, "dnp"),
            (f.mask_bridges, "allow_soldermask_bridges"),
        ]
        .into_iter()
        .filter_map(|(yes, word)| yes.then_some(word))
        .collect();
        if !attributes.is_empty() {
            self.out.word_of("attr", &attributes.join(" "));
        }
        if !f.net_ties.is_empty() {
            self.out.open("net_tie_pad_groups");
            f.net_ties.iter().for_each(|g| _ = self.out.str(g));
            self.out.close();
        }
        self.out.yes("duplicate_pad_numbers_are_jumpers", false);
        if !f.units.is_empty() && !self.library {
            self.out.open("units");
            for (name, pins) in &f.units {
                self.out.open("unit").str_of("name", name).open("pins");
                pins.iter().for_each(|p| _ = self.out.str(p));
                self.out.close().close();
            }
            self.out.close();
        }
        f.drawings.iter().for_each(|d| self.drawing(d, "fp"));
        f.texts.iter().for_each(|t| self.text(t, "fp"));
        f.barcodes.iter().for_each(|b| {
            // Files have these where they are on the board.
            self.barcode(&Barcode { position: f.global(b.position), ..b.clone() }, f.angle)
        });
        f.pads.iter().for_each(|p| self.pad(p, f.angle));
        f.zones.iter().for_each(|z| self.zone(z, Some(f)));
        self.out.yes("embedded_fonts", false);
        for m in &f.models {
            self.out.open("model").str(&format!("{}{}", self.models, m.file));
            if m.opacity < 1.0 {
                self.out.number_of("opacity", m.opacity);
            }
            for (name, v) in [("offset", m.offset), ("scale", m.scale), ("rotate", m.rotate)] {
                self.out
                    .open(name)
                    .open("xyz")
                    .number(v[0])
                    .number(v[1])
                    .number(v[2])
                    .close()
                    .close();
            }
            self.out.close();
        }
        self.out.close();
    }

    fn net(&mut self, net: Net) {
        if net != 0 && !self.library {
            self.out.str_of("net", &self.board.nets[net]);
        }
    }

    fn layer_list(&mut self, layers: LayerSet) {
        let mut rest = layers;
        let copper = self.board.copper_set();
        let mut names: Vec<String> = Vec::new();
        let on_board: LayerSet = layers.iter().filter(|l| copper.contains(*l)).collect();
        if on_board.len() > 1 && on_board == copper {
            names.push("*.Cu".to_owned());
            rest = rest.iter().filter(|l| !l.is_copper()).collect();
        }
        for (front, back, all) in [
            (Layer::F_PASTE, Layer::B_PASTE, "*.Paste"),
            (Layer::F_MASK, Layer::B_MASK, "*.Mask"),
            (Layer::F_SILK, Layer::B_SILK, "*.SilkS"),
        ] {
            if rest.contains(front) && rest.contains(back) {
                names.push(all.to_owned());
                rest = rest.iter().filter(|l| *l != front && *l != back).collect();
            }
        }
        names.extend(rest.iter().map(Layer::name));
        self.out.open("layers");
        names.iter().for_each(|n| {
            self.out.str(n);
        });
        self.out.close();
    }

    fn pad(&mut self, p: &Pad, turned: Angle) {
        let front = p.copper.front();
        let kind = match p.kind {
            PadKind::ThroughHole => "thru_hole",
            PadKind::Smd => "smd",
            PadKind::Connector => "connect",
            PadKind::NonComponent => "smd",
            PadKind::Mechanical => "np_thru_hole",
        };
        self.out.open("pad").str(&p.number).word(kind).word(shape_name(&front.shape));
        self.out.open("at").pt(p.position);
        let angle = Angle(p.angle.0 + turned.0).normalized();
        if angle != Angle::ZERO {
            self.out.angle(angle);
        }
        self.out.close().pt_of("size", front.size);
        if let PadShape::Trapezoid { delta } = front.shape {
            self.out.pt_of("rect_delta", delta);
        }
        if p.hole.is_some() || front.offset != Pt::default() {
            self.out.open("drill");
            if let Some(h) = p.hole {
                if h.slot {
                    self.out.word("oval");
                }
                self.out.mm(h.size.x);
                if h.size.y != h.size.x {
                    self.out.mm(h.size.y);
                }
            }
            if front.offset != Pt::default() {
                self.out.pt_of("offset", front.offset);
            }
            self.out.close();
        }
        self.layer_list(p.layers);
        if p.kind == PadKind::ThroughHole {
            self.unconnected(&p.unconnected, true);
        }
        self.corners(&front.shape);
        self.net(p.net);
        if !p.pin_name.is_empty() && !self.library {
            self.out.str_of("pinfunction", &p.pin_name);
        }
        if !p.pin_kind.is_empty() && !self.library {
            self.out.str_of("pintype", &p.pin_kind);
        }
        if p.die_length != 0 {
            self.out.mm_of("die_length", p.die_length);
        }
        if p.die_delay != 0.0 {
            self.out.number_of("die_delay", p.die_delay);
        }
        for (name, v) in [
            ("solder_mask_margin", p.mask_margin),
            ("solder_paste_margin", p.paste_margin),
            ("clearance", p.clearance),
        ] {
            if let Some(v) = v {
                self.out.mm_of(name, v);
            }
        }
        if let Some(c) = p.connect {
            let number = match c {
                Connect::None => "0",
                Connect::Thermal => "1",
                Connect::Solid => "2",
                Connect::HolesThermal => "3",
            };
            self.out.word_of("zone_connect", number);
        }
        if let Some(t) = &p.thermal {
            self.out.mm_of("thermal_bridge_width", t.spoke);
            self.out.open("thermal_bridge_angle").angle(t.angle).close();
            self.out.mm_of("thermal_gap", t.gap);
        }
        self.primitives(&front.shape);
        self.id();
        match &p.copper {
            Stack::Same(_) => {}
            Stack::FrontInnerBack { inner, back, .. } => {
                self.out.open("padstack").word_of("mode", "front_inner_back");
                self.pad_layer("Inner", inner);
                self.pad_layer("B.Cu", back);
                self.out.close();
            }
            Stack::Custom(all) => {
                self.out.open("padstack").word_of("mode", "custom");
                all.iter().skip(1).for_each(|(l, c)| self.pad_layer(&l.name(), c));
                self.out.close();
            }
        }
        self.out.close();
    }

    fn pad_layer(&mut self, name: &str, c: &Copper) {
        self.out
            .open("layer")
            .str(name)
            .word_of("shape", shape_name(&c.shape))
            .pt_of("size", c.size);
        if let PadShape::Trapezoid { delta } = c.shape {
            self.out.pt_of("rect_delta", delta);
        }
        if c.offset != Pt::default() {
            self.out.pt_of("offset", c.offset);
        }
        self.corners(&c.shape);
        self.primitives(&c.shape);
        self.out.close();
    }

    fn corners(&mut self, shape: &PadShape) {
        match shape {
            PadShape::RoundRect { radius } => {
                self.out.number_of("roundrect_rratio", *radius);
            }
            PadShape::Chamfered { radius, chamfer, corners } => {
                self.out
                    .number_of("roundrect_rratio", *radius)
                    .number_of("chamfer_ratio", *chamfer);
                self.out.open("chamfer");
                for (yes, name) in [
                    (corners.top_left, "top_left"),
                    (corners.top_right, "top_right"),
                    (corners.bottom_left, "bottom_left"),
                    (corners.bottom_right, "bottom_right"),
                ] {
                    if yes {
                        self.out.word(name);
                    }
                }
                self.out.close();
            }
            _ => {}
        }
    }

    fn primitives(&mut self, shape: &PadShape) {
        let PadShape::Custom { round_anchor, shapes } = shape else { return };
        self.out.open("options").word_of("clearance", "outline");
        self.out.word_of("anchor", if *round_anchor { "circle" } else { "rect" }).close();
        self.out.open("primitives");
        for d in shapes {
            if self.geometry(&d.geometry, "gr") {
                self.out.mm_of("width", d.width);
                if can_fill(&d.geometry) {
                    self.out.yes("fill", d.fill == Fill::Solid);
                }
                self.out.close();
            }
        }
        self.out.close();
    }

    /// Opens the list of a drawing and says where it is. Nothing is written if that is `false`.
    fn geometry(&mut self, g: &Geometry, prefix: &str) -> bool {
        let head = |name: &str| format!("{prefix}_{name}");
        match g {
            Geometry::Line(a, b) => {
                self.out.open(&head("line")).pt_of("start", *a).pt_of("end", *b);
            }
            Geometry::Rect { a, b, radius, angle } if *angle == Angle::ZERO => {
                self.out.open(&head("rect")).pt_of("start", *a).pt_of("end", *b);
                if *radius > 0 {
                    self.out.mm_of("radius", *radius);
                }
            }
            Geometry::Rect { a, b, angle, .. } => {
                let corner = |p: Pt| (p - *a).rotated(*angle) + *a;
                let corners = [*a, pt(b.x, a.y), *b, pt(a.x, b.y)].map(corner);
                self.out.open(&head("poly"));
                self.points(&Chain::from_points(corners.to_vec()));
            }
            Geometry::Circle { center, radius } => {
                self.out.open(&head("circle")).pt_of("center", *center);
                self.out.pt_of("end", *center + pt(*radius, 0));
            }
            Geometry::Arc(a) => {
                self.out
                    .open(&head("arc"))
                    .pt_of("start", a.start)
                    .pt_of("mid", a.mid)
                    .pt_of("end", a.end);
            }
            Geometry::Polygon(chain) => {
                if chain.points().len() < 3 {
                    return false;
                }
                self.out.open(&head("poly"));
                self.points(chain);
            }
            Geometry::Bezier(points) => {
                self.out.open(&head("curve")).open("pts");
                points.iter().for_each(|p| {
                    self.out.pt_of("xy", *p);
                });
                self.out.close();
            }
            // Formats before KiCad 11 have none. Importers use ellipse_points().
            Geometry::Ellipse { .. } => return false,
        }
        true
    }

    fn points(&mut self, chain: &Chain) {
        self.out.open("pts");
        let points = chain.points();
        let mut arcs = chain.arcs().iter().peekable();
        // The end of an arc is not said again.
        let mut said = usize::MAX;
        for (i, p) in points.iter().enumerate() {
            if let Some((_, mid)) = arcs.next_if(|a| a.0 as usize == i) {
                self.out.open("arc").pt_of("start", *p).pt_of("mid", *mid);
                self.out.pt_of("end", points[i + 1]).close();
                said = i + 1;
            } else if said != i {
                self.out.pt_of("xy", *p);
            }
        }
        self.out.close();
    }

    /// Gives its id, or `None` if there is nothing to write.
    fn drawing(&mut self, d: &Drawing, prefix: &str) {
        if !self.geometry(&d.geometry, prefix) {
            return;
        }
        self.out
            .open("stroke")
            .mm_of("width", d.width)
            .word_of("type", style_name(d.style))
            .close();
        if can_fill(&d.geometry) {
            match d.fill {
                Fill::None => self.out.yes("fill", false),
                Fill::Solid => self.out.yes("fill", true),
                Fill::Hatch => self.out.word_of("fill", "hatch"),
                Fill::ReverseHatch => self.out.word_of("fill", "reverse_hatch"),
                Fill::CrossHatch => self.out.word_of("fill", "cross_hatch"),
            };
        }
        if d.locked && !self.library {
            self.out.yes("locked", true);
        }
        if d.layers.len() > 1 {
            self.layer_list(d.layers);
        } else if let Some(l) = d.layers.iter().next() {
            self.out.str_of("layer", &l.name());
        }
        if let Some(m) = d.mask_margin {
            self.out.mm_of("solder_mask_margin", m);
        }
        self.net(d.net);
        self.id_in(d.group);
        self.out.close();
    }

    fn text(&mut self, t: &Text, prefix: &str) {
        if let Some(frame) = &t.frame {
            return self.text_box(t, frame, prefix);
        }
        self.out.open(&format!("{prefix}_text"));
        if prefix == "fp" {
            self.out.word("user");
        }
        self.out.str(&t.text);
        self.text_body(t, false, prefix == "fp");
        self.out.close();
    }

    fn text_box(&mut self, t: &Text, frame: &Frame, prefix: &str) {
        self.out.open(&format!("{prefix}_text_box")).str(&t.text);
        if t.locked && !self.library {
            self.out.yes("locked", true);
        }
        // Boxes are stored as they lie in their footprint.
        let angle = (t.angle - self.turned).normalized();
        if angle == Angle::ZERO {
            self.out.pt_of("start", frame.corners[0]).pt_of("end", frame.corners[2]);
        } else {
            self.points(&Chain::from_points(frame.corners.to_vec()));
        }
        self.out.open("margins");
        (0..4).for_each(|_| _ = self.out.mm(frame.margin));
        self.out.close();
        if angle != Angle::ZERO {
            self.out.open("angle").angle(angle).close();
        }
        self.out.str_of("layer", &t.layer.name());
        self.id_in(t.group);
        self.effects(t);
        self.out.yes("border", frame.border.is_some());
        let width = frame.border.unwrap_or(0);
        self.out.open("stroke").mm_of("width", width).word_of("type", "solid").close();
        self.out.yes("knockout", t.knockout).close();
    }

    fn text_body(&mut self, t: &Text, field: bool, in_footprint: bool) {
        if t.locked && !self.library {
            self.out.yes("locked", true);
        }
        self.out.open("at").pt(t.position).angle(t.angle).close();
        if in_footprint && !t.keep_upright {
            self.out.yes("unlocked", true);
        }
        self.out.open("layer").str(&t.layer.name());
        if t.knockout {
            self.out.word("knockout");
        }
        self.out.close();
        if field && !t.visible {
            self.out.yes("hide", true);
        }
        self.id_in(t.group);
        self.effects(t);
    }

    fn effects(&mut self, t: &Text) {
        self.out.open("effects").open("font");
        if let Some(f) = &t.font {
            self.out.str_of("face", f);
        }
        self.out.open("size").mm(t.size.y).mm(t.size.x).close();
        if let Some(v) = t.thickness {
            self.out.mm_of("thickness", v);
        }
        for (name, yes) in [("bold", t.bold), ("italic", t.italic)] {
            if yes {
                self.out.yes(name, true);
            }
        }
        self.out.close();
        if t.mirror || t.h_align != HAlign::Center || t.v_align != VAlign::Center {
            self.out.open("justify");
            match t.h_align {
                HAlign::Left => _ = self.out.word("left"),
                HAlign::Right => _ = self.out.word("right"),
                HAlign::Center => {}
            }
            match t.v_align {
                VAlign::Top => _ = self.out.word("top"),
                VAlign::Bottom => _ = self.out.word("bottom"),
                VAlign::Center => {}
            }
            if t.mirror {
                self.out.word("mirror");
            }
            self.out.close();
        }
        self.out.close();
    }

    fn barcode(&mut self, b: &Barcode, turned: Angle) {
        self.out.open("barcode");
        self.out.open("at").pt(b.position).angle(Angle(b.angle.0 + turned.0)).close();
        self.out.str_of("layer", &b.layer.name()).pt_of("size", b.size).str_of("text", &b.text);
        self.out.mm_of("text_height", b.text_height);
        self.out.word_of(
            "type",
            match b.kind {
                BarcodeKind::Code39 => "code39",
                BarcodeKind::Code128 => "code128",
                BarcodeKind::DataMatrix => "datamatrix",
                BarcodeKind::Qr(_) => "qr",
                BarcodeKind::MicroQr(_) => "microqr",
            },
        );
        if let BarcodeKind::Qr(c) | BarcodeKind::MicroQr(c) = b.kind {
            self.out.word_of(
                "ecc_level",
                match c {
                    Correction::Low => "L",
                    Correction::Medium => "M",
                    Correction::Quartile => "Q",
                    Correction::High => "H",
                },
            );
        }
        self.out.yes("hide", !b.show_text).yes("knockout", b.knockout);
        if b.margin != Pt::default() {
            self.out.pt_of("margins", b.margin);
        }
        self.id();
        self.out.close();
    }

    fn dimension(&mut self, d: &Dimension) {
        self.out.open("dimension");
        let kind = match d.kind {
            DimensionKind::Aligned { .. } => "aligned",
            DimensionKind::Orthogonal { .. } => "orthogonal",
            DimensionKind::Leader { .. } => "leader",
            DimensionKind::Radial { .. } => "radial",
            DimensionKind::Center => "center",
        };
        self.out.word_of("type", kind);
        if d.locked {
            self.out.yes("locked", true);
        }
        self.out.str_of("layer", &d.layer.name());
        self.id_in(d.group);
        self.out.open("pts").pt_of("xy", d.start).pt_of("xy", d.end).close();
        let aligned =
            matches!(d.kind, DimensionKind::Aligned { .. } | DimensionKind::Orthogonal { .. });
        match d.kind {
            DimensionKind::Aligned { height } => _ = self.out.mm_of("height", height),
            DimensionKind::Orthogonal { height, vertical } => {
                self.out
                    .mm_of("height", height)
                    .word_of("orientation", if vertical { "1" } else { "0" });
            }
            DimensionKind::Radial { leader } => _ = self.out.mm_of("leader_length", leader),
            DimensionKind::Leader { .. } | DimensionKind::Center => {}
        }
        let center = d.kind == DimensionKind::Center;
        if !center {
            let f = &d.format;
            let units = match f.units {
                Units::Inch => "0",
                Units::Mils => "1",
                Units::Mm | Units::Cm | Units::Um => "2",
            };
            let style = match f.units_style {
                UnitsStyle::None => "0",
                UnitsStyle::Bare => "1",
                UnitsStyle::Parentheses => "2",
            };
            self.out.open("format").str_of("prefix", &f.prefix).str_of("suffix", &f.suffix);
            self.out.word_of("units", units).word_of("units_format", style);
            self.out.word_of("precision", &f.precision.min(5).to_string());
            if let Some(text) = &f.instead {
                self.out.str_of("override_value", text);
            }
            if f.trim_zeroes {
                self.out.yes("suppress_zeroes", true);
            }
            self.out.close();
        }
        self.out
            .open("style")
            .mm_of("thickness", d.line_width)
            .mm_of("arrow_length", d.arrow_length);
        let place = match d.text_place {
            TextPlace::Outside => "0",
            TextPlace::Inline => "1",
            TextPlace::Manual => "2",
        };
        self.out.word_of("text_position_mode", place);
        if aligned {
            self.out.word_of("arrow_direction", if d.inward { "inward" } else { "outward" });
            self.out.mm_of("extension_height", d.extension_height);
        }
        if let DimensionKind::Leader { frame } = d.kind {
            let frame = match frame {
                TextFrame::None => "0",
                TextFrame::Rect => "1",
                TextFrame::Circle => "2",
            };
            self.out.word_of("text_frame", frame);
        }
        self.out
            .mm_of("extension_offset", d.extension_offset)
            .yes("keep_text_aligned", d.text_aligned)
            .close();
        if !center {
            self.text(&d.text, "gr");
        }
        self.out.close();
    }

    fn track(&mut self, t: &Track) {
        self.out.open(if t.mid.is_some() { "arc" } else { "segment" }).pt_of("start", t.start);
        if let Some(mid) = t.mid {
            self.out.pt_of("mid", mid);
        }
        self.out.pt_of("end", t.end).mm_of("width", t.width);
        if t.locked {
            self.out.yes("locked", true);
        }
        match (t.mask_opening, t.layer) {
            (Some(margin), Layer::F_CU | Layer::B_CU) => {
                let mask = if t.layer == Layer::F_CU { Layer::F_MASK } else { Layer::B_MASK };
                self.layer_list(LayerSet::of(&[t.layer, mask]));
                self.out.mm_of("solder_mask_margin", margin);
            }
            _ => _ = self.out.str_of("layer", &t.layer.name()),
        }
        self.out.str_of("net", &self.board.nets[t.net]);
        self.id_in(t.group);
        self.out.close();
    }

    fn via(&mut self, v: &Via) {
        self.out.open("via");
        let outer = (v.top == Layer::F_CU, v.bottom == Layer::B_CU);
        match outer {
            _ if v.micro => _ = self.out.word("micro"),
            (true, true) => {}
            (false, false) => _ = self.out.word("buried"),
            _ => _ = self.out.word("blind"),
        }
        self.out.pt_of("at", v.position).mm_of("size", v.size).mm_of("drill", v.hole);
        self.out.open("layers").str(&v.top.name()).str(&v.bottom.name()).close();
        self.unconnected(&v.unconnected, false);
        if v.locked {
            self.out.yes("locked", true);
        }
        if v.tented != (None, None) {
            self.out.open("tenting");
            for (name, yes) in [("front", v.tented.0), ("back", v.tented.1)] {
                self.out.word_of(name, yes.map_or("none", |y| if y { "yes" } else { "no" }));
            }
            self.out.close();
        }
        if v.capped {
            self.out.yes("capping", true);
        }
        if v.filled {
            self.out.yes("filling", true);
        }
        if !v.sizes.is_empty() {
            self.out.open("padstack").word_of("mode", "custom");
            for l in self.board.copper_layers().filter(|l| *l != Layer::F_CU) {
                let size = v.sizes.iter().find(|(s, _)| *s == l).map_or(v.size, |(_, s)| *s);
                self.out.open("layer").str(&l.name()).mm_of("size", size).close();
            }
            self.out.close();
        }
        self.out.str_of("net", &self.board.nets[v.net]);
        self.id_in(v.group);
        self.out.close();
    }

    fn unconnected(&mut self, u: &Unconnected, pad: bool) {
        match u {
            Unconnected::Keep if pad => _ = self.out.yes("remove_unused_layers", false),
            Unconnected::Keep => {}
            Unconnected::KeepEnds => {
                self.out.yes("remove_unused_layers", true).yes("keep_end_layers", true);
            }
            Unconnected::Remove => {
                self.out.yes("remove_unused_layers", true).yes("keep_end_layers", false);
            }
            Unconnected::EndsOnly => _ = self.out.yes("start_end_only", true),
        }
    }

    fn zone(&mut self, z: &Zone, owner: Option<&Footprint>) {
        let on_board = |c: &Chain| match owner {
            // These too are stored where they are on the board.
            Some(f) if !self.library => map_chain(c, &|p| f.global(p)),
            _ => c.clone(),
        };
        let outline: Vec<Chain> = z.outline.iter().map(on_board).collect();
        self.out.open("zone");
        if z.keepout.is_none() {
            self.net(z.net);
        }
        if z.locked && !self.library {
            self.out.yes("locked", true);
        }
        let mut layers = z.layers.iter();
        match (layers.next(), layers.next()) {
            (Some(one), None) => _ = self.out.str_of("layer", &one.name()),
            _ => {
                self.out.open("layers");
                z.layers.iter().for_each(|l| {
                    self.out.str(&l.name());
                });
                self.out.close();
            }
        }
        self.id_in(z.group);
        if !z.name.is_empty() {
            self.out.str_of("name", &z.name);
        }
        if z.teardrop {
            self.out.open("attr").open("teardrop").word_of("type", "padvia").close().close();
        }
        self.out.open("hatch").word("edge").mm(500_000).close();
        if z.priority > 0 {
            self.out.word_of("priority", &z.priority.to_string());
        }
        self.out.open("connect_pads");
        match z.connect {
            _ if z.keepout.is_some() => {}
            Connect::Thermal => {}
            Connect::Solid => _ = self.out.word("yes"),
            Connect::HolesThermal => _ = self.out.word("thru_hole_only"),
            Connect::None => _ = self.out.word("no"),
        }
        self.out.mm_of("clearance", z.clearance).close().mm_of("min_thickness", z.min_thickness);
        if let Some(k) = z.keepout {
            self.out.open("keepout");
            for (name, forbidden) in [
                ("tracks", k.tracks),
                ("vias", k.vias),
                ("pads", k.pads),
                ("copperpour", k.copper),
                ("footprints", k.footprints),
            ] {
                self.out.word_of(name, if forbidden { "not_allowed" } else { "allowed" });
            }
            self.out.close();
            if let Some(room) = &z.room {
                let (kind, name) = match room {
                    Room::Sheet(s) => ("sheetname", s),
                    Room::Class(c) => ("component_class", c),
                };
                self.out.open("placement").yes("enabled", true).str_of(kind, name).close();
            }
        }
        self.fill(z);
        for c in &outline {
            self.out.open("polygon");
            self.points(c);
            self.out.close();
        }
        if !self.library {
            for (layer, ring) in &z.fills {
                self.out.open("filled_polygon").str_of("layer", &layer.name()).open("pts");
                ring.iter().for_each(|p| {
                    self.out.pt_of("xy", *p);
                });
                self.out.close().close();
            }
        }
        self.out.close();
    }

    fn fill(&mut self, z: &Zone) {
        self.out.open("fill");
        if !z.fills.is_empty() {
            self.out.word("yes");
        }
        if z.hatch.is_some() {
            self.out.word_of("mode", "hatch");
        }
        self.out.mm_of("thermal_gap", z.thermal_gap).mm_of("thermal_bridge_width", z.spoke_width);
        match z.corners {
            ZoneCorners::Sharp => {}
            ZoneCorners::Cut(r) => _ = self.out.word_of("smoothing", "chamfer").mm_of("radius", r),
            ZoneCorners::Round(r) => _ = self.out.word_of("smoothing", "fillet").mm_of("radius", r),
        }
        if z.keepout.is_none() {
            match z.islands {
                Islands::Remove => {}
                Islands::Keep => _ = self.out.word_of("island_removal_mode", "1"),
                Islands::RemoveBelow(area) => {
                    self.out
                        .word_of("island_removal_mode", "2")
                        .number_of("island_area_min", area / 1e12);
                }
            }
        }
        if let Some(h) = &z.hatch {
            self.out.mm_of("hatch_thickness", h.line_width).mm_of("hatch_gap", h.gap);
            self.out.number_of("hatch_orientation", h.angle.0);
            if h.smoothing > 0 {
                self.out.word_of("hatch_smoothing_level", &h.smoothing.to_string());
                self.out.number_of("hatch_smoothing_value", h.smoothing_ratio);
            }
            self.out.word_of("hatch_border_algorithm", "hatch_thickness");
            self.out.number_of("hatch_min_hole_area", h.min_hole_ratio);
        }
        self.out.close();
    }
}

fn shape_name(s: &PadShape) -> &'static str {
    match s {
        PadShape::Circle => "circle",
        PadShape::Rect => "rect",
        PadShape::Oval => "oval",
        PadShape::Trapezoid { .. } => "trapezoid",
        PadShape::RoundRect { .. } | PadShape::Chamfered { .. } => "roundrect",
        PadShape::Custom { .. } => "custom",
    }
}

fn style_name(s: LineStyle) -> &'static str {
    match s {
        LineStyle::Solid => "solid",
        LineStyle::Dash => "dash",
        LineStyle::Dot => "dot",
        LineStyle::DashDot => "dash_dot",
        LineStyle::DashDotDot => "dash_dot_dot",
    }
}

fn can_fill(g: &Geometry) -> bool {
    matches!(g, Geometry::Rect { .. } | Geometry::Circle { .. } | Geometry::Polygon(_))
}
