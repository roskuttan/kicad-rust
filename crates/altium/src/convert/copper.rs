use super::joined::Loose;
use super::zones::KeepoutShape;
use super::{Converter, Owner};
use crate::records::{self, Forbids, Head, Region, RegionKind, StackMode, layer};
use crate::shapes::{self, arc_geometry, arc_pieces, sweep};
use ecad_geom::{Angle, Chain, Geometry, LineStyle, Nm, Pt, pt};
use ecad_import::board::*;
use ecad_import::{Level, map_chain, map_geometry, outline};
use ecad_poly::PolySet;

/// Lines without a width would not be seen.
const THINNEST: Nm = 10_000;

/// Tracks shorter than this are only a dot. Some are a few nanometres long from rounding.
const DOT: f64 = 1_000.0;

/// Where a primitive goes, by its layer and marks.
enum Role {
    /// Part of the copper of the polygon with this number.
    Poured(usize),
    Keepout(Forbids),
    Nothing,
    Plain,
}

impl Converter<'_> {
    fn role(&self, h: &Head, forbids: Forbids) -> Role {
        if h.is_outline() {
            return Role::Nothing;
        }
        if let Some(p) = h.polygon.filter(|p| *p < self.polygons.len()) {
            return Role::Poured(p);
        }
        if h.layer == layer::KEEP_OUT || h.keepout() {
            // Without anything ticked it keeps out everything.
            return Role::Keepout(if forbids.0 == 0 { Forbids::ALL } else { forbids });
        }
        if self.layers.is_plane(h.layer) {
            // Planes are drawn as what is not there.
            return Role::Keepout(Forbids::COPPER);
        }
        Role::Plain
    }

    pub fn draw(&mut self, owner: Owner, d: Drawing) {
        match owner {
            Owner::Board => self.board.drawings.push(d),
            Owner::Part(i) => self.board.footprints[i].drawings.push(d),
        }
    }

    /// The same drawing as seen from its owner.
    pub fn placed(&self, owner: Owner, g: &Geometry) -> Geometry {
        let Owner::Part(i) = owner else { return g.clone() };
        let f = &self.board.footprints[i];
        let to = |p: Pt| f.local(p);
        match g {
            Geometry::Rect { a, b, .. } if f.angle.0 % 90.0 != 0.0 => {
                let corners = vec![*a, pt(b.x, a.y), *b, pt(a.x, b.y)];
                Geometry::Polygon(map_chain(&Chain::from_points(corners), &to))
            }
            g => map_geometry(g, &to),
        }
    }

    fn keepout(&mut self, h: &Head, owner: Owner, forbids: Forbids, mut area: PolySet) {
        let layers = if matches!(h.layer, layer::KEEP_OUT | layer::MULTI) {
            LayerSet::ALL_COPPER
        } else {
            match self.layers.get(h.layer) {
                Some(l) if l.is_copper() => LayerSet::of(&[l]),
                // On other layers it means nothing to us.
                _ => return,
            }
        };
        if let Owner::Part(i) = owner {
            let f = &self.board.footprints[i];
            area.map(|p| f.local(p));
        }
        self.keepouts.push(KeepoutShape { owner, layers, forbids, area });
    }

    /// A line of some width that is not a track.
    fn line(
        &mut self,
        h: &Head,
        owner: Owner,
        g: &Geometry,
        width: Nm,
        openings: (Option<Nm>, Option<Nm>),
    ) {
        let width = width.max(THINNEST);
        let net = self.net(h.net);
        for l in self.layers_of(h.layer, "Lines") {
            let here = self.placed(owner, g);
            let area = || outline::stroke(&here, width);
            self.draw_or_join(h, owner, net, area, Drawing::line(here.clone(), width, l));
        }
        self.line_openings(h, owner, g, width, openings);
    }

    /// The openings of the solder mask and the paste stencil over a line.
    fn line_openings(
        &mut self,
        h: &Head,
        owner: Owner,
        g: &Geometry,
        width: Nm,
        openings: (Option<Nm>, Option<Nm>),
    ) {
        if openings == (None, None) {
            return;
        }
        for l in self.layers_of(h.layer, "Lines") {
            for (opening, target) in open_layers(l, openings) {
                let width = width as i64 + 2 * opening as i64;
                if width > 0 {
                    let here = self.placed(owner, g);
                    self.draw(owner, Drawing::line(here, width as Nm, target));
                }
            }
        }
    }

    /// Copper of parts waits until all pads are known, which it may be a piece of.
    fn draw_or_join(
        &mut self,
        h: &Head,
        owner: Owner,
        net: Net,
        area: impl FnOnce() -> PolySet,
        mut drawing: Drawing,
    ) {
        let copper = drawing.layers.iter().find(|l| l.is_copper());
        drawing.locked = h.locked();
        match (owner, copper) {
            (Owner::Part(part), Some(layer)) => {
                self.loose.push(Loose { part, layer, net, area: area(), drawing })
            }
            (_, copper) => {
                drawing.net = if copper.is_some() { net } else { 0 };
                self.draw(owner, drawing);
            }
        }
    }

    pub fn read_arcs(&mut self) {
        let doc = self.doc;
        for (i, a) in doc.arcs.iter().enumerate() {
            let Some(g) = arc_geometry(a.center, a.radius, a.start, a.end) else { continue };
            let owner = self.owner(a.head.component);
            match self.role(&a.head, a.forbids) {
                Role::Nothing => {}
                Role::Poured(p) => self.pour(p, &a.head, outline::stroke(&g, a.width)),
                Role::Keepout(f) => {
                    self.keepout(&a.head, owner, f, outline::stroke(&g, a.width.max(1)));
                    self.line_openings(&a.head, owner, &g, a.width, self.openings("ARC", i));
                }
                Role::Plain => {
                    let openings = self.openings("ARC", i);
                    if !self.is_track(&a.head, owner, a.width) {
                        self.line(&a.head, owner, &g, a.width, openings);
                        continue;
                    }
                    let straight = matches!(g, Geometry::Line(..));
                    let pieces = arc_pieces(a.center, a.radius, a.start, a.end);
                    debug_assert!(pieces.len() == 1 || sweep(a.start, a.end) > 180.0);
                    for p in pieces {
                        self.track(
                            &a.head,
                            p.start,
                            (!straight).then_some(p.mid),
                            p.end,
                            a.width,
                            openings.0,
                        );
                    }
                }
            }
        }
    }

    pub fn read_tracks(&mut self) {
        let doc = self.doc;
        for (i, t) in doc.tracks.iter().enumerate() {
            let owner = self.owner(t.head.component);
            let g = Geometry::Line(t.start, t.end);
            match self.role(&t.head, t.forbids) {
                Role::Nothing => {}
                Role::Poured(p) => self.pour(p, &t.head, outline::stroke(&g, t.width)),
                Role::Keepout(f) => {
                    self.keepout(&t.head, owner, f, outline::stroke(&g, t.width.max(1)));
                    self.line_openings(&t.head, owner, &g, t.width, self.openings("TRACK", i));
                }
                Role::Plain => {
                    let openings = self.openings("TRACK", i);
                    if t.start.distance(t.end) < DOT {
                        // Our tracks and lines can not be that short.
                        if self.is_track(&t.head, owner, t.width) {
                            self.dots.push(i);
                            continue;
                        }
                        let dot =
                            Geometry::Circle { center: t.start, radius: (t.width / 2).max(1) };
                        self.area(&t.head, owner, "Lines", dot, openings);
                    } else if self.is_track(&t.head, owner, t.width) {
                        self.track(&t.head, t.start, None, t.end, t.width, openings.0);
                    } else {
                        self.line(&t.head, owner, &g, t.width, openings);
                    }
                }
            }
        }
    }

    /// Dots of copper only matter where no track ends anyway.
    pub fn read_dots(&mut self) {
        let doc = self.doc;
        for i in std::mem::take(&mut self.dots) {
            let t = &doc.tracks[i];
            let net = self.net(t.head.net);
            let near = |p: Pt| p.distance(t.start) < 2.0 * DOT;
            let layers = self.layers_of(t.head.layer, "Tracks");
            let covered = |l: &Layer| {
                self.board.tracks.iter().any(|o| {
                    o.layer == *l
                        && o.net == net
                        && o.width >= t.width
                        && (near(o.start) || near(o.end))
                })
            };
            if !layers.iter().all(covered) {
                let dot = Geometry::Circle { center: t.start, radius: (t.width / 2).max(1) };
                self.area(&t.head, Owner::Board, "Tracks", dot, self.openings("TRACK", i));
            }
        }
    }

    fn is_track(&self, h: &Head, owner: Owner, width: Nm) -> bool {
        let copper =
            h.layer == layer::MULTI || self.layers.get(h.layer).is_some_and(|l| l.is_copper());
        owner == Owner::Board && copper && width > 0
    }

    fn track(
        &mut self,
        h: &Head,
        start: Pt,
        mid: Option<Pt>,
        end: Pt,
        width: Nm,
        mask_opening: Option<Nm>,
    ) {
        let net = self.net(h.net);
        for layer in self.layers_of(h.layer, "Tracks") {
            let mask_opening = mask_opening.filter(|_| layer.is_outer_copper());
            self.board.tracks.push(Track {
                group: None,
                start,
                mid,
                end,
                width,
                layer,
                net,
                locked: h.locked(),
                mask_opening,
            });
        }
    }

    /// A filled drawing.
    fn area(
        &mut self,
        h: &Head,
        owner: Owner,
        what: &str,
        g: Geometry,
        openings: (Option<Nm>, Option<Nm>),
    ) {
        let net = self.net(h.net);
        for l in self.layers_of(h.layer, what) {
            let here = self.placed(owner, &g);
            let area = || outline::filled(&here);
            self.draw_or_join(h, owner, net, area, Drawing::filled(here.clone(), l));
            for (opening, target) in open_layers(l, openings) {
                for g in grown(&here, opening) {
                    self.draw(owner, Drawing::filled(g, target));
                }
            }
        }
    }

    pub fn read_fills(&mut self) {
        let doc = self.doc;
        for (i, f) in doc.fills.iter().enumerate() {
            let owner = self.owner(f.head.component);
            let (a, b) =
                (pt(f.a.x.min(f.b.x), f.a.y.min(f.b.y)), pt(f.a.x.max(f.b.x), f.a.y.max(f.b.y)));
            let turn = super::angle(f.angle);
            let middle =
                pt(((a.x as i64 + b.x as i64) / 2) as Nm, ((a.y as i64 + b.y as i64) / 2) as Nm);
            let corner = |p: Pt| (p - middle).rotated(turn) + middle;
            let g = if turn.0 % 90.0 == 0.0 {
                let (p, q) = (corner(a), corner(b));
                let (a, b) = (pt(p.x.min(q.x), p.y.min(q.y)), pt(p.x.max(q.x), p.y.max(q.y)));
                Geometry::Rect { a, b, radius: 0, angle: Angle::ZERO }
            } else {
                Geometry::Polygon(Chain::from_points(
                    [a, pt(b.x, a.y), b, pt(a.x, b.y)].map(corner).to_vec(),
                ))
            };
            if a.x == b.x || a.y == b.y {
                continue;
            }
            match self.role(&f.head, f.forbids) {
                Role::Nothing => {}
                Role::Poured(p) => self.pour(p, &f.head, outline::filled(&g)),
                Role::Keepout(k) => self.keepout(&f.head, owner, k, outline::filled(&g)),
                Role::Plain => {
                    let openings = self.openings("FILL", i);
                    self.area(&f.head, owner, "Filled rectangles", g, openings);
                }
            }
        }
    }

    pub fn read_regions(&mut self) {
        let doc = self.doc;
        // The copper of polygons is exact in the older records.
        for r in &doc.regions {
            if let (RegionKind::Copper, Role::Poured(p)) = (r.kind, self.role(&r.head, r.forbids)) {
                let points = r.outline.iter().map(|v| v.position).collect();
                let area = shapes::area(&Chain::from_points(points), &r.holes);
                self.pour(p, &r.head, area);
            }
        }
        // Those with curves are better for all others.
        let regions = if doc.shape_regions.is_empty() { &doc.regions } else { &doc.shape_regions };
        for (i, r) in regions.iter().enumerate() {
            let role = self.role(&r.head, r.forbids);
            if !matches!(role, Role::Poured(_) | Role::Nothing) {
                self.region(r, i, role);
            }
        }
    }

    fn region(&mut self, r: &Region, index: usize, role: Role) {
        let owner = self.owner(r.head.component);
        let Some(chain) = shapes::outline(&r.outline) else { return };
        let holes = !r.holes.is_empty();
        match (r.kind, role) {
            (RegionKind::BoardCutout, _) => {}
            (RegionKind::PolygonCutout, _) => {
                let area = shapes::area(&chain, &r.holes);
                self.keepout(&r.head, owner, Forbids::COPPER, area);
            }
            (RegionKind::Copper, Role::Keepout(f)) => {
                self.keepout(&r.head, owner, f, shapes::area(&chain, &r.holes));
            }
            (RegionKind::Copper, _) if r.head.is_teardrop() && owner == Owner::Board => {
                let Some(l) = self.layers.get(r.head.layer).filter(|l| l.is_copper()) else {
                    return;
                };
                let mut z = Zone::new(vec![chain.clone()], LayerSet::of(&[l]));
                (z.net, z.teardrop, z.connect) = (self.net(r.head.net), true, Connect::Solid);
                (z.clearance, z.islands, z.locked) = (0, Islands::Keep, r.head.locked());
                (z.min_thickness, z.priority) = (0, u32::MAX);
                z.name = crate::scope::TEARDROP.to_owned();
                let mut fill = shapes::area(&chain, &r.holes);
                fill.fracture();
                z.fills = fill.polygons.into_iter().map(|p| (l, p.outline)).collect();
                self.board.zones.push(z);
            }
            (RegionKind::Copper, _) => {
                let openings = self.openings("REGION", index);
                if !holes {
                    return self.area(
                        &r.head,
                        owner,
                        "Filled shapes",
                        Geometry::Polygon(chain),
                        openings,
                    );
                }
                let mut area = shapes::area(&chain, &r.holes);
                area.fracture();
                for p in area.polygons {
                    let g = Geometry::Polygon(Chain::from_points(p.outline));
                    self.area(&r.head, owner, "Filled shapes", g, openings);
                }
            }
            (RegionKind::Dashed, _) => {
                for l in self.layers_of(r.head.layer, "Dashed outlines") {
                    let width = r.props.length("STROKEWIDTH").unwrap_or(100_000).max(THINNEST);
                    let g = self.placed(owner, &Geometry::Polygon(chain.clone()));
                    let mut d = Drawing::line(g, width, l);
                    d.style = LineStyle::Dash;
                    self.draw(owner, d);
                }
            }
            (RegionKind::Cavity, _) => {
                let text =
                    "Cavities in the board for embedded parts, which KiCad boards can not have";
                self.report.item(Level::Lost, text, self.part_name(owner));
            }
            (RegionKind::Unknown, _) => {
                let text = "Shapes of an unknown kind";
                self.report.item(Level::Lost, text, r.props.text("KIND"));
            }
        }
    }

    pub fn read_vias(&mut self) {
        let doc = self.doc;
        let slots = self.layers.slots();
        for v in &doc.vias {
            if let Role::Nothing = self.role(&v.head, Forbids(0)) {
                continue;
            }
            let (top, bottom) = (self.layers.get(v.start_layer), self.layers.get(v.end_layer));
            let (Some(top), Some(bottom)) = (top, bottom) else {
                self.report.item(
                    Level::Lost,
                    "Vias between layers the board does not have",
                    self.layers.name(v.start_layer),
                );
                continue;
            };
            let (top, bottom) = if top.copper_depth() > bottom.copper_depth() {
                (bottom, top)
            } else {
                (top, bottom)
            };
            // Sizes on the layers it goes through.
            let depth = |l: Layer| l.copper_depth().unwrap_or(0);
            let through = |l: Layer| {
                l == top
                    || l == bottom
                    || depth(l) > depth(top) && (bottom == Layer::B_CU || depth(l) < depth(bottom))
            };
            let size_on = |slot: usize| {
                let slot = match v.mode {
                    StackMode::Simple => return v.diameter,
                    StackMode::TopMidBottom => slot.min(1) + if slot == 31 { 30 } else { 0 },
                    StackMode::Full => slot,
                };
                v.diameters.get(slot).copied().filter(|d| *d > 0).unwrap_or(v.diameter)
            };
            let all: Vec<(Layer, Nm)> =
                slots.iter().filter(|(l, _)| through(*l)).map(|(l, s)| (*l, size_on(*s))).collect();
            let size = all.first().map_or(v.diameter, |a| a.1);
            let sizes = all.into_iter().filter(|(_, d)| *d != size).collect();
            // An opening no larger than the hole leaves all of the copper covered.
            let tented = v.head.tented();
            let covered = |marked: bool, own: Option<Nm>| {
                let opening = own.map(|m| 2 * m + if v.mask_from_hole { v.hole } else { size });
                marked || opening.is_some_and(|o| o <= v.hole)
            };
            let usual = self.via_opening(v);
            let front = v.mask.map(|m| m.0).or(usual.0);
            let back = v.mask.map(|m| m.1).or(usual.1);
            let tented = (
                covered(tented.0, front) || front.is_none(),
                covered(tented.1, back) || back.is_none(),
            );
            let outer = (top == Layer::F_CU, bottom == Layer::B_CU);
            let via = Via {
                group: None,
                position: v.position,
                hole: v.hole,
                size,
                sizes,
                top,
                bottom,
                micro: false,
                net: self.net(v.head.net),
                locked: v.head.locked(),
                tented: (outer.0.then_some(tented.0), outer.1.then_some(tented.1)),
                filled: false,
                capped: false,
                unconnected: Unconnected::Keep,
            };
            let through = top == Layer::F_CU && bottom == Layer::B_CU;
            let owner = self.owner(v.head.component);
            if doc.library && !through {
                let text = "Vias in footprints that did not go through the whole board do so now";
                self.report.item(Level::Changed, text, self.part_name(owner));
            }
            match owner {
                Owner::Part(part) if through || doc.library => self.loose_vias.push((part, via)),
                _ => self.board.vias.push(via),
            }
        }
    }

    /// How far the solder mask is open around a via by the rules, front and back. `None` if the
    /// rules cover it.
    fn via_opening(&self, v: &records::Via) -> (Option<Nm>, Option<Nm>) {
        let subject = crate::scope::Subject {
            what: crate::scope::What::Via,
            net: &self.net_names[self.net(v.head.net)],
            top: true,
            bottom: true,
            inner: true,
            hole: true,
            plated: true,
            ..Default::default()
        };
        let Some(r) = self.rules.about("SolderMaskExpansion", &subject, &self.classes) else {
            // Not from the hole, whatever the via says, as that is about its own margin.
            let ring = if v.mask_from_hole { (v.diameter - v.hole) / 2 } else { 0 };
            let margin = Some(self.board.mask_margin + ring);
            return (margin, margin);
        };
        let mut grow = r.props.length("EXPANSION").unwrap_or(self.board.mask_margin);
        if r.props.yes("SOLDERMASKFROMHOLE") != v.mask_from_hole {
            // Measured the other way round than the via is.
            let ring = (v.diameter - v.hole) / 2;
            grow += if v.mask_from_hole { ring } else { -ring };
        }
        let open = |k: &str| (!r.props.yes(k)).then_some(grow);
        (open("ISTENTINGTOP"), open("ISTENTINGBOTTOM"))
    }

    /// Adds copper to that of a polygon.
    fn pour(&mut self, polygon: usize, h: &Head, area: PolySet) {
        let Some(Some(z)) = self.polygons.get(polygon) else { return };
        if self.layers.get(h.layer).is_some_and(|l| self.board.zones[*z].layers.contains(l)) {
            self.poured[*z].append(area);
        }
    }
}

/// The layers with openings over copper on a layer, and how far these reach over it.
fn open_layers(l: Layer, (mask, paste): (Option<Nm>, Option<Nm>)) -> Vec<(Nm, Layer)> {
    let (m, p) = match l {
        Layer::F_CU => (Layer::F_MASK, Layer::F_PASTE),
        Layer::B_CU => (Layer::B_MASK, Layer::B_PASTE),
        _ => return Vec::new(),
    };
    [(mask, m), (paste, p)].into_iter().filter_map(|(o, l)| Some((o?, l))).collect()
}

/// A filled drawing made larger on all sides.
fn grown(g: &Geometry, by: Nm) -> Vec<Geometry> {
    match g {
        g if by == 0 => vec![g.clone()],
        Geometry::Circle { center, radius } => {
            let radius = radius + by;
            if radius > 0 { vec![Geometry::Circle { center: *center, radius }] } else { Vec::new() }
        }
        g => {
            let mut area = outline::filled(g);
            area.inflate(by, ecad_poly::Corners::RoundAll, outline::ERROR);
            area.fracture();
            area.polygons
                .into_iter()
                .map(|p| Geometry::Polygon(Chain::from_points(p.outline)))
                .collect()
        }
    }
}
