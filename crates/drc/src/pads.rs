//! Footprints and pads that cannot be made as described, or that hardly anyone wants like that.

use crate::Kind;
use crate::report::Report;
use crate::site::Site;
use ecad_board::{Fill, Footprint, Layer, LayerSet, Pad, PadCopper, PadKind, PadShape, PadStack};
use ecad_finding::Finding;
use ecad_geom::{Nm, pt, round};
use ecad_poly::{Fit, oval};
use ecad_rules::Item;
use ecad_shape::item::{drawing, hole, pad_copper};
use ecad_shape::polygon::Curves;
use ecad_shape::Shape;

/// KiCad can't work with holes that are not larger than this.
const TINY_HOLE: Nm = 4;
const OUTER: LayerSet = LayerSet::of(&[Layer::F_CU, Layer::B_CU]);
const TECH: LayerSet = LayerSet::of(&[Layer::F_MASK, Layer::B_MASK, Layer::F_PASTE, Layer::B_PASTE]);

pub(crate) fn footprints(site: &Site) -> Vec<Finding<Kind>> {
    let all: Vec<&Footprint> = site.board.footprints.iter().collect();
    site.each(&all, |report, &f| {
        let item = Item::Footprint(f);
        let (at, layer) = (f.transform.translate, Some(f.side));
        if let Some(words) = wrong_type(site, f) {
            report.add(Kind::FootprintTypeMismatch, None, &words, at, layer, &[item]);
        }
        if !f.transform.has_unit_scale() && !f.pads.is_empty() {
            report.add(Kind::FootprintScaledWithPads, None, "", at, layer, &[item]);
        }
        for words in unclear_ties(site, f) {
            report.add(Kind::Footprint, None, &words, at, layer, &[item]);
        }
    })
}

/// Whether the footprint calls itself something else than what its pads look like.
fn wrong_type(site: &Site, f: &Footprint) -> Option<String> {
    // Pads that do not belong to the part's pins.
    let others = ["fiducial_glob", "fiducial_loc", "heatsink", "castellated", "mechanical"];
    let is_pin = |p: &&Pad| !others.contains(&purpose(site, Item::Pad(f, p)).as_str());
    let is_flat = |p: &Pad| p.kind == PadKind::Smd && p.layers.iter().any(Layer::is_copper);
    let looks = match () {
        _ if f.pads.iter().filter(is_pin).any(|p| p.kind == PadKind::ThroughHole) => "Through hole",
        _ if f.pads.iter().filter(is_pin).any(is_flat) => "SMD",
        _ => return None,
    };
    // Before KiCad 6 only parts without holes said what they are.
    let is_old = || site.board.version < 20200826 && f.attributes.is_empty();
    let is = match () {
        _ if f.has_attribute("smd") => "SMD",
        _ if f.has_attribute("through_hole") || is_old() => "Through hole",
        _ => return None,
    };
    (looks != is).then(|| format!("(expected '{looks}'; actual '{is}')"))
}

/// What is wrong with the groups of pads that a net tie joins.
fn unclear_ties(site: &Site, f: &Footprint) -> Vec<String> {
    let groups = site.rules.net_ties(f);
    let (mut told, mut found): (Vec<&str>, Vec<String>) = Default::default();
    for (i, number) in groups.iter().enumerate().flat_map(|(i, g)| g.iter().map(move |n| (i, n))) {
        let words = if !f.pads.iter().any(|p| p.number == *number) {
            format!("(net-tie pad group contains unknown pad number {number})")
        } else if groups[..i].iter().any(|g| g.contains(number)) {
            format!("(pad {number} appears in more than one net-tie pad group)")
        } else {
            continue;
        };
        // Once for each pad is enough.
        if !told.contains(&number.as_str()) {
            told.push(number);
            found.push(words);
        }
    }
    found
}

/// What a pad is made for, such as `heatsink`. Empty for most.
fn purpose(site: &Site, pad: Item) -> String {
    let word = site.purpose(pad).unwrap_or_default();
    word.strip_prefix("pad_prop_").unwrap_or_default().to_owned()
}

pub(crate) fn pads(site: &Site) -> Vec<Finding<Kind>> {
    site.each(&site.pads(), |report, &item| {
        let Item::Pad(_, pad) = item else { return };
        let mut one = OnePad { report, item, pad };
        match &pad.stack {
            PadStack::Same(c) => one.check_copper(c),
            PadStack::FrontInnerBack { front, inner, back } => {
                [front, inner, back].into_iter().for_each(|c| one.check_copper(c));
            }
            PadStack::Custom(all) => all.iter().for_each(|(_, c)| one.check_copper(c)),
        }
        one.check_purpose();
        one.check_layers();
    })
}

struct OnePad<'r, 's, 'a> {
    report: &'r mut Report<'s, 'a>,
    item: Item<'a>,
    pad: &'a Pad,
}

impl OnePad<'_, '_, '_> {
    fn add(&mut self, kind: Kind, words: &str) {
        let layer = self.item.main_layer(self.report.site.board);
        let detail = if words.is_empty() { String::new() } else { format!("({words})") };
        self.report.add(kind, None, &detail, self.pad.position, layer, &[self.item]);
    }

    fn invalid(&mut self, words: &str) {
        self.add(Kind::PadstackInvalid, words);
    }

    fn odd(&mut self, words: &str) {
        self.add(Kind::Padstack, words);
    }

    /// The pad's copper on one or more layers.
    fn check_copper(&mut self, c: &PadCopper) {
        let (site, p) = (self.report.site, self.pad);
        let max_error = site.setup.max_error;
        let is_custom = matches!(c.shape, PadShape::Custom { .. });
        let is_circle = matches!(c.shape, PadShape::Circle);
        if !is_custom && (c.size.x <= 0 || c.size.y <= 0 && !is_circle) {
            self.invalid("Pad must have a positive size");
        }
        if p.layers.iter().any(Layer::is_copper) && !self.has_no_hole() {
            self.check_hole(c, max_error);
        }
        if p.clearance.is_some_and(|c| c < 0) {
            self.odd("negative local clearance values have no effect");
        }
        let size = if is_custom {
            let (width, height) = Shape::Group(pad_copper(p, c, max_error)).bounds().size();
            pt(width as Nm, height as Nm)
        } else if is_circle {
            pt(c.size.x, c.size.x)
        } else {
            c.size
        };
        if let Some(margin) = p.margins.mask.filter(|m| *m < 0).map(i32::abs) {
            let is_wide = |(width, height): (i64, i64)| width >= margin.into() && height >= margin.into();
            let drawing = |s: &ecad_board::Shape| {
                Shape::Group(drawing(&s.geometry, s.width, s.fill != Fill::None, max_error))
            };
            match &c.shape {
                PadShape::Custom { shapes, .. } if shapes.iter().any(|s| !is_wide(drawing(s).bounds().size())) => {
                    self.odd(
                        "negative solder mask clearance is larger than some shape primitives; \
                         results may be surprising",
                    );
                }
                PadShape::Custom { .. } => {}
                _ if !is_wide((size.x.into(), size.y.into())) => self.odd(
                    "negative solder mask clearance is larger than pad; no solder mask will be generated",
                ),
                _ => {}
            }
        }
        let (paste, ratio) = (p.margins.paste.unwrap_or(0), p.margins.paste_ratio.unwrap_or(0.0));
        if [size.x, size.y].iter().any(|&s| s + paste + round(f64::from(s) * ratio) <= 0) {
            self.odd("negative solder paste margin is larger than pad; no solder paste mask will be generated");
        }
        self.check_form(c, max_error);
    }

    fn check_form(&mut self, c: &PadCopper, max_error: Nm) {
        match &c.shape {
            PadShape::RoundRect { radius_ratio } if *radius_ratio < 0.0 => {
                self.invalid("negative corner radius is not allowed");
            }
            PadShape::ChamferedRect { chamfer_ratio, .. } if *chamfer_ratio < 0.0 => {
                self.invalid("negative corner chamfer is not allowed");
            }
            PadShape::Trapezoid { delta } if delta.x.abs() > c.size.y || delta.y.abs() > c.size.x => {
                self.invalid("trapezoid delta is too large");
            }
            PadShape::Custom { .. } => {
                let joined = Curves { max_error, fit: Fit::Inside }.merged(c);
                if joined.polygons.len() > 1 {
                    self.invalid("custom pad shape must resolve to a single polygon");
                }
            }
            _ => {}
        }
    }

    fn check_hole(&mut self, c: &PadCopper, max_error: Nm) {
        let Some(size) = self.pad.drill.map(|d| if d.slot { d.size } else { pt(d.size.x, d.size.x) }) else {
            return;
        };
        if size.x <= TINY_HOLE || size.y <= TINY_HOLE {
            self.invalid("PTH pad hole size must be larger than 0.000004 mm");
        }
        let mut copper = Curves { max_error, fit: Fit::Inside }.pad(self.pad, c, 0);
        if self.pad.kind != PadKind::ThroughHole {
            if !copper.contains(self.pad.position) {
                self.odd("pad hole not inside pad shape");
            }
        } else if let Some((line, width)) = hole(self.item) {
            copper.subtract(&oval(line.a, line.b, width, max_error, Fit::Outside));
            if copper.is_empty() {
                self.odd("PTH pad hole leaves no copper");
            }
        }
    }

    /// Whether the file says that there is no hole. We take plated holes without a size as tiny ones.
    fn has_no_hole(&self) -> bool {
        let doc = &self.report.site.board.doc;
        let size = doc.find(self.pad.node, "drill").and_then(|d| doc.arg(d, 0));
        self.pad.drill.is_none() || size.is_some_and(|s| doc.raw(s).parse() == Ok(0.0))
    }

    /// Pads that are made for something that this kind of pad can't be.
    fn check_purpose(&mut self) {
        let p = self.pad;
        let is_bare = p.kind == PadKind::Mechanical;
        let is_plated = p.kind == PadKind::ThroughHole;
        let is_round = p.drill.is_some_and(|d| !d.slot || d.size.x == d.size.y);
        let words = match purpose(self.report.site, self.item).as_str() {
            "fiducial_glob" | "fiducial_loc" if is_bare => "'fiducial' pads are normally plated",
            "testpoint" if is_bare => "'testpoint' pads are normally plated",
            "heatsink" if is_bare => "'heatsink' pads are normally plated",
            "castellated" if !is_plated => "'castellated' pads are normally PTH",
            "bga" if p.kind != PadKind::Smd => "'BGA' property is for SMD pads",
            "mechanical" if !is_plated => "'mechanical' pads are normally PTH",
            "pressfit" if !is_plated || !is_round => "'press-fit' pads are normally PTH with round holes",
            _ => return,
        };
        self.odd(words);
    }

    /// Whether the pad's layers fit to its kind.
    fn check_layers(&mut self) {
        let p = self.pad;
        let has = |l: Layer| p.layers.contains(l);
        let copper = p.layers & LayerSet::ALL_COPPER;
        let has_outer = !(copper & OUTER).is_empty();
        if !has_outer && p.kind == PadKind::ThroughHole && !self.has_no_hole() {
            self.odd("plated through holes normally have a copper pad on at least one outer layer");
        }
        let name = match p.kind {
            PadKind::ThroughHole | PadKind::Mechanical => {
                if self.has_no_hole() {
                    self.add(Kind::ThroughHolePadWithoutHole, "");
                }
                return;
            }
            PadKind::Smd => "SMD",
            PadKind::Connector => "Connector",
            PadKind::NonComponent => "Non-component",
        };
        let is_own_copper = p.kind == PadKind::NonComponent;
        if p.kind == PadKind::Connector && (has(Layer::F_PASTE) || has(Layer::B_PASTE)) {
            self.odd("connector pads normally have no solder paste; use a SMD pad instead");
        }
        if copper.is_empty() {
            if is_own_copper {
                self.invalid(&format!("{name} pad has no copper layers"));
            }
            return;
        }
        if copper.len() > 1 {
            self.odd(&format!("{name} pad has more than one copper layer"));
        }
        if !has_outer && !is_own_copper {
            self.odd(&format!("{name} pad has no outer layers"));
        }
        if !has_outer && is_own_copper && !(p.layers & TECH).is_empty() {
            self.invalid(&format!("{name} pad on an inner layer cannot have mask or paste layers"));
        }
        for (what, front, back) in
            [("mask", Layer::F_MASK, Layer::B_MASK), ("paste", Layer::F_PASTE, Layer::B_PASTE)]
        {
            if has(Layer::F_CU) && has(back) || has(Layer::B_CU) && has(front) {
                self.odd(&format!("{name} pad has copper and {what} layers on different sides of the board"));
            }
        }
        if is_own_copper && !(copper & LayerSet::INNER_COPPER).is_empty() && !self.has_own_layers() {
            self.odd(&format!("{name} pad on inner layers requires a custom footprint stackup"));
        }
    }

    /// Whether the pad's footprint is made for a certain number of copper layers.
    fn has_own_layers(&self) -> bool {
        let Item::Pad(f, _) = self.item else { return false };
        self.report.site.board.doc.find(f.node, "stackup").is_some()
    }
}
