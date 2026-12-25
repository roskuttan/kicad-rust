use crate::{Contacts, Groups, Joins, Piece, pieces, pieces_touch};
use ecad_board::{Fill, Layer, NetId, PadStack};
use ecad_geom::{Geometry, Pt, Rect, Vec2, pt};
use ecad_poly::angle::{self, rotated};
use ecad_poly::{Segment, length};
use ecad_rules::Item;
use ecad_sexpr::NodeId;
use ecad_shape::item::{Outlines, hole, pad_center};
use ecad_shape::{ArcLine, Shape};
use rayon::prelude::*;
use std::collections::HashMap;

/// Everything that conducts on a board, zones included, and what touches what.
pub struct Network<'a> {
    pub contacts: Contacts<'a>,
    pub pieces: Vec<Piece>,
    /// For each piece, the items it touches, in rising order.
    pub touched: Vec<Vec<u32>>,
    /// For each piece, the pieces of other zones it touches, in rising order.
    pub joined: Vec<Vec<u32>>,
    /// For each item, the pieces it touches, in rising order.
    pub around: Vec<Vec<u32>>,
}

/// Something in a [`Network`], by its place in the lists.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Part {
    Piece(u32),
    Item(u32),
}

impl<'a> Network<'a> {
    pub fn new(outlines: &'a Outlines<'a>) -> Network<'a> {
        Network::with_joins(outlines, &Joins::of(outlines.board))
    }

    /// With the holes that a new fill joins, which the board does not say yet.
    pub fn with_joins(outlines: &'a Outlines<'a>, joins: &Joins) -> Network<'a> {
        let contacts = Contacts::new(outlines);
        let pieces = pieces(outlines.board);
        let touched: Vec<Vec<u32>> = pieces.par_iter().map(|p| contacts.touched_by(p, joins)).collect();
        let mut around = vec![Vec::new(); contacts.items.len()];
        for (i, items) in touched.iter().enumerate() {
            items.iter().for_each(|&j| around[j as usize].push(i as u32));
        }
        let mut alike: HashMap<(NetId, Layer), Vec<u32>> = HashMap::new();
        for (i, p) in pieces.iter().enumerate() {
            alike.entry((p.net, p.layer)).or_default().push(i as u32);
        }
        let near = |i: usize| {
            let p = &pieces[i];
            let touches = |&&j: &&u32| pieces_touch(p, &pieces[j as usize]);
            alike[&(p.net, p.layer)].iter().filter(touches).copied().collect()
        };
        let joined = (0..pieces.len()).into_par_iter().map(near).collect();
        Network { contacts, pieces, touched, joined, around }
    }

    pub fn net(&self, part: Part) -> NetId {
        match part {
            Part::Piece(i) => self.pieces[i as usize].net,
            Part::Item(i) => self.contacts.items[i as usize].net,
        }
    }

    /// What the file calls it. Pieces have the node of their zone.
    pub fn node(&self, part: Part) -> Option<NodeId> {
        match part {
            Part::Piece(i) => Some(self.contacts.outlines.board.zones[self.pieces[i as usize].zone].node),
            Part::Item(i) => self.contacts.items[i as usize].item.node(),
        }
    }

    /// All that is connected within one net, pieces first. Things without a net are left out.
    pub fn clusters(&self) -> Vec<Vec<Part>> {
        let first = self.pieces.len();
        let mut groups = Groups::new(first + self.contacts.items.len());
        for (i, p) in self.pieces.iter().enumerate() {
            self.joined[i].iter().for_each(|&j| groups.join(i, j as usize));
            let same = self.touched[i].iter().filter(|&&j| self.contacts.items[j as usize].net == p.net);
            same.for_each(|&j| groups.join(i, first + j as usize));
        }
        for (i, links) in self.contacts.links.iter().enumerate() {
            let same = links.iter().filter(|&&j| self.net(Part::Item(j)) == self.net(Part::Item(i as u32)));
            same.for_each(|&j| groups.join(first + i, first + j as usize));
        }
        let part = |i: usize| if i < first { Part::Piece(i as u32) } else { Part::Item((i - first) as u32) };
        let clusters = groups.all().into_iter().map(|g| g.into_iter().map(part).collect::<Vec<_>>());
        clusters.filter(|c| self.net(c[0]) != NetId::NONE).collect()
    }

    /// The points of a part where missing connections may start. Zones have none.
    pub fn anchors(&self, part: Part) -> Vec<Pt> {
        match part {
            Part::Piece(_) => Vec::new(),
            Part::Item(i) => anchors(self.contacts.items[i as usize].item),
        }
    }

    /// Whether anything that touches an item also reaches one of its points.
    pub(crate) fn is_reached(&self, item: u32, p: Pt) -> bool {
        let pieces = &self.around[item as usize];
        self.contacts.links[item as usize].iter().any(|&j| self.reaches(j as usize, p))
            || pieces.iter().any(|&j| crate::holds(&self.pieces[j as usize].copper, p))
    }

    /// Whether a point is on an item, on any layer.
    fn reaches(&self, i: usize, p: Pt) -> bool {
        let outlines = self.contacts.outlines;
        let item = self.contacts.items[i].item;
        let point = Shape::Circle { center: p, radius: 0 };
        match item {
            Item::Track(t) => match t.arc() {
                Some(arc) => arc_reaches(&ArcLine::new(arc, t.width), p),
                None => Segment { a: t.start, b: t.end }.hits(p, t.width / 2),
            },
            Item::Via(_) | Item::Pad(..) => {
                let copper = self.contacts.items[i].layers.iter().filter(|l| l.is_copper());
                let is_on = |l| outlines.shape_with(item, l, true).touches(&point, 0);
                copper.into_iter().any(is_on)
                    || hole(item).is_some_and(|(s, width)| Shape::track(s.a, s.b, width).touches(&point, 0))
            }
            _ => {
                let layer = self.contacts.items[i].layers.iter().find(|l| l.is_copper());
                layer.is_some_and(|l| outlines.shape_with(item, l, true).touches(&point, 0))
            }
        }
    }
}

fn arc_reaches(arc: &ArcLine, p: Pt) -> bool {
    let most = arc.width as f64 / 2.0;
    let far = |a: Pt, b: Pt| length(a - b) as f64;
    if far(arc.arc.start, p) <= most || far(arc.arc.end, p) <= most {
        return true;
    }
    if (far(arc.center, p) - arc.radius).abs() > most {
        return false;
    }
    let direction = |p: Pt| angle::of(p.vec() - arc.center.vec());
    let turned = angle::normalized(direction(p) - angle::normalized(direction(arc.arc.start)));
    let sweep = arc.sweep().0;
    if sweep < 0.0 { turned >= 360.0 + sweep } else { turned <= sweep }
}

fn anchors(item: Item<'_>) -> Vec<Pt> {
    match item {
        Item::Track(t) => vec![t.start, t.end],
        Item::Via(v) => vec![v.position],
        Item::Pad(_, p) => {
            let mut out: Vec<Pt> = match &p.stack {
                PadStack::Same(copper) => vec![pad_center(p, copper)],
                PadStack::FrontInnerBack { front, inner, back } => {
                    [front, inner, back].map(|copper| pad_center(p, copper)).to_vec()
                }
                PadStack::Custom(layers) => layers.iter().map(|(_, copper)| pad_center(p, copper)).collect(),
            };
            out.sort_unstable_by_key(|p| (p.x, p.y));
            out.dedup();
            out
        }
        Item::Shape(_, s) => of_drawing(&s.geometry, s.fill == Fill::Solid),
        _ => Vec::new(),
    }
}

fn of_drawing(g: &Geometry, is_filled: bool) -> Vec<Pt> {
    let of_box = |points: &[Pt]| crate::center_of(&Rect::of(points.iter().copied()));
    match g {
        Geometry::Circle { center, .. } | Geometry::Ellipse { center, .. } if is_filled => vec![*center],
        Geometry::Line(a, b) if is_filled => vec![pt((a.x + b.x) / 2, (a.y + b.y) / 2)],
        Geometry::Arc(arc) if is_filled => vec![ArcLine::drawn(*arc, 0).center],
        Geometry::Polygon(c) if is_filled => vec![of_box(c.points())],
        Geometry::Bezier(p) if is_filled => vec![of_box(p)],
        Geometry::Rect { a, b, angle, .. } => {
            let corners = [*a, pt(b.x, a.y), *b, pt(a.x, b.y)].map(|p| rotated(p - *a, angle.0) + *a);
            if is_filled { vec![of_box(&corners)] } else { corners.to_vec() }
        }
        Geometry::Line(a, b) => vec![*a, *b],
        Geometry::Circle { center, radius } => {
            let r = *radius;
            [pt(0, r), pt(r, 0), pt(0, -r), pt(-r, 0)].map(|p| *center + p).to_vec()
        }
        Geometry::Arc(arc) => {
            let arc = ArcLine::drawn(*arc, 0).arc;
            vec![arc.mid, arc.start, arc.end]
        }
        Geometry::Polygon(c) => c.points().to_vec(),
        Geometry::Bezier(p) => vec![p[0], p[3]],
        Geometry::Ellipse { center, major, minor, rotation, arc } => {
            let (sin, cos) = rotation.0.to_radians().sin_cos();
            let at = |x: f64, y: f64| *center + Vec2::new(x * cos - y * sin, x * sin + y * cos).round();
            let (a, b) = (*major as f64, *minor as f64);
            match arc {
                None => vec![at(a, 0.0), at(-a, 0.0), at(0.0, b), at(0.0, -b)],
                Some((from, to)) => {
                    let from = from.0.to_radians();
                    let to = to.0.to_radians();
                    let to = if to < from { to + std::f64::consts::TAU } else { to };
                    [from, to, 0.5 * (from + to)].map(|t| at(a * t.cos(), b * t.sin())).to_vec()
                }
            }
        }
    }
}
