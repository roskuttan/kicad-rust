//! Reads boards from KiCad 4 to KiCad 11. Follows `PCB_IO_KICAD_SEXPR_PARSER`, except that
//! something odd in one item gives a warning instead of refusing the file.

use ecad_edit::History;
use crate::items::Items;
use crate::layer::{self, Layer, LayerSet};
use crate::model::*;
use ecad_geom::{Angle, Arc, Chain, MM, Nm, Pt, Transform, parse_mm, pt, round};
use ecad_project::{Pictures, Project};
use ecad_sexpr::{Doc, Kind, NodeId};
use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum ReadError {
    File(std::io::Error),
    Syntax(ecad_sexpr::Error),
    /// The file is something else. Holds its first word.
    NotABoard(String),
    /// Written before KiCad 4, in a format that has to be converted first.
    TooOld(u32),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::File(e) => e.fmt(f),
            ReadError::Syntax(e) => e.fmt(f),
            ReadError::NotABoard(what) => write!(f, "expected a board but found '{what}'"),
            ReadError::TooOld(v) => write!(f, "board format {v} is too old to read"),
        }
    }
}

impl std::error::Error for ReadError {}

impl From<std::io::Error> for ReadError {
    fn from(e: std::io::Error) -> Self {
        ReadError::File(e)
    }
}

impl From<ecad_sexpr::Error> for ReadError {
    fn from(e: ecad_sexpr::Error) -> Self {
        ReadError::Syntax(e)
    }
}

/// Format dates where the meaning of a token changed.
pub(crate) mod since {
    /// Up to this date `~RESET~` put a bar over a word.
    pub const LAST_TILDE_PAIRS: u32 = 20210605;
    pub const LAYER_USER_NAME: u32 = 20200922;
    /// Pads and vias note the layers where a zone joins them.
    pub const ZONE_LAYERS: u32 = 20221018;
    pub const NO_FILL_PEN: u32 = 20250210;
    /// Bold text stores the width of its regular weight.
    pub const REGULAR_WIDTH: u32 = 20260826;
    pub const LIB_FRAME_ZONES: u32 = 20260616;
    /// Up to this date a zero margin meant "not set".
    pub const LAST_ZERO_IS_UNSET: u32 = 20240201;
}

const DEFAULT_LINE_WIDTH: Nm = MM / 10;
pub(crate) const DEFAULT_TEXT_SIZE: Nm = 1_524_000;

/// A board with two copper layers and nothing on it, as text.
pub const BLANK: &str = r#"(kicad_pcb
	(version 20240108)
	(generator "ecad")
	(general (thickness 1.6) (legacy_teardrops no))
	(paper "A4")
	(layers
		(0 "F.Cu" signal)
		(31 "B.Cu" signal)
		(32 "B.Adhes" user "B.Adhesive")
		(33 "F.Adhes" user "F.Adhesive")
		(34 "B.Paste" user)
		(35 "F.Paste" user)
		(36 "B.SilkS" user "B.Silkscreen")
		(37 "F.SilkS" user "F.Silkscreen")
		(38 "B.Mask" user)
		(39 "F.Mask" user)
		(40 "Dwgs.User" user "User.Drawings")
		(41 "Cmts.User" user "User.Comments")
		(42 "Eco1.User" user "User.Eco1")
		(43 "Eco2.User" user "User.Eco2")
		(44 "Edge.Cuts" user)
		(45 "Margin" user)
		(46 "B.CrtYd" user "B.Courtyard")
		(47 "F.CrtYd" user "F.Courtyard")
		(48 "B.Fab" user)
		(49 "F.Fab" user)
	)
	(setup (pad_to_mask_clearance 0))
	(net 0 "")
)"#;

impl Board {
    /// A board with two copper layers and nothing on it.
    pub fn blank() -> Board {
        Board::parse(BLANK).expect("the blank board is a board")
    }

    pub fn parse(text: impl Into<String>) -> Result<Board, ReadError> {
        Board::from_doc(Doc::parse(text)?)
    }

    /// Reads a board and the settings of its project.
    pub fn open(path: &Path) -> Result<Board, ReadError> {
        Board::open_as(path, std::fs::read_to_string(path)?)
    }

    /// Whether its version of the format can note where zones join pads and vias.
    pub fn can_have_zone_layers(&self) -> bool {
        self.version >= since::ZONE_LAYERS
    }

    /// The same, but with this text in place of what is in the file.
    pub fn open_as(path: &Path, text: impl Into<String>) -> Result<Board, ReadError> {
        let mut board = Board::parse(text)?;
        board.path = path.to_owned();
        board.project = Project::beside(path);
        let old = &board.project.mask;
        let nm = |mm: f64| (mm * MM as f64) as Nm;
        let margins = &mut board.margins;
        margins.mask = old.margin.map(nm).or(margins.mask);
        margins.paste = old.paste_margin.map(nm).or(margins.paste);
        margins.paste_ratio = old.paste_ratio.or(margins.paste_ratio);
        board.mask_min_width = old.min_width.map_or(board.mask_min_width, nm);
        Ok(board)
    }

    pub fn from_doc(doc: Doc) -> Result<Board, ReadError> {
        let root = doc.root();
        match doc.head(root) {
            Some("kicad_pcb") => {}
            other => return Err(ReadError::NotABoard(other.unwrap_or("").to_owned())),
        }
        let version = doc
            .find(root, "version")
            .and_then(|n| doc.raw(doc.arg(n, 0)?).parse().ok())
            .unwrap_or(0);
        if version < 3 {
            return Err(ReadError::TooOld(version));
        }
        let mut board = Board {
            version,
            generator: String::new(),
            thickness: 1_600_000,
            margins: Margins::default(),
            mask_min_width: 0,
            tented: (true, true),
            dash_ratio: 12.0,
            gap_ratio: 3.0,
            pattern_offsets: Vec::new(),
            paper: ecad_project::Paper::default(),
            title: String::new(),
            title_block: Vec::new(),
            path: PathBuf::new(),
            beside: crate::Beside::default(),
            project: Project::empty(""),
            properties: Vec::new(),
            listed_variants: Vec::new(),
            variant: String::new(),
            layers: Vec::new(),
            nets: vec![String::new()],
            footprints: Vec::new(),
            tracks: Vec::new(),
            vias: Vec::new(),
            zones: Vec::new(),
            shapes: Vec::new(),
            texts: Vec::new(),
            text_boxes: Vec::new(),
            tables: Vec::new(),
            dimensions: Vec::new(),
            barcodes: Vec::new(),
            targets: Vec::new(),
            others: Vec::new(),
            warnings: Vec::new(),
            names: Names::default(),
            history: History::default(),
            swaps: Swaps::default(),
            pictures: Pictures::default(),
            doc,
        };
        let mut r = Reader {
            doc: &board.doc,
            version,
            layer_names: HashMap::new(),
            net_codes: HashMap::new(),
            net_names: HashMap::from([(String::new(), NetId::NONE)]),
            nets: vec![String::new()],
            warnings: Vec::new(),
            variant: String::new(),
        };
        // Nets and layers come before everything that names them, in every version.
        let mut items = Items::default();
        for n in r.doc.args(root) {
            let Some(head) = r.doc.head(n) else { continue };
            match head {
                "version" | "generator_version" => {}
                "generator" | "host" => board.generator = r.text(n, 0),
                "general" => {
                    if let Some(t) = r.length(n, "thickness") {
                        board.thickness = t;
                    }
                }
                "paper" | "page" => board.paper = ecad_project::Paper::read(&board.doc, n),
                "title_block" => {
                    board.title = r.doc.find(n, "title").map_or(String::new(), |t| r.text(t, 0));
                    board.title_block = r.title_block(n);
                }
                "property" => board.properties.push((r.text(n, 0), r.text(n, 1))),
                "setup" => {
                    let doc = r.doc;
                    board.margins = Margins {
                        mask: r.length(n, "pad_to_mask_clearance"),
                        paste: r.length(n, "pad_to_paste_clearance"),
                        paste_ratio: doc
                            .find(n, "pad_to_paste_clearance_ratio")
                            .and_then(|p| r.number(p, 0)),
                    };
                    board.mask_min_width = r.length(n, "solder_mask_min_width").unwrap_or(0);
                    if let Some(p) = doc.find(n, "pcbplotparams") {
                        if let Some(v) = doc.find(p, "viasonmask") {
                            let open = matches!(r.word(v, 0), "yes" | "true");
                            board.tented = (!open, !open);
                        }
                        let ratio = |r: &Reader, name| {
                            doc.find(p, name).and_then(|v| r.number(v, 0)).filter(|&v| v > 0.0)
                        };
                        board.dash_ratio = ratio(&r, "dashed_line_dash_ratio").unwrap_or(12.0);
                        board.gap_ratio = ratio(&r, "dashed_line_gap_ratio").unwrap_or(3.0);
                    }
                    if let Some(z) = doc.find(n, "zone_defaults") {
                        board.pattern_offsets = r.pattern_offsets(z);
                    }
                    if doc.find(n, "tenting").is_some() {
                        let (front, back) = r.front_back(n, "tenting");
                        board.tented = (front.unwrap_or(false), back.unwrap_or(false));
                    }
                }
                "layers" => board.layers = r.layers(n),
                "net" => r.declare_net(n),
                "variants" => board.listed_variants = crate::variants::listed(r.doc, n),
                _ => items.read(&mut r, n, head),
            }
        }
        board.names = Names {
            layers: r.layer_names,
            codes: r.net_codes,
        };
        if board.layers.is_empty() {
            board.layers = usual_layers();
        }
        (board.nets, board.warnings) = (r.nets, r.warnings);
        items.put_in(&mut board);
        Ok(board)
    }
}

/// What KiCad gives a board that lists no layers.
fn usual_layers() -> Vec<LayerDef> {
    let user = (1..=4).filter_map(|n| Layer::from_name(&format!("User.{n}")));
    (0..Layer::RESCUE.index())
        .filter_map(Layer::from_index)
        .filter(|l| !l.is_copper() || l.is_outer_copper())
        .chain(user)
        .map(|layer| {
            let kind = if layer.is_copper() { "signal" } else { "user" };
            LayerDef { layer, user_name: None, kind: kind.to_owned() }
        })
        .collect()
}

/// What the reader has to know again to read an item later.
#[derive(Clone, Debug, Default)]
pub(crate) struct Names {
    pub layers: HashMap<String, Layer>,
    pub codes: HashMap<i64, NetId>,
}

pub(crate) struct Reader<'a> {
    pub doc: &'a Doc,
    pub version: u32,
    /// Names from the board's own layer table, for boards that name layers freely.
    layer_names: HashMap<String, Layer>,
    net_codes: HashMap<i64, NetId>,
    net_names: HashMap<String, NetId>,
    nets: Vec<String>,
    warnings: Vec<Warning>,
    /// Footprints are read as they are in this variant.
    pub variant: String,
}

impl<'a> Reader<'a> {
    /// Goes on with the names a board already has. Give them back with [`Reader::finish`].
    pub fn resume(doc: &'a Doc, version: u32, names: Names, nets: Vec<String>) -> Reader<'a> {
        let net_names = nets
            .iter()
            .enumerate()
            .map(|(i, n)| (n.clone(), NetId(i as u32)))
            .collect();
        let Names {
            layers: layer_names,
            codes: net_codes,
        } = names;
        Reader {
            doc,
            version,
            layer_names,
            net_codes,
            net_names,
            nets,
            warnings: Vec::new(),
            variant: String::new(),
        }
    }

    pub fn finish(self) -> (Names, Vec<String>, Vec<Warning>) {
        (
            Names {
                layers: self.layer_names,
                codes: self.net_codes,
            },
            self.nets,
            self.warnings,
        )
    }

    pub fn warn(&mut self, node: NodeId, message: impl Into<String>) {
        self.warnings.push(Warning { node, message: message.into() });
    }

    // ---- values ----------------------------------------------------------------------------

    pub fn text(&self, n: NodeId, i: usize) -> String {
        self.doc.arg(n, i).map_or(String::new(), |a| self.doc.text(a).into_owned())
    }

    pub fn word(&self, n: NodeId, i: usize) -> &'a str {
        self.doc.arg(n, i).map_or("", |a| self.doc.raw(a))
    }

    pub fn number(&self, n: NodeId, i: usize) -> Option<f64> {
        self.word(n, i).parse().ok().filter(|v: &f64| v.is_finite())
    }

    fn mm(&mut self, n: NodeId, i: usize) -> Nm {
        let doc = self.doc;
        let Some(a) = doc.arg(n, i) else {
            self.warn(n, "a length is missing here");
            return 0;
        };
        parse_mm(doc.raw(a)).unwrap_or_else(|| {
            self.warn(a, format!("'{}' is not a length", doc.raw(a)));
            0
        })
    }

    pub fn point(&mut self, n: NodeId) -> Pt {
        pt(self.mm(n, 0), self.mm(n, 1))
    }

    pub fn length(&mut self, parent: NodeId, head: &str) -> Option<Nm> {
        self.doc.find(parent, head).map(|n| self.mm(n, 0))
    }

    /// A margin that older files wrote as 0 when it was not set.
    fn margin(&mut self, parent: NodeId, head: &str) -> Option<Nm> {
        let unset = self.version <= since::LAST_ZERO_IS_UNSET;
        self.length(parent, head).filter(|&v| !(unset && v == 0))
    }

    /// Handles `word`, `(word)`, `(word yes)` and `(word no)`.
    pub fn flag(&self, parent: NodeId, name: &str) -> bool {
        self.doc.args(parent).any(|c| match self.doc.kind(c) {
            Kind::Atom => self.doc.raw(c) == name,
            Kind::Str => false,
            Kind::List => {
                self.doc.head(c) == Some(name) && !matches!(self.word(c, 0), "no" | "false")
            }
        })
    }

    fn margins(&mut self, parent: NodeId) -> Margins {
        let doc = self.doc;
        Margins {
            mask: self.margin(parent, "solder_mask_margin"),
            paste: self.margin(parent, "solder_paste_margin"),
            paste_ratio: doc
                .find(parent, "solder_paste_margin_ratio")
                .or_else(|| doc.find(parent, "solder_paste_ratio"))
                .and_then(|n| self.number(n, 0)),
        }
    }

    /// Handles `(name front back)`, `(name none)` and `(name (front yes) (back no))`.
    fn front_back(&self, parent: NodeId, name: &str) -> (Option<bool>, Option<bool>) {
        let doc = self.doc;
        let Some(n) = doc.find(parent, name) else { return (None, None) };
        let side = |side| match doc.find(n, side).map(|s| self.word(s, 0)) {
            Some("yes") => Some(true),
            Some("no") => Some(false),
            Some(_) => None,
            // The older form only names the covered sides: `(tenting front)`.
            None => doc.args(n).any(|a| doc.raw(a) == side).then_some(true),
        };
        (side("front"), side("back"))
    }

    fn unconnected(&self, node: NodeId) -> Unconnected {
        if self.flag(node, "start_end_only") {
            Unconnected::EndsOnly
        } else if !self.flag(node, "remove_unused_layers") {
            Unconnected::Keep
        } else if self.flag(node, "keep_end_layers") {
            Unconnected::KeepEnds
        } else {
            Unconnected::Remove
        }
    }

    fn zone_layers(&mut self, node: NodeId) -> Option<LayerSet> {
        let doc = self.doc;
        let n = doc.find(node, "zone_layer_connections")?;
        let mut set = LayerSet::EMPTY;
        for i in 0..doc.args(n).count() {
            let name = self.text(n, i);
            set.insert(self.find_layer(n, &name));
        }
        Some(set)
    }

    fn title_block(&self, n: NodeId) -> Vec<(String, String)> {
        let value = |name| self.doc.find(n, name).map_or(String::new(), |c| self.text(c, 0));
        let mut out: Vec<(String, String)> =
            [("TITLE", "title"), ("ISSUE_DATE", "date"), ("REVISION", "rev"), ("COMPANY", "company")]
                .map(|(name, head)| (name.to_owned(), value(head)))
                .into();
        for i in 1..=9 {
            let mut comments = self.doc.find_all(n, "comment");
            let found = comments.find(|&c| self.word(c, 0) == i.to_string());
            out.push((format!("COMMENT{i}"), found.map_or(String::new(), |c| self.text(c, 1))));
        }
        out
    }

    // ---- layers and nets -------------------------------------------------------------------

    fn layers(&mut self, n: NodeId) -> Vec<LayerDef> {
        let doc = self.doc;
        let rows: Vec<_> = doc.args(n).filter(|&r| doc.kind(r) == Kind::List).collect();
        // Each row is `(number "name" type ["user name"])`, so its "head" is the number.
        let kind = |r| self.word(r, 1);
        let is_copper = |r| matches!(kind(r), "signal" | "power" | "mixed" | "jumper");
        let copper = rows.iter().take_while(|&&r| is_copper(r)).count();
        let mut out = Vec::with_capacity(rows.len());
        for (i, &row) in rows.iter().enumerate() {
            let name = self.text(row, 0);
            // Copper layers are known by position: old boards gave them any name.
            let layer = if i < copper {
                match i {
                    0 => Some(Layer::F_CU),
                    i if i == copper - 1 => Some(Layer::B_CU),
                    i => Layer::from_name(&name).filter(|l| l.is_copper()).or(Layer::inner(i as u32)),
                }
            } else {
                Layer::from_name(&name).or_else(|| layer::untranslate(&name))
            };
            let Some(layer) = layer else {
                self.warn(row, format!("unknown layer '{name}'"));
                continue;
            };
            let user_name = if self.version >= since::LAYER_USER_NAME {
                doc.arg(row, 2).filter(|&a| doc.kind(a) == Kind::Str).map(|a| doc.text(a).into())
            } else {
                (name != layer.name()).then(|| name.clone())
            };
            let kind = self.word(row, 1).to_owned();
            self.layer_names.insert(name, layer);
            out.push(LayerDef { layer, user_name, kind });
        }
        if copper < 2 || copper % 2 != 0 {
            self.warn(n, format!("{copper} is not a valid number of copper layers"));
        }
        out
    }

    fn find_layer(&mut self, at: NodeId, name: &str) -> Layer {
        if let Some(&l) = self.layer_names.get(name) {
            return l;
        }
        Layer::from_name(name).unwrap_or_else(|| {
            self.warn(at, format!("unknown layer '{name}'"));
            Layer::RESCUE
        })
    }

    pub fn layer(&mut self, parent: NodeId) -> Option<Layer> {
        let n = self.doc.find(parent, "layer")?;
        let name = self.text(n, 0);
        Some(self.find_layer(n, &name))
    }

    fn layer_set(&mut self, parent: NodeId) -> Option<LayerSet> {
        let doc = self.doc;
        let n = doc.find(parent, "layers")?;
        let mut set = LayerSet::EMPTY;
        for a in doc.args(n) {
            let name = doc.text(a);
            set = set
                | match self.layer_names.get(name.as_ref()) {
                    Some(&l) => LayerSet::of(&[l]),
                    None => LayerSet::from_mask(&name).unwrap_or_else(|| {
                        self.warn(a, format!("unknown layer '{name}'"));
                        LayerSet::EMPTY
                    }),
                };
        }
        Some(set)
    }

    /// `(layer ...)` or `(layers ...)`.
    fn any_layers(&mut self, parent: NodeId) -> LayerSet {
        match self.layer_set(parent) {
            Some(set) => set,
            None => self.layer(parent).map_or(LayerSet::EMPTY, |l| LayerSet::of(&[l])),
        }
    }

    fn intern_net(&mut self, name: String) -> NetId {
        if let Some(&id) = self.net_names.get(&name) {
            return id;
        }
        let id = NetId(self.nets.len() as u32);
        self.nets.push(name.clone());
        self.net_names.insert(name, id);
        id
    }

    /// A net's name in today's spelling.
    fn net_name(&self, node: NodeId, i: usize) -> String {
        let name = self.text(node, i);
        match self.version {
            ..=since::LAST_TILDE_PAIRS => ecad_sexpr::markup::modern_overbars(&name),
            _ => name,
        }
    }

    /// `(net 3 "GND")` at the top of files before KiCad 10.
    pub fn declare_net(&mut self, n: NodeId) {
        let name = self.net_name(n, 1);
        match self.word(n, 0).parse() {
            Ok(code) => {
                let id = self.intern_net(name);
                self.net_codes.insert(code, id);
            }
            Err(_) => self.warn(n, "a net has no number"),
        }
    }

    /// `(net 3)`, `(net 3 "GND")` or `(net "GND")`.
    fn net(&mut self, parent: NodeId) -> NetId {
        let doc = self.doc;
        let Some(n) = doc.find(parent, "net") else { return NetId::NONE };
        let Some(first) = doc.arg(n, 0) else { return NetId::NONE };
        if doc.kind(first) == Kind::Atom
            && let Ok(code) = doc.raw(first).parse::<i64>()
        {
            if let Some(&id) = self.net_codes.get(&code) {
                return id;
            }
            if code > 0 {
                // KiCad trusts the name here if there is one.
                if doc.arg(n, 1).is_some() {
                    let name = self.net_name(n, 1);
                    return self.intern_net(name);
                }
                self.warn(n, format!("net {code} does not exist"));
            }
            return NetId::NONE;
        }
        self.intern_net(doc.text(first).into_owned())
    }

    // ---- items -----------------------------------------------------------------------------

    /// Where a footprint is.
    pub fn transform(&mut self, node: NodeId) -> Transform {
        let doc = self.doc;
        let mut transform = Transform::default();
        if let Some(t) = doc.find(node, "transform") {
            if let Some(n) = doc.find(t, "translate") {
                transform.translate = self.point(n);
            }
            if let Some(a) = doc.find(t, "rotate").and_then(|n| self.number(n, 0)) {
                transform.rotate = Angle(a);
            }
            if let Some(n) = doc.find(t, "scale") {
                let scale = |i| self.number(n, i).filter(|&s| s > 0.0).unwrap_or(1.0);
                transform.scale = (scale(0), scale(1));
            }
        } else if let Some(at) = doc.find(node, "at") {
            transform.translate = self.point(at);
            transform.rotate = Angle(self.number(at, 2).unwrap_or(0.0));
        }
        transform
    }

    pub fn footprint(&mut self, node: NodeId) -> Footprint {
        let doc = self.doc;
        let transform = self.transform(node);
        let mut fp = Footprint {
            node,
            lib_id: self.text(node, 0),
            transform,
            side: self.layer(node).unwrap_or(Layer::F_CU),
            locked: self.flag(node, "locked"),
            attributes: Vec::new(),
            margins: self.margins(node),
            texts: Vec::new(),
            pads: Vec::new(),
            shapes: Vec::new(),
            zones: Vec::new(),
            text_boxes: Vec::new(),
            tables: Vec::new(),
            dimensions: Vec::new(),
            barcodes: Vec::new(),
            others: Vec::new(),
            variants: Vec::new(),
        };
        for n in doc.args(node) {
            let Some(head) = doc.head(n) else { continue };
            match head {
                "attr" => {
                    fp.attributes = doc.args(n).map(|a| doc.text(a).into_owned()).collect();
                }
                "pad" => fp.pads.extend(self.pad(n, &transform)),
                "fp_text" => fp.texts.push(self.text_item(n, Some(&transform))),
                "fp_text_box" => fp.text_boxes.extend(self.text_box(n, Some(&transform))),
                "table" => fp.tables.extend(self.table(n, Some(&transform))),
                "dimension" => fp.dimensions.extend(self.dimension(n)),
                "barcode" => fp.barcodes.extend(self.barcode(n)),
                // Before KiCad 8 a property was a plain name and value and not an item.
                "property" if doc.find(n, "at").is_some() => {
                    fp.texts.push(self.text_item(n, Some(&transform)));
                }
                "zone" => fp.zones.push(self.zone(n, Some(&transform))),
                "variant" => fp.variants.extend(crate::variants::difference(doc, n)),
                _ if head.starts_with("fp_") => match self.shape(n, Some(&transform)) {
                    Some(s) => fp.shapes.push(s),
                    None => fp.others.push((head.to_owned(), n)),
                },
                "at" | "transform" | "layer" | "uuid" | "tstamp" | "tedit" | "descr" | "tags"
                | "path" | "locked" | "placed" | "sheetname" | "sheetfile" | "property"
                | "generator" | "generator_version" | "version" => {}
                _ => fp.others.push((head.to_owned(), n)),
            }
        }
        fp.vary(&self.variant);
        fp
    }

    fn pad(&mut self, node: NodeId, fp: &Transform) -> Option<Pad> {
        let doc = self.doc;
        let kind = match self.word(node, 1) {
            "thru_hole" => PadKind::ThroughHole,
            "smd" => PadKind::Smd,
            "connect" => PadKind::Connector,
            "non_component" => PadKind::NonComponent,
            "np_thru_hole" => PadKind::Mechanical,
            other => {
                self.warn(node, format!("unknown pad type '{other}'"));
                return None;
            }
        };
        let at = doc.find(node, "at");
        // An angle that is not written is 0 on the board, whatever the footprint's angle.
        let angle = Angle(at.and_then(|n| self.number(n, 2)).unwrap_or(0.0));
        let position = at.map_or(Pt::default(), |n| self.point(n));

        // As in KiCad, a plated hole of no size is a tiny one.
        let mut drill = (kind == PadKind::ThroughHole).then_some(Drill { size: pt(1, 1), slot: false });
        let mut offset = Pt::default();
        if let Some(n) = doc.find(node, "drill") {
            let sizes: Vec<Nm> = doc
                .args(n)
                .filter(|&a| doc.kind(a) == Kind::Atom)
                .filter_map(|a| parse_mm(doc.raw(a)))
                .collect();
            let slot = doc.args(n).any(|a| doc.raw(a) == "oval");
            if let Some(&x) = sizes.first().filter(|&&x| x > 0) {
                drill = Some(Drill { size: pt(x, *sizes.get(1).unwrap_or(&x)), slot });
            }
            if let Some(o) = doc.find(n, "offset") {
                offset = self.point(o);
            }
        }
        if !matches!(kind, PadKind::ThroughHole | PadKind::Mechanical) {
            drill = None;
        }

        let mut front = self.pad_copper(node, self.word(node, 2), None);
        front.offset = offset;
        let mut stack = match doc.find(node, "padstack") {
            Some(n) => self.pad_stack(n, front),
            None => PadStack::Same(front),
        };
        if !fp.has_unit_scale() {
            // A pad does not lean over: each of its sides takes its share of both scales.
            let (sin, cos) = (angle - fp.rotate).sin_cos();
            let (sx, sy) = fp.scale;
            let scale = (sx * cos * cos + sy * sin * sin, sx * sin * sin + sy * cos * cos);
            let own = Transform { scale, ..Transform::default() };
            let round_scale = (sx + sy) / 2.0;
            let round = Transform { scale: (round_scale, round_scale), ..Transform::default() };
            if let Some(d) = &mut drill {
                d.size = if d.slot { &own } else { &round }.apply(d.size);
            }
            let fix = |c: &mut PadCopper| {
                let is_round = matches!(c.shape, PadShape::Circle);
                c.size = if is_round { &round } else { &own }.apply(c.size);
                c.offset = own.apply(c.offset);
                match &mut c.shape {
                    PadShape::Custom { shapes, .. } => {
                        for s in shapes {
                            s.geometry = place(s.geometry.clone(), &own);
                            s.width = own.apply_length(s.width);
                        }
                    }
                    PadShape::Trapezoid { delta } => *delta = own.apply(*delta),
                    _ => {}
                }
            };
            match &mut stack {
                PadStack::Same(c) => fix(c),
                PadStack::FrontInnerBack { front, inner, back } => {
                    [front, inner, back].into_iter().for_each(fix)
                }
                PadStack::Custom(all) => all.iter_mut().for_each(|(_, c)| fix(c)),
            }
        }

        Some(Pad {
            node,
            number: self.text(node, 0),
            kind,
            position: fp.apply(position),
            angle,
            layers: self.layer_set(node).unwrap_or_default(),
            drill,
            net: self.net(node),
            stack,
            margins: self.margins(node),
            unconnected: self.unconnected(node),
            zone_layers: self.zone_layers(node),
            clearance: self.margin(node, "clearance"),
        })
    }

    /// Reads one layer's copper. `inherit` fills in what a layer of a pad stack leaves out.
    fn pad_copper(&mut self, n: NodeId, shape: &str, inherit: Option<&PadCopper>) -> PadCopper {
        let doc = self.doc;
        let radius_ratio = doc.find(n, "roundrect_rratio").and_then(|n| self.number(n, 0));
        let chamfer_ratio = doc.find(n, "chamfer_ratio").and_then(|n| self.number(n, 0));
        let mut corners = Corners::default();
        for a in doc.find(n, "chamfer").into_iter().flat_map(|c| doc.args(c)) {
            match doc.raw(a) {
                "top_left" => corners.top_left = true,
                "top_right" => corners.top_right = true,
                "bottom_left" => corners.bottom_left = true,
                "bottom_right" => corners.bottom_right = true,
                _ => {}
            }
        }
        let shape = match shape {
            "circle" => PadShape::Circle,
            "rect" => PadShape::Rect,
            "oval" => PadShape::Oval,
            "trapezoid" => PadShape::Trapezoid {
                delta: doc.find(n, "rect_delta").map_or(Pt::default(), |d| self.point(d)),
            },
            "roundrect" => {
                let radius_ratio = radius_ratio.unwrap_or(0.25).clamp(0.0, 0.5);
                if corners.any() {
                    let chamfer_ratio = chamfer_ratio.unwrap_or(0.2).clamp(0.0, 0.5);
                    PadShape::ChamferedRect { radius_ratio, chamfer_ratio, corners }
                } else {
                    PadShape::RoundRect { radius_ratio }
                }
            }
            "custom" => {
                let anchor = doc
                    .find(n, "options")
                    .and_then(|o| doc.find(o, "anchor"))
                    .map_or("", |a| self.word(a, 0));
                let mut shapes = Vec::new();
                for p in doc.find(n, "primitives").into_iter().flat_map(|p| doc.args(p)) {
                    // `gr_bbox` and `gr_vector` are hints for text and thermal spokes, not copper.
                    if !matches!(doc.head(p), Some("gr_bbox" | "gr_vector")) {
                        shapes.extend(self.shape(p, None));
                    }
                }
                PadShape::Custom { round_anchor: anchor != "rect", shapes }
            }
            "" if inherit.is_some() => inherit.map_or(PadShape::Rect, |i| i.shape.clone()),
            other => {
                self.warn(n, format!("unknown pad shape '{other}'"));
                PadShape::Rect
            }
        };
        let mut size = match doc.find(n, "size") {
            Some(s) => self.point(s),
            None => inherit.map_or(Pt::default(), |i| i.size),
        };
        if size.x <= 0 || size.y <= 0 {
            // As in KiCad, so that nothing downstream has to deal with pads of no size.
            size = pt(1000, 1000);
        }
        let offset = doc.find(n, "offset").map_or(Pt::default(), |o| self.point(o));
        PadCopper { shape, size, offset }
    }

    fn pad_stack(&mut self, n: NodeId, front: PadCopper) -> PadStack {
        let doc = self.doc;
        let mode = doc.find(n, "mode").map_or("", |m| self.word(m, 0));
        let mut layers = Vec::new();
        for l in doc.find_all(n, "layer") {
            let name = self.text(l, 0);
            let shape = doc.find(l, "shape").map_or("", |s| self.word(s, 0));
            layers.push((name, self.pad_copper(l, shape, Some(&front))));
        }
        if mode == "front_inner_back" {
            let mut take = |name: &str| {
                let i = layers.iter().position(|(n, _)| n == name)?;
                Some(layers.swap_remove(i).1)
            };
            let inner = take("Inner").unwrap_or_else(|| front.clone());
            let back = take("B.Cu").unwrap_or_else(|| front.clone());
            return PadStack::FrontInnerBack { front, inner, back };
        }
        let mut all = vec![(Layer::F_CU, front)];
        for (name, copper) in layers {
            let layer = self.find_layer(n, &name);
            all.push((layer, copper));
        }
        PadStack::Custom(all)
    }

    pub fn track(&mut self, node: NodeId) -> Option<Track> {
        let doc = self.doc;
        let (Some(start), Some(end)) = (doc.find(node, "start"), doc.find(node, "end")) else {
            self.warn(node, "a track needs a start and an end");
            return None;
        };
        let (start, end) = (self.point(start), self.point(end));
        let mid = doc.find(node, "mid").map(|m| self.point(m));
        let layers = self.any_layers(node);
        let Some(layer) = layers.iter().find(|l| l.is_copper()) else {
            self.warn(node, "a track that is not on copper was left out");
            return None;
        };
        // Three points in line have no centre: that is a straight track.
        let mid = mid.filter(|&mid| Arc { start, mid, end }.circle().is_some());
        Some(Track {
            node,
            start,
            end,
            mid,
            width: self.length(node, "width").unwrap_or(0),
            layer,
            net: self.net(node),
            locked: self.flag(node, "locked"),
            mask_opening: layers.contains(Layer::F_MASK) || layers.contains(Layer::B_MASK),
            mask_margin: self.length(node, "solder_mask_margin"),
        })
    }

    pub fn via(&mut self, node: NodeId) -> Via {
        let doc = self.doc;
        let mut via = Via::new(node);
        for a in doc.args(node) {
            match doc.raw(a) {
                "blind" => via.kind = ViaKind::Blind,
                "buried" => via.kind = ViaKind::Buried,
                "micro" => via.kind = ViaKind::Micro,
                _ => {}
            }
        }
        if let Some(at) = doc.find(node, "at") {
            via.position = self.point(at);
        }
        via.set_size(self.length(node, "size").unwrap_or(0));
        if let Some(l) = doc.find(node, "layers") {
            let (a, b) = (self.text(l, 0), self.text(l, 1));
            (via.top, via.bottom) = (self.find_layer(l, &a), self.find_layer(l, &b));
        }
        via.net = self.net(node);
        via.drill = match self.length(node, "drill") {
            Some(d) => d,
            None => self.class_drill(&via),
        };
        via.locked = self.flag(node, "locked");
        via.tented = self.front_back(node, "tenting");
        via.unconnected = self.unconnected(node);
        via.zone_layers = self.zone_layers(node);
        if let Some(stack) = doc.find(node, "padstack") {
            for l in doc.find_all(stack, "layer") {
                let name = self.text(l, 0);
                let set = match name.as_str() {
                    "Inner" => LayerSet::INNER_COPPER,
                    name => LayerSet::of(&[self.find_layer(l, name)]),
                };
                if let Some(size) = self.length(l, "size") {
                    via.sizes.push((set, size));
                }
            }
        }
        via
    }

    /// Boards up to KiCad 4 leave a via's hole to its net class.
    fn class_drill(&self, via: &Via) -> Nm {
        let doc = self.doc;
        let name = self.nets.get(via.net.0 as usize).map_or("", String::as_str);
        let has_net = |&class: &NodeId| {
            doc.find_all(class, "add_net").any(|n| self.net_name(n, 0) == name)
        };
        let classes = || doc.find_all(doc.root(), "net_class");
        let (word, usual) = match via.kind {
            ViaKind::Micro => ("uvia_drill", 100_000),
            _ => ("via_drill", 300_000),
        };
        classes()
            .find(has_net)
            .or(classes().next())
            .and_then(|class| doc.find(class, word))
            .and_then(|n| parse_mm(doc.raw(doc.arg(n, 0)?)))
            .unwrap_or(usual)
    }

    pub fn chain(&mut self, pts: NodeId) -> Chain {
        let doc = self.doc;
        let mut chain = Chain::default();
        for p in doc.args(pts) {
            match doc.head(p) {
                Some("xy") => {
                    let p = self.point(p);
                    chain.push(p);
                }
                Some("arc") => {
                    if let Some(arc) = self.arc(p) {
                        chain.push_arc(arc);
                    }
                }
                _ => self.warn(p, "expected a point or an arc"),
            }
        }
        chain
    }

    fn arc(&mut self, n: NodeId) -> Option<Arc> {
        let doc = self.doc;
        let mut get = |name| doc.find(n, name).map(|p| self.point(p));
        let arc = (|| Some(Arc { start: get("start")?, mid: get("mid")?, end: get("end")? }))();
        if arc.is_none() {
            self.warn(n, "an arc needs a start, a middle and an end");
        }
        arc
    }

    pub fn zone(&mut self, node: NodeId, fp: Option<&Transform>) -> Zone {
        let doc = self.doc;
        let layers = self.any_layers(node);
        let mut net = self.net(node);
        // The number was not always kept up to date in old files. The name wins.
        if let Some(n) = doc.find(node, "net_name") {
            let name = self.net_name(n, 0);
            if !name.is_empty() && self.nets[net.0 as usize] != name {
                net = self.intern_net(name);
            }
        }
        let min_thickness = self.length(node, "min_thickness").unwrap_or(250_000);
        let teardrop = doc.find(node, "attr").and_then(|a| doc.find(a, "teardrop"));
        let teardrop = teardrop.map(|t| match doc.find(t, "type").map(|t| self.word(t, 0)) {
            Some("track_end") => Teardrop::Track,
            _ => Teardrop::Pad,
        });
        let mut zone = Zone {
            node,
            name: doc.find(node, "name").map_or(String::new(), |n| self.text(n, 0)),
            net,
            layers,
            priority: doc
                .find(node, "priority")
                .and_then(|n| self.word(n, 0).parse().ok())
                .unwrap_or(0),
            min_thickness,
            clearance: doc
                .find(node, "connect_pads")
                .and_then(|n| self.length(n, "clearance"))
                .unwrap_or(MM / 2),
            outline: Vec::new(),
            fills: Vec::new(),
            keepout: None,
            fill_pen: 0,
            pour: Pour::Solid,
            corners: ZoneCorners::Sharp,
            islands: Islands::Remove,
            teardrop,
            pattern_offsets: self.pattern_offsets(node),
        };
        if let Some(fill) = doc.find(node, "fill") {
            self.fill_settings(fill, &mut zone);
        }
        for n in doc.args(node) {
            match doc.head(n) {
                Some("polygon") => {
                    let Some(pts) = doc.find(n, "pts") else { continue };
                    let mut chain = self.chain(pts);
                    // Older footprints stored these on the board, newer ones in the footprint.
                    // KiCad moves the old ones there and back, and rounds twice.
                    if let Some(fp) = fp {
                        if self.version < since::LIB_FRAME_ZONES {
                            chain.map(|p| fp.invert(p));
                        }
                        chain.transform(fp);
                    }
                    zone.outline.push(chain);
                }
                Some("filled_polygon") => {
                    let layer = self.layer(n).or(layers.iter().next()).unwrap_or(Layer::RESCUE);
                    let island = self.flag(n, "island");
                    if let Some(pts) = doc.find(n, "pts") {
                        let outline = self.chain(pts);
                        zone.fills.push(ZoneFill { layer, island, outline });
                    }
                }
                Some("keepout") => {
                    let forbids = |name| {
                        doc.find(n, name).is_some_and(|k| self.word(k, 0) == "not_allowed")
                    };
                    zone.keepout = Some(Keepout {
                        tracks: forbids("tracks"),
                        vias: forbids("vias"),
                        pads: forbids("pads"),
                        copper: forbids("copperpour"),
                        footprints: forbids("footprints"),
                    });
                }
                _ => {}
            }
        }
        if doc.find(node, "placement").is_some() && zone.keepout.is_none() {
            // What KiCad's rule areas forbid unless they say otherwise.
            let copper = false;
            zone.keepout = Some(Keepout { tracks: true, vias: true, pads: true, copper, footprints: false });
        }
        let pen = self.version < since::NO_FILL_PEN
            && doc.find(node, "filled_areas_thickness").is_none_or(|n| self.word(n, 0) != "no");
        if pen && zone.keepout.is_none() {
            zone.fill_pen = min_thickness;
        }
        if zone.keepout.is_some() || !layers.iter().any(Layer::is_copper) {
            zone.net = NetId::NONE;
        }
        if zone.keepout.is_some() {
            zone.clearance = 0;
        }
        zone
    }

    fn pattern_offsets(&mut self, node: NodeId) -> Vec<(Layer, Pt)> {
        let doc = self.doc;
        let mut offsets: Vec<(Layer, Pt)> = Vec::new();
        for n in doc.find_all(node, "property") {
            let at = doc.find(n, "hatch_position").and_then(|p| doc.find(p, "xy"));
            if let (Some(layer), Some(at)) = (self.layer(n), at)
                && !offsets.iter().any(|(l, _)| *l == layer)
            {
                offsets.push((layer, self.point(at)));
            }
        }
        offsets
    }

    fn fill_settings(&mut self, fill: NodeId, zone: &mut Zone) {
        let doc = self.doc;
        let word = |head| doc.find(fill, head).map(|n| doc.arg(n, 0).map_or("", |a| doc.raw(a)));
        let number = |r: &Reader, head, usual| doc.find(fill, head).and_then(|n| r.number(n, 0)).unwrap_or(usual);
        zone.pour = match word("mode") {
            Some("hatch") => Pour::Hatch(Hatch {
                line_width: self.length(fill, "hatch_thickness").unwrap_or(MM),
                gap: self.length(fill, "hatch_gap").unwrap_or(3 * MM / 2),
                angle: Angle(number(self, "hatch_orientation", 0.0)),
                smoothing: number(self, "hatch_smoothing_level", 0.0) as u32,
                smoothing_ratio: number(self, "hatch_smoothing_value", 0.1),
                min_hole_ratio: number(self, "hatch_min_hole_area", 0.15),
            }),
            Some("thieving") => Pour::Thieving(self.thieving(doc.find(fill, "thieving"))),
            _ => Pour::Solid,
        };
        let radius = self.length(fill, "radius").unwrap_or(0);
        zone.corners = match word("smoothing") {
            Some("chamfer") => ZoneCorners::Cut(radius),
            Some("fillet") => ZoneCorners::Round(radius),
            _ => ZoneCorners::Sharp,
        };
        zone.islands = match word("island_removal_mode") {
            Some("1") => Islands::Keep,
            Some("2") => {
                // Millimetres stand for square ones here.
                let area = self.length(fill, "island_area_min").unwrap_or(10 * MM);
                Islands::RemoveBelow(area as f64 * MM as f64)
            }
            _ => Islands::Remove,
        };
    }

    fn thieving(&mut self, node: Option<NodeId>) -> Thieving {
        let mut out = Thieving {
            pattern: ThievingPattern::Dots,
            size: MM / 2,
            gap: MM,
            line_width: 3 * MM / 10,
            stagger: false,
            angle: Angle::ZERO,
        };
        let Some(node) = node else { return out };
        let mut size = |head, usual| self.length(node, head).filter(|&v| v > 0).unwrap_or(usual);
        out.size = size("size", out.size);
        out.gap = size("gap", out.gap);
        out.line_width = size("width", out.line_width);
        out.pattern = match self.doc.find(node, "type").map(|n| self.word(n, 0)) {
            Some("squares") => ThievingPattern::Squares,
            Some("hatch") => ThievingPattern::Lines,
            _ => ThievingPattern::Dots,
        };
        out.stagger = self.flag(node, "stagger");
        let angle = self.doc.find(node, "orientation").and_then(|n| self.number(n, 0));
        out.angle = Angle(angle.unwrap_or(0.0));
        out
    }

    /// Any `gr_*` or `fp_*` drawing. `None` if it is of a kind this reader does not know.
    pub fn shape(&mut self, node: NodeId, fp: Option<&Transform>) -> Option<Shape> {
        let doc = self.doc;
        let kind = doc.head(node)?.split_once('_')?.1;
        let mut get = |name| doc.find(node, name).map(|p| self.point(p));
        let geometry = match kind {
            "line" | "vector" => Geometry::Line(get("start")?, get("end")?),
            "rect" | "bbox" => {
                let (a, b) = (get("start")?, get("end")?);
                let radius = self.length(node, "radius").unwrap_or(0);
                Geometry::Rect { a, b, radius, angle: Angle::ZERO }
            }
            "circle" => {
                let (center, edge) = (get("center")?, get("end")?);
                Geometry::Circle { center, radius: round(center.distance(edge)) }
            }
            "arc" => match (get("start")?, get("end")?, get("mid")) {
                (start, end, Some(mid)) => Geometry::Arc(Arc { start, mid, end }),
                // KiCad 5 and older: the centre, the start and an angle, clockwise on screen.
                (center, start, None) => {
                    let sweep = doc.find(node, "angle").and_then(|n| self.number(n, 0))?;
                    Geometry::Arc(arc_around(center, start, sweep))
                }
            },
            "poly" => {
                let pts = doc.find(node, "pts")?;
                Geometry::Polygon(self.chain(pts))
            }
            "curve" => {
                let pts = doc.find(node, "pts")?;
                let c = self.chain(pts);
                Geometry::Bezier(c.points().get(..4)?.try_into().ok()?)
            }
            "ellipse" | "ellipse_arc" => {
                let center = get("center")?;
                let major = self.length(node, "major_radius")?;
                let minor = self.length(node, "minor_radius")?;
                let angle = |name| doc.find(node, name).and_then(|n| self.number(n, 0)).map(Angle);
                let rotation = angle("rotation_angle").unwrap_or_default();
                let arc = (kind == "ellipse_arc")
                    .then(|| Some((angle("start_angle")?, angle("end_angle")?)))
                    .flatten();
                Geometry::Ellipse { center, major, minor, rotation, arc }
            }
            _ => return None,
        };

        let (width, style) = self.stroke(node);
        let mut width = width.unwrap_or(0);
        let layers = self.any_layers(node);
        let fill = match doc.find(node, "fill") {
            Some(f) => {
                // `(fill yes)`, `(fill solid)` or, for a while, `(fill (type solid))`.
                let word = doc.find(f, "type").map_or_else(|| self.word(f, 0), |t| self.word(t, 0));
                match word {
                    "yes" | "solid" => Fill::Solid,
                    "hatch" => Fill::Hatch,
                    "reverse_hatch" => Fill::ReverseHatch,
                    "cross_hatch" => Fill::CrossHatch,
                    _ => Fill::None,
                }
            }
            // Before fills were written, polygons were filled and so was anything without a line.
            None => match geometry {
                Geometry::Polygon(_) if !layers.contains(Layer::EDGE) => Fill::Solid,
                Geometry::Rect { .. } | Geometry::Circle { .. } if width == 0 => Fill::Solid,
                _ => Fill::None,
            },
        };
        if width <= 0 && fill == Fill::None {
            width = DEFAULT_LINE_WIDTH;
        }
        let (geometry, width) = match fp {
            Some(fp) => (place(geometry, fp), fp.apply_length(width)),
            None => (geometry, width),
        };
        Some(Shape {
            node,
            geometry,
            width,
            style,
            fill,
            layers,
            net: self.net(node),
            locked: self.flag(node, "locked"),
            mask_margin: self.length(node, "solder_mask_margin"),
            ends: ["start_shape", "end_shape"].map(|name| self.line_end(node, name)),
        })
    }

    fn line_end(&mut self, node: NodeId, name: &str) -> Option<LineEnd> {
        let n = self.doc.find(node, name)?;
        let shape = match self.word(n, 0) {
            "arrow" => EndShape::Arrow,
            "arrow_open" => EndShape::OpenArrow,
            "circle" => EndShape::Circle,
            "square" => EndShape::Square,
            _ => return None,
        };
        Some(LineEnd {
            shape,
            length: self.length(n, "length").unwrap_or(0),
            width: self.length(n, "width").unwrap_or(0),
            pen: self.doc.find(n, "stroke").and_then(|s| self.length(s, "width")).unwrap_or(0),
        })
    }

    pub fn target(&mut self, node: NodeId) -> Option<Target> {
        let doc = self.doc;
        let at = doc.find(node, "at")?;
        Some(Target {
            node,
            position: self.point(at),
            size: self.length(node, "size").unwrap_or(0),
            width: self.length(node, "width").unwrap_or(0),
            layer: self.any_layers(node).iter().next()?,
            diagonal: self.word(node, 0) == "x",
        })
    }

    /// Width and style from `(stroke ...)`, or an older `(width ...)`.
    pub fn stroke(&mut self, node: NodeId) -> (Option<Nm>, LineStyle) {
        let stroke = self.doc.find(node, "stroke");
        let width = self.length(stroke.unwrap_or(node), "width");
        let kind = stroke.and_then(|s| self.doc.find(s, "type"));
        let style = match kind.map(|t| self.word(t, 0)) {
            Some("dash") => LineStyle::Dash,
            Some("dot") => LineStyle::Dot,
            Some("dash_dot") => LineStyle::DashDot,
            Some("dash_dot_dot") => LineStyle::DashDotDot,
            _ => LineStyle::Solid,
        };
        (width, style)
    }

    /// `gr_text`, `fp_text` or `property`.
    pub fn text_item(&mut self, node: NodeId, fp: Option<&Transform>) -> Text {
        let doc = self.doc;
        let head = doc.head(node).unwrap_or("");
        let args: Vec<NodeId> = doc
            .args(node)
            .take_while(|&a| doc.kind(a) != Kind::List)
            // An old, bare `locked` can stand before the text.
            .filter(|&a| !(doc.kind(a) == Kind::Atom && doc.raw(a) == "locked"))
            .collect();
        let value = |i: usize| args.get(i).map_or(String::new(), |&a| doc.text(a).into_owned());
        let (field, text) = match head {
            "property" => (Some(value(0)), value(1)),
            "fp_text" => match value(0).as_str() {
                "reference" => (Some("Reference".to_owned()), value(1)),
                "value" => (Some("Value".to_owned()), value(1)),
                _ => (None, value(1)),
            },
            _ => (None, value(0)),
        };
        let text = text.replace("%V", "${VALUE}").replace("%R", "${REFERENCE}");

        let at = doc.find(node, "at");
        let position = at.map_or(Pt::default(), |n| self.point(n));
        let position = match fp {
            Some(fp) if self.version < since::LIB_FRAME_ZONES => old_text_position(fp, position),
            Some(fp) => fp.apply(position),
            None => position,
        };
        let layer_node = doc.find(node, "layer");
        let mut t = Text {
            node,
            field,
            text,
            position,
            angle: Angle(at.and_then(|n| self.number(n, 2)).unwrap_or(0.0)),
            keep_upright: fp.is_some()
                && !self.flag(node, "unlocked")
                && !at.is_some_and(|n| self.flag(n, "unlocked")),
            layer: self.layer(node).unwrap_or(Layer::F_SILK),
            visible: fp.is_none() || !self.flag(node, "hide"),
            knockout: layer_node.is_some_and(|n| self.flag(n, "knockout")),
            size: pt(DEFAULT_TEXT_SIZE, DEFAULT_TEXT_SIZE),
            thickness: None,
            bold: false,
            italic: false,
            mirror: false,
            h_align: HAlign::Center,
            v_align: VAlign::Center,
            line_spacing: 1.0,
            font: None,
            drawn: Vec::new(),
        };
        self.text_style(node, fp, &mut t);
        t
    }

    /// Reads font, alignment and drawn letters, which all kinds of text share.
    pub fn text_style(&mut self, node: NodeId, fp: Option<&Transform>, t: &mut Text) {
        let doc = self.doc;
        for p in doc.find(node, "render_cache").into_iter().flat_map(|c| doc.find_all(c, "polygon")) {
            t.drawn.push(doc.find_all(p, "pts").map(|pts| self.chain(pts)).collect());
        }
        let Some(effects) = doc.find(node, "effects") else { return };
        if self.version <= since::LAST_TILDE_PAIRS {
            t.text = ecad_sexpr::markup::modern_overbars(&t.text);
        }
        // Centred text says nothing about its alignment.
        (t.h_align, t.v_align) = (HAlign::Center, VAlign::Center);
        if fp.is_some() && self.flag(effects, "hide") {
            t.visible = false;
        }
        if let Some(font) = doc.find(effects, "font") {
            if let Some(s) = doc.find(font, "size") {
                // The file has height first.
                let s = self.point(s);
                t.size = pt(s.y, s.x);
            }
            t.thickness = self.length(font, "thickness").filter(|&w| w > 0);
            t.bold = self.flag(font, "bold");
            t.italic = self.flag(font, "italic");
            t.font = doc.find(font, "face").map(|f| self.text(f, 0));
            if let Some(s) = doc.find(font, "line_spacing").and_then(|n| self.number(n, 0)) {
                t.line_spacing = s;
            }
        }
        if t.bold && t.font.is_none() && self.version < since::REGULAR_WIDTH {
            t.thickness = t.thickness.map(|w| round(w as f64 / 1.6).max(2));
        }
        for j in doc.find(effects, "justify").into_iter().flat_map(|j| doc.args(j)) {
            match doc.raw(j) {
                "left" => t.h_align = HAlign::Left,
                "right" => t.h_align = HAlign::Right,
                "top" => t.v_align = VAlign::Top,
                "bottom" => t.v_align = VAlign::Bottom,
                "mirror" => t.mirror = true,
                _ => {}
            }
        }
        if let Some(fp) = fp.filter(|fp| !fp.has_unit_scale()) {
            t.size = pt(fp.apply_length(t.size.x), fp.apply_length(t.size.y));
            t.thickness = t.thickness.map(|w| fp.apply_length(w));
        }
    }
}

/// Where KiCad puts a footprint's text from an older file. It goes from the board to the footprint
/// and back several times, and rounds each time.
fn old_text_position(fp: &Transform, p: Pt) -> Pt {
    let turned = fp.apply(fp.invert(p)).rotated(fp.rotate);
    let moved = fp.apply(fp.invert(turned)) + fp.translate;
    fp.apply(fp.invert(moved))
}

/// Moves a footprint's drawing onto the board.
fn place(g: Geometry, fp: &Transform) -> Geometry {
    let quarter = fp.rotate.normalized().0 % 90.0 == 0.0;
    match g {
        Geometry::Line(a, b) => Geometry::Line(fp.apply(a), fp.apply(b)),
        // At a quarter turn a rectangle still lines up with the axes.
        Geometry::Rect { a, b, radius, .. } if quarter => Geometry::Rect {
            a: fp.apply(a),
            b: fp.apply(b),
            radius: fp.apply_length(radius),
            angle: Angle::ZERO,
        },
        Geometry::Rect { a, b, radius, .. } => {
            let flat = Transform { rotate: Angle::ZERO, translate: Pt::default(), ..*fp };
            let (corner, size) = (fp.apply(a), flat.apply(b) - flat.apply(a));
            Geometry::Rect {
                a: corner,
                b: corner + size,
                radius: fp.apply_length(radius),
                angle: fp.rotate,
            }
        }
        Geometry::Circle { center, radius } => {
            Geometry::Circle { center: fp.apply(center), radius: fp.apply_length(radius) }
        }
        Geometry::Arc(a) => Geometry::Arc(Arc {
            start: fp.apply(a.start),
            mid: fp.apply(a.mid),
            end: fp.apply(a.end),
        }),
        Geometry::Polygon(mut c) => {
            c.transform(fp);
            Geometry::Polygon(c)
        }
        Geometry::Bezier(p) => Geometry::Bezier(p.map(|p| fp.apply(p))),
        Geometry::Ellipse { center, major, minor, rotation, arc } => Geometry::Ellipse {
            center: fp.apply(center),
            major: fp.apply_length(major),
            minor: fp.apply_length(minor),
            // This angle counts the other way round.
            rotation: rotation - fp.rotate,
            arc,
        },
    }
}

// Lengths above are written in nanometres for speed of reading. Keep them honest.

/// An arc by its centre, where it starts, and how far it goes, clockwise on screen.
pub(crate) fn arc_around(center: Pt, start: Pt, sweep: f64) -> Arc {
    let turned = |p: Pt, by: f64| (p - center).vec().rotated(Angle(-by)).round() + center;
    let end = turned(start, sweep);
    // KiCad finds the middle from the rounded ends, clockwise.
    let (from, to) = if sweep < 0.0 { (end, start) } else { (start, end) };
    let at = |p: Pt| ((p - center).y as f64).atan2((p - center).x as f64).to_degrees();
    let whole = (at(to) - at(from)).rem_euclid(360.0);
    let mid = turned(from, if whole == 0.0 { 180.0 } else { whole / 2.0 });
    Arc { start, mid, end }
}
