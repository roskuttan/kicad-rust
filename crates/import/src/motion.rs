//! Moving and mirroring what was read, and putting boards on a page.

use crate::board::*;
use crate::outline::filled;
use ecad_geom::{Angle, Arc, Chain, Geometry, MM, Nm, Pt, Rect, pt};

/// The same outline with every point moved. Arcs stay arcs.
pub fn map_chain(c: &Chain, f: &dyn Fn(Pt) -> Pt) -> Chain {
    let mut out = Chain::default();
    let mut arcs = c.arcs().iter().peekable();
    for (i, p) in c.points().iter().enumerate() {
        match arcs.next_if(|a| a.0 as usize == i) {
            Some((_, mid)) => {
                out.push_arc(Arc { start: f(*p), mid: f(*mid), end: f(c.points()[i + 1]) });
            }
            // The end of the arc before it is there already.
            None if i > 0 && c.arcs().iter().any(|(a, _)| *a as usize + 1 == i) => {}
            None => out.push(f(*p)),
        }
    }
    out
}

/// Moves a drawing point by point. `f` may mirror and move but not turn or scale.
pub fn map_geometry(g: &Geometry, f: &dyn Fn(Pt) -> Pt) -> Geometry {
    match g {
        Geometry::Line(a, b) => Geometry::Line(f(*a), f(*b)),
        Geometry::Rect { a, b, radius, angle } if *angle == Angle::ZERO => {
            Geometry::Rect { a: f(*a), b: f(*b), radius: *radius, angle: *angle }
        }
        Geometry::Rect { a, b, angle, .. } => {
            let corner = |p: Pt| f((p - *a).rotated(*angle) + *a);
            let corners = [*a, pt(b.x, a.y), *b, pt(a.x, b.y)].map(corner);
            Geometry::Polygon(Chain::from_points(corners.to_vec()))
        }
        Geometry::Circle { center, radius } => {
            Geometry::Circle { center: f(*center), radius: *radius }
        }
        Geometry::Arc(a) => Geometry::Arc(Arc { start: f(a.start), mid: f(a.mid), end: f(a.end) }),
        Geometry::Polygon(c) => Geometry::Polygon(map_chain(c, f)),
        Geometry::Bezier(p) => Geometry::Bezier(p.map(f)),
        Geometry::Ellipse { center, major, minor, rotation, arc } => {
            let mirrored = f(pt(0, MM)).y < f(pt(0, 0)).y;
            Geometry::Ellipse {
                center: f(*center),
                major: *major,
                minor: *minor,
                rotation: if mirrored { -*rotation } else { *rotation },
                arc: arc.map(|(a, b)| if mirrored { (-b, -a) } else { (a, b) }),
            }
        }
    }
}

fn mirror(p: Pt) -> Pt {
    pt(p.x, -p.y)
}

/// Which layers of a board lie on opposite sides.
#[derive(Clone, Debug, Default)]
pub struct Sides {
    copper: u32,
    /// Layers for drawings that have a twin on the other side.
    pairs: Vec<(Layer, Layer)>,
    /// Places that are nearer than this are the same.
    near: Nm,
}

impl Sides {
    /// Finds the pairs as KiCad does: first those that have the same name behind a dot, then
    /// those that follow each other.
    pub fn of(board: &Board) -> Sides {
        let own = |l: &&LayerDef| {
            matches!(l.kind, LayerKind::Front | LayerKind::Back)
                && l.layer.name().starts_with("User.")
        };
        let mut users: Vec<&LayerDef> = board.layers.iter().filter(own).collect();
        users.sort_by_key(|l| l.layer.index());
        let mut pairs: Vec<(Layer, Layer)> = Vec::new();
        let free = |pairs: &[(Layer, Layer)], l: Layer| !pairs.iter().any(|p| p.0 == l || p.1 == l);
        fn rest(l: &LayerDef) -> &str {
            l.name.as_deref().and_then(|n| n.split_once('.')).map_or("", |n| n.1)
        }
        for (i, a) in users.iter().enumerate() {
            let twin = |b: &&&LayerDef| {
                free(&pairs, b.layer)
                    && b.kind != a.kind
                    && !rest(b).is_empty()
                    && rest(b) == rest(a)
            };
            if free(&pairs, a.layer)
                && let Some(b) = users[i + 1..].iter().find(twin)
            {
                pairs.push((a.layer, b.layer));
            }
        }
        for w in users.windows(2) {
            let (a, b) = (w[0], w[1]);
            if free(&pairs, a.layer)
                && free(&pairs, b.layer)
                && (a.kind, b.kind) == (LayerKind::Front, LayerKind::Back)
                && b.layer.index() == a.layer.index() + 2
                && a.name.is_some()
                && b.name.is_some()
            {
                pairs.push((a.layer, b.layer));
            }
        }
        let near = board.precision.max(NEAR);
        Sides { copper: board.copper_layers().count() as u32, pairs, near }
    }

    /// The layer in the same place on the other side.
    pub fn other(&self, l: Layer) -> Layer {
        if let Some((a, b)) = self.pairs.iter().find(|(a, b)| *a == l || *b == l) {
            return if *a == l { *b } else { *a };
        }
        let name = l.name();
        let swapped = match (name.strip_prefix("F."), name.strip_prefix("B.")) {
            (Some(rest), _) => Layer::from_name(&format!("B.{rest}")),
            (_, Some(rest)) => Layer::from_name(&format!("F.{rest}")),
            _ => l
                .copper_depth()
                .and_then(|d| Layer::inner(self.copper.checked_sub(1)?.checked_sub(d)?)),
        };
        swapped.unwrap_or(l)
    }
}

impl Copper {
    fn mirror(&mut self) {
        self.offset = mirror(self.offset);
        match &mut self.shape {
            PadShape::Trapezoid { delta } => *delta = pt(-delta.x, delta.y),
            PadShape::Chamfered { corners: c, .. } => {
                *c = Corners {
                    top_left: c.bottom_left,
                    top_right: c.bottom_right,
                    bottom_left: c.top_left,
                    bottom_right: c.top_right,
                }
            }
            PadShape::Custom { shapes, .. } => {
                shapes.iter_mut().for_each(|s| s.geometry = map_geometry(&s.geometry, &mirror));
            }
            _ => {}
        }
    }
}

impl Footprint {
    /// As it lies in a library: on the front, not turned and without what belongs to the board.
    pub fn for_library(&self, sides: &Sides) -> Footprint {
        let mut f = self.clone();
        for t in f.fields.iter_mut().map(|f| &mut f.text).chain(&mut f.texts) {
            t.angle = (t.angle - self.angle).normalized();
        }
        if self.back {
            f.flip(sides);
        }
        for field in &mut f.fields {
            match field.name.as_str() {
                "Reference" => field.text.text = "REF**".to_owned(),
                "Value" => field.text.text = self.name.clone(),
                _ => {}
            }
        }
        f.fields.retain(|f| matches!(f.name.as_str(), "Reference" | "Value"));
        f.position = Pt::default();
        f.angle = Angle::ZERO;
        f.path = None;
        f.locked = false;
        f
    }

    /// Takes the exact shapes of a footprint of the library that is the same up to rounding, so
    /// that the two do not differ at all.
    fn adopt(&mut self, library: &Footprint, sides: &Sides) {
        let mut new = library.clone();
        if self.back {
            new.flip(sides);
        }
        let pads = partners(&new.pads, &self.pads, |p, q| same_pad(p, q, sides.near));
        let drawings =
            partners(&new.drawings, &self.drawings, |p, q| same_drawing(p, q, sides.near));
        let whole = |p: &[Option<usize>], n: usize| p.len() == n && p.iter().all(Option::is_some);
        if !whole(&pads, self.pads.len()) || !whole(&drawings, self.drawings.len()) {
            return;
        }
        for (p, i) in new.pads.iter_mut().zip(pads) {
            let Some(own) = i.map(|i| &self.pads[i]) else { continue };
            (p.net, p.connect, p.thermal) = (own.net, own.connect, own.thermal);
            p.unconnected = own.unconnected.clone();
        }
        (self.pads, self.drawings) = (new.pads, new.drawings);
        let turn = self.angle;

        for t in &mut self.texts {
            let same = |n: &&Text| {
                (n.text == t.text && n.layer == t.layer && n.mirror == t.mirror)
                    && close(n.position, t.position, sides.near)
                    && same_angle(n.angle + turn, t.angle)
                    && n.frame.is_some() == t.frame.is_some()
            };
            if let Some(n) = new.texts.iter().find(same) {
                *t = Text { angle: (n.angle + turn).normalized(), locked: t.locked, ..n.clone() };
            }
        }
        if self.zones.len() == new.zones.len() {
            self.zones = new.zones;
        }
        self.models = new.models;
    }

    /// Puts it on the other side of the board. Its own frame is mirrored from top to bottom.
    pub fn flip(&mut self, sides: &Sides) {
        let side = |l: Layer| sides.other(l);
        self.back = !self.back;
        for t in self.fields.iter_mut().map(|f| &mut f.text).chain(&mut self.texts) {
            t.position = mirror(t.position);
            if let Some(f) = &mut t.frame {
                let c = f.corners.map(mirror);
                f.corners = [c[1], c[0], c[3], c[2]];
            }
            t.angle = Angle(180.0 - t.angle.0).normalized();
            let other = side(t.layer);
            if other != t.layer {
                t.mirror = !t.mirror;
            }
            t.layer = other;
        }
        for d in &mut self.drawings {
            d.geometry = map_geometry(&d.geometry, &mirror);
            d.layers = d.layers.iter().map(side).collect();
        }
        for p in &mut self.pads {
            p.position = mirror(p.position);
            p.angle = (-p.angle).normalized();
            p.layers = p.layers.iter().map(side).collect();
            p.copper.each_mut(Copper::mirror);
            match &mut p.copper {
                Stack::Same(_) => {}
                Stack::FrontInnerBack { front, back, .. } => std::mem::swap(front, back),
                Stack::Custom(all) => {
                    all.iter_mut().for_each(|(l, _)| *l = side(*l));
                    all.sort_by_key(|(l, _)| l.copper_depth());
                }
            }
        }
        for z in &mut self.zones {
            z.outline.iter_mut().for_each(|c| *c = map_chain(c, &mirror));
            z.layers = z.layers.iter().map(side).collect();
        }
        for b in &mut self.barcodes {
            b.position = mirror(b.position);
            b.angle = (-b.angle).normalized();
            b.layer = side(b.layer);
        }
    }

    /// Whether both are the same footprint, up to rounding, wherever they lie. The order of their
    /// parts does not matter.
    pub fn same_shape(&self, other: &Footprint, sides: &Sides) -> bool {
        let (a, b) = (self.for_library(sides), other.for_library(sides));
        let texts = |f: &Footprint| f.texts.iter().filter(|t| !t.text.contains("${")).count();
        pair_up(&a.zones, &b.zones, |p, q| same_zone(p, q, sides.near))
            && pair_up(&a.models, &b.models, |p, q| same_model(p, q, sides.near))
            && texts(&a) == texts(&b)
            && pair_up(&a.pads, &b.pads, |p, q| same_pad(p, q, sides.near))
            && pair_up(&a.drawings, &b.drawings, |p, q| same_drawing(p, q, sides.near))
    }
}

/// Whether each of `a` has one of its own in `b` that is the same.
fn pair_up<T>(a: &[T], b: &[T], same: impl Fn(&T, &T) -> bool) -> bool {
    a.len() == b.len() && partners(a, b, same).iter().all(Option::is_some)
}

/// For each of `a` the place of one of its own in `b` that is the same.
fn partners<T>(a: &[T], b: &[T], same: impl Fn(&T, &T) -> bool) -> Vec<Option<usize>> {
    // They mostly come in the same order, so the search begins with the next one.
    let mut open: Vec<usize> = (0..b.len()).rev().collect();
    a.iter().map(|p| open.iter().rposition(|i| same(p, &b[*i])).map(|at| open.remove(at))).collect()
}

/// What rounding can make of the same place when parts are turned.
pub const NEAR: Nm = 100;

fn close(a: Pt, b: Pt, near: Nm) -> bool {
    (a.x - b.x).abs() <= near && (a.y - b.y).abs() <= near
}

fn same_pad(p: &Pad, q: &Pad, near: Nm) -> bool {
    let (c, d) = (p.copper.front(), q.copper.front());
    let hole = |p: &Pad| p.hole.map_or((Pt::default(), false), |h| (h.size, h.slot));
    let ((hole_p, slot_p), (hole_q, slot_q)) = (hole(p), hole(q));
    let round = c.shape == PadShape::Circle;
    if p.number != q.number
        || p.layers != q.layers
        || p.kind != q.kind
        || slot_p != slot_q
        || !close(hole_p, hole_q, near)
        || p.mask_margin != q.mask_margin
        || p.paste_margin != q.paste_margin
        || std::mem::discriminant(&c.shape) != std::mem::discriminant(&d.shape)
    {
        return false;
    }
    if let PadShape::Custom { .. } = c.shape {
        // The same shape can be made in many ways.
        let (a, b) = (c.area(p.position, p.angle), d.area(q.position, q.angle));
        let mut differ = a.clone();
        differ.xor(&b);
        let (w, h) = a.bounds().size();
        return close(a.bounds().min, b.bounds().min, near)
            && differ.area() <= (w + h) as f64 * 4.0 * near as f64;
    }
    // Most shapes look the same when they are turned by half a turn.
    let turned = same_angle(p.angle, q.angle)
        || c.offset == Pt::default()
            && matches!(c.shape, PadShape::Rect | PadShape::Oval | PadShape::RoundRect { .. })
            && same_angle(p.angle, q.angle + Angle(180.0));
    close(p.position, q.position, near)
        && close(c.size, d.size, near)
        && close(c.offset, d.offset, near)
        && (round || turned)
}

fn same_drawing(p: &Drawing, q: &Drawing, near: Nm) -> bool {
    p.layers == q.layers
        && p.fill == q.fill
        && p.style == q.style
        && (p.width - q.width).abs() <= near
        && same_geometry(&p.geometry, &q.geometry, near)
}

fn same_zone(p: &Zone, q: &Zone, near: Nm) -> bool {
    let same = |(a, b): (&Chain, &Chain)| {
        let ring = |c: &Chain| Geometry::Polygon(c.clone());
        same_geometry(&ring(a), &ring(b), near) || {
            let (a, mut differ) = (filled(&ring(a)), filled(&ring(b)));
            differ.xor(&a);
            let (w, h) = a.bounds().size();
            differ.area() <= (w + h) as f64 * 4.0 * near as f64
        }
    };
    p.layers == q.layers
        && p.keepout == q.keepout
        && p.outline.len() == q.outline.len()
        && p.outline.iter().zip(&q.outline).all(same)
}

fn same_model(a: &Model, b: &Model, near: Nm) -> bool {
    let far = (near as f64 / MM as f64).max(2e-3);
    let near = |a: &[f64; 3], b: &[f64; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < far);
    a.file == b.file
        && a.scale == b.scale
        && a.opacity == b.opacity
        && near(&a.offset, &b.offset)
        && a.rotate.iter().zip(&b.rotate).all(|(a, b)| same_angle(Angle(*a), Angle(*b)))
}

fn same_angle(a: Angle, b: Angle) -> bool {
    let d = (a - b).normalized().0;
    d.min(360.0 - d) < 0.01
}

/// The corners of a shape made of straight lines.
fn corners(g: &Geometry) -> Option<Vec<Pt>> {
    match g {
        Geometry::Rect { a, b, radius: 0, angle } => Some(
            [*a, pt(b.x, a.y), *b, pt(a.x, b.y)].map(|p| (p - *a).rotated(*angle) + *a).to_vec(),
        ),
        Geometry::Polygon(c) => Some(c.points().to_vec()),
        _ => None,
    }
}

/// Whether two drawings are the same up to rounding, whichever way round they are drawn.
pub fn same_geometry(a: &Geometry, b: &Geometry, near: Nm) -> bool {
    match (a, b) {
        (Geometry::Line(a, b), Geometry::Line(c, d)) => {
            close(*a, *c, near) && close(*b, *d, near) || close(*a, *d, near) && close(*b, *c, near)
        }
        (Geometry::Circle { center: a, radius: r }, Geometry::Circle { center: b, radius: s }) => {
            close(*a, *b, near) && (r - s).abs() <= near
        }
        (Geometry::Arc(a), Geometry::Arc(b)) => {
            let same = close(a.start, b.start, near) && close(a.end, b.end, near);
            (same || close(a.start, b.end, near) && close(a.end, b.start, near))
                && close(a.mid, b.mid, near)
        }
        _ => match (corners(a), corners(b)) {
            (Some(a), Some(mut b)) => {
                let n = b.len();
                let same =
                    |b: &[Pt]| (0..n).any(|s| (0..n).all(|i| close(a[i], b[(i + s) % n], near)));
                a.len() == n
                    && (same(&b) || {
                        b.reverse();
                        same(&b)
                    })
            }
            _ => a == b,
        },
    }
}

impl Board {
    /// Moves everything.
    pub fn translate(&mut self, by: Pt) {
        let to = |p: Pt| p + by;
        self.origin = self.origin.map(to);
        self.footprints.iter_mut().for_each(|f| f.position += by);
        self.drawings.iter_mut().for_each(|d| d.geometry = map_geometry(&d.geometry, &to));
        for t in &mut self.texts {
            t.position += by;
            t.frame.iter_mut().flat_map(|f| &mut f.corners).for_each(|p| *p += by);
        }
        self.barcodes.iter_mut().for_each(|b| b.position += by);
        for t in &mut self.tracks {
            t.start += by;
            t.end += by;
            t.mid = t.mid.map(to);
        }
        self.vias.iter_mut().for_each(|v| v.position += by);
        for z in &mut self.zones {
            z.outline.iter_mut().for_each(|c| *c = map_chain(c, &to));
            z.fills.iter_mut().flat_map(|(_, r)| r).for_each(|p| *p += by);
        }
        for d in &mut self.dimensions {
            d.start += by;
            d.end += by;
            d.text.position += by;
        }
    }

    /// Where the outline is, or everything if there is none.
    pub fn bounds(&self) -> Rect {
        let edge = self.drawings.iter().filter(|d| d.layers.contains(Layer::EDGE));
        let r = edge.fold(Rect::EMPTY, |r, d| r.union(bounds(&d.geometry)));
        if !r.is_empty() {
            return r;
        }
        let points = self.footprints.iter().map(|f| f.position);
        let points = points.chain(self.tracks.iter().flat_map(|t| [t.start, t.end]));
        let points = points.chain(self.vias.iter().map(|v| v.position));
        let r = Rect::of(points);
        self.drawings.iter().fold(r, |r, d| r.union(bounds(&d.geometry)))
    }

    /// Puts the board in the middle of a page it fits on. The origin gets a round position, so
    /// that parts on a grid stay on one.
    pub fn center_on_page(&mut self) {
        let r = self.bounds();
        if r.is_empty() {
            return;
        }
        let (w, h) = r.size();
        const PAGES: [(i64, i64); 5] =
            [(297, 210), (420, 297), (594, 420), (841, 594), (1189, 841)];
        // The frame and its title block need some room too.
        let fits = |p: &&(i64, i64)| {
            w + 40_000_000 <= p.0 * 1_000_000 && h + 80_000_000 <= p.1 * 1_000_000
        };
        let page = match PAGES.iter().find(fits) {
            Some(p) => pt(p.0 as Nm * MM, p.1 as Nm * MM),
            None => pt(
                (w + 40_000_000).min(2_000_000_000) as Nm,
                (h + 80_000_000).min(2_000_000_000) as Nm,
            ),
        };
        self.page = Some(page);
        let middle = |a: Nm, b: Nm| ((a as i64 + b as i64) / 2) as Nm;
        let by =
            pt(page.x / 2, page.y / 2) - pt(middle(r.min.x, r.max.x), middle(r.min.y, r.max.y));
        let origin = self.origin.unwrap_or_default() + by;
        let round = |v: Nm| (v as f64 / MM as f64).round() as Nm * MM;
        self.translate(by + (pt(round(origin.x), round(origin.y)) - origin));
    }

    /// Gives footprints that share a name but differ names of their own, so that a library can
    /// hold them all. The most used one keeps the name.
    pub fn name_variants(&mut self) -> Vec<(String, String)> {
        let mut renamed = Vec::new();
        let sides = Sides::of(self);
        let mut names: Vec<(String, String)> =
            self.footprints.iter().map(|f| (f.library.clone(), f.name.clone())).collect();
        names.sort();
        names.dedup();
        for (library, name) in names {
            // Parts of the same kind.
            let mut kinds: Vec<Vec<usize>> = Vec::new();
            for (i, f) in self.footprints.iter().enumerate() {
                if f.library != library || f.name != name {
                    continue;
                }
                let kind = kinds.iter_mut().find(|k| self.footprints[k[0]].same_shape(f, &sides));
                match kind {
                    Some(k) => k.push(i),
                    None => kinds.push(vec![i]),
                }
            }
            kinds.sort_by_key(|k| std::cmp::Reverse(k.len()));
            for kind in &kinds {
                // One that is not turned has seen the least rounding.
                let turned = |i: &&usize| {
                    let a = self.footprints[**i].angle.0;
                    (a % 90.0 != 0.0, a != 0.0, self.footprints[**i].back)
                };
                let Some(best) = kind.iter().min_by_key(turned) else { continue };
                let library = self.footprints[*best].for_library(&sides);
                kind.iter().for_each(|i| self.footprints[*i].adopt(&library, &sides));
            }
            let mut number = 1;
            for kind in kinds.iter().skip(1) {
                let taken =
                    |n: &str| self.footprints.iter().any(|f| f.library == library && f.name == n);
                let new = loop {
                    number += 1;
                    let new = format!("{name}_v{number}");
                    if !taken(&new) {
                        break new;
                    }
                };
                kind.iter().for_each(|i| self.footprints[*i].name.clone_from(&new));
                renamed.push((name.clone(), new));
            }
        }
        renamed
    }
}

/// Without the width of the line.
pub fn bounds(g: &Geometry) -> Rect {
    match g {
        Geometry::Line(a, b) => Rect::of([*a, *b]),
        Geometry::Rect { a, b, angle, .. } => {
            let corner = |p: Pt| (p - *a).rotated(*angle) + *a;
            Rect::of([*a, pt(b.x, a.y), *b, pt(a.x, b.y)].map(corner))
        }
        Geometry::Circle { center, radius } => Rect::of([*center]).grown(*radius),
        Geometry::Arc(a) => a.bounds(),
        Geometry::Polygon(c) => c.bounds(),
        Geometry::Bezier(p) => Rect::of(*p),
        Geometry::Ellipse { center, major, .. } => Rect::of([*center]).grown(*major),
    }
}
