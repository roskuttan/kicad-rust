//! The straight parts of tracks that can get a shape, with the room beside them.

use super::fit::FINE;
use super::room::{Base, Outline, Room, outlines};
use crate::hull::track_hull;
use crate::item::{Kinds, Net};
use crate::line::Line;
use crate::pair::facing;
use crate::seg::{Line as _, seg};
use crate::world::{ItemId, NodeId, World};
use ecad_geom::{Nm, Pt, Rect};
use ecad_poly::Segment;
use std::collections::{HashMap, HashSet};

/// One side of a line, or the middle between two sides of a pair.
#[derive(Clone, Debug)]
pub struct Field {
    pub base: Segment,
    /// How far each line is to the left of the base.
    pub offs: Vec<f64>,
    /// The lines and their sides, one or two.
    pub parts: Vec<(usize, usize)>,
}

impl Field {
    /// From the outer edge of one line to that of the other.
    pub fn body(&self, lines: &[Line]) -> f64 {
        let off = self.offs.iter().fold(0.0, |a: f64, b| a.max(b.abs()));
        2.0 * off + f64::from(lines[self.parts[0].0].width)
    }

    pub fn off(&self) -> f64 {
        self.offs[0].abs()
    }

    /// The gap between the lines of a pair.
    pub fn gap(&self, lines: &[Line]) -> Option<f64> {
        (self.parts.len() == 2).then(|| 2.0 * self.off() - f64::from(lines[self.parts[0].0].width))
    }
}

/// Every side of single lines that is long enough to matter.
pub fn single(lines: &[Line]) -> Vec<Field> {
    let sides = lines.iter().enumerate().flat_map(|(i, line)| {
        let sides = (0..line.chain.sides()).filter(|&s| !line.chain.is_arc_side(s));
        sides.map(move |s| Field { base: line.chain.side(s), offs: vec![0.0], parts: vec![(i, s)] })
    });
    let least = |f: &Field| f.base.length() > 6 * lines[f.parts[0].0].width;
    sides.filter(least).collect()
}

/// Where the lines of a pair run side by side. The first `count` lines are those of one net.
pub fn paired(lines: &[Line], count: usize) -> Vec<Field> {
    let mut fields = Vec::new();
    for (i, a) in lines[..count].iter().enumerate() {
        for s in (0..a.chain.sides()).filter(|&s| !a.chain.is_arc_side(s)) {
            let side = a.chain.side(s);
            for (j, b) in lines.iter().enumerate().skip(count) {
                if b.layers != a.layers || b.width != a.width {
                    continue;
                }
                for t in (0..b.chain.sides()).filter(|&t| !b.chain.is_arc_side(t)) {
                    fields.extend(between_sides(a.width, side, (i, s), b.chain.side(t), (j, t)));
                }
            }
        }
    }
    fields
}

fn between_sides(
    width: Nm,
    a: Segment,
    a_part: (usize, usize),
    b: Segment,
    b_part: (usize, usize),
) -> Option<Field> {
    // Further apart they are no pair.
    let reach = 4 * width + 300_000;
    let (u, v) = ((a.b - a.a).vec(), (b.b - b.a).vec());
    if u.cross(v).abs() > 1e-3 * u.length() * v.length() || a.line_distance(b.a) > reach {
        return None;
    }
    let [on_a, on_b] = facing(&a, &b)?;
    let middle = |p: Pt, q: Pt| (p.vec() + q.vec()).scaled(0.5).round();
    let base = seg(middle(on_a.a, on_b.a), middle(on_a.b, on_b.b));
    let off = Base::new(&base).place(on_a.a.vec()).y;
    let is_long = base.length() > 6 * width && 2.0 * off.abs() > f64::from(width);
    is_long.then(|| Field { base, offs: vec![off, -off], parts: vec![a_part, b_part] })
}

/// What a room is asked for.
pub struct Wanted<'a> {
    pub lines: &'a [Line],
    /// What the lines are made of.
    pub own: &'a HashSet<ItemId>,
    /// The shapes that were laid already.
    pub laid: &'a [Segment],
    /// Distances that are known to be at least so large.
    pub learned: &'a HashMap<ItemId, Nm>,
    /// Between the edges of two legs, and to everything else of the same net.
    pub apart: Nm,
    pub step: f64,
    pub height: f64,
    /// Things that can be pushed away don't count.
    pub pushes: bool,
}

impl Wanted<'_> {
    /// The room beside a field, with everything taken out of it that is in the way.
    pub fn room(&self, world: &World, node: NodeId, field: &Field) -> Room {
        let base = Base::new(&field.base);
        let mut room = Room::new(base, self.step, self.height);
        let body = field.body(self.lines).ceil() as Nm;
        let line = &self.lines[field.parts[0].0];
        let reach = self.height as Nm + body + self.apart;
        let area = Rect::of([field.base.a, field.base.b]).grown(reach);
        let nets: Vec<Net> = field.parts.iter().map(|p| self.lines[p.0].net).collect();
        let heads: Vec<_> = field.parts.iter().map(|p| self.lines[p.0].track(field.base)).collect();
        for id in world.around(node, &area, line.layer()) {
            if self.own.contains(&id.whole()) {
                continue;
            }
            let item = world.item(id);
            if self.pushes && item.kind.any_of(Kinds::TRACK.or(Kinds::VIA)) && !item.is_locked() {
                continue;
            }
            let ruled = heads.iter().filter_map(|h| world.distance_for(id, &h.into())).max();
            let own = (nets.contains(&item.net) && !id.is_hole()).then_some(self.apart);
            let learned = self.learned.get(&id).copied();
            let Some(clearance) = ruled.max(own).max(learned) else { continue };
            for outline in outlines(&world.thing(id), clearance, body, line.layer()) {
                room.block(&outline);
            }
        }
        for (i, line) in self.lines.iter().enumerate() {
            for s in (0..line.chain.sides()).filter(|&s| !field.parts.contains(&(i, s))) {
                self.keep_off(&mut room, &line.chain.side(s), line.width, body, &area);
            }
        }
        for side in self.laid {
            self.keep_off(&mut room, side, line.width, body, &area);
        }
        room
    }

    fn keep_off(&self, room: &mut Room, side: &Segment, width: Nm, body: Nm, area: &Rect) {
        if Rect::of([side.a, side.b]).touches(area) {
            let outline: Outline =
                vec![track_hull(side, width, self.apart, body).points().to_vec()];
            room.block(&outline);
        }
    }
}

/// So many pieces a room has for each distance between legs.
pub fn step_for(space: f64) -> f64 {
    space / FINE as f64
}
