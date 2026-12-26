//! Finds what the pointer is on.

use crate::item::{Item, Kinds, Layers, Net, Thing};
use crate::places::Place;
use crate::router::{Action, Router};
use crate::seg::{Line as _, distance_sq, seg};
use crate::settings::Mode;
use crate::world::{ItemId, ROOT, Search};
use ecad_board::{Layer, LayerSet, NetId};
use ecad_geom::{Nm, Pt, Vec2, pt};
use ecad_poly::Segment;
use ecad_shape::Shape;
use std::collections::HashSet;

/// How far the sides that stand for an arc may be off.
const FINE: Nm = 50;

/// A point, and what a track that comes there should connect to.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Spot {
    pub at: Pt,
    pub item: Option<ItemId>,
}

impl From<Pt> for Spot {
    fn from(at: Pt) -> Spot {
        Spot { at, item: None }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Grid {
    pub origin: Pt,
    pub step: f64,
}

impl Grid {
    pub fn nearest(&self, p: Pt) -> Pt {
        let on = |v: Nm, from: Nm| {
            ((v as f64 - from as f64) / self.step).round() * self.step + from as f64
        };
        Vec2::new(on(p.x, self.origin.x), on(p.y, self.origin.y)).round()
    }
}

/// What the user points at.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pointer {
    pub at: Pt,
    /// How far away something may be if there is nothing right below the pointer.
    pub reach: Nm,
    pub grid: Option<Grid>,
    /// Go to pads, vias and tracks nearby.
    pub snaps: bool,
    /// The active layer, whose items come first.
    pub layer: Layer,
    pub shown: LayerSet,
}

/// What to look for.
struct Wanted {
    nets: Option<Vec<Net>>,
    layer: Option<i16>,
}

impl Router<'_> {
    /// Where a track starts or ends if the user clicks now.
    pub fn spot(&self, pointer: &Pointer) -> Spot {
        let free = || Spot::from(pointer.grid.map_or(pointer.at, |g| g.nearest(pointer.at)));
        if !pointer.snaps {
            return free();
        }
        let wanted = match &self.action {
            Action::None => Wanted { nets: None, layer: None },
            Action::Route(p) => {
                let own = p.nets();
                let ignores = self.settings.mode == Mode::MarkObstacles;
                if !ignores && own[0] == Net::NONE {
                    return free();
                }
                let nets = Some(own).filter(|n| n[0].code().is_some_and(|c| c > 0));
                Wanted { nets, layer: (!p.is_placing_via()).then_some(p.layer()) }
            }
            Action::Drag(d) => Wanted { nets: Some(d.nets()[..1].to_vec()), layer: d.layer() },
            Action::Tune(_) | Action::Carry(_) => return free(),
        };
        let item = self.pick(pointer, &wanted).filter(|&id| match &self.action {
            // The pointer would stick to where the dragged thing was.
            Action::Drag(d) => !d.is_origin(&self.world, id),
            _ => true,
        });
        let Some(id) = item else { return free() };
        Spot { at: self.point_on(self.world.item(id), pointer), item }
    }

    /// The point of a certain thing that is nearest to the pointer, to drag it from there.
    pub fn spot_on(&self, place: Place, pointer: &Pointer) -> Option<Spot> {
        let origin = self.places.iter().position(|&p| p == place)? as u32;
        let is_it = |id: &ItemId| self.world.item(*id).parent == Some(origin);
        let id = self.world.placed().find(is_it)?;
        Some(Spot { at: self.point_on(self.world.item(id), pointer), item: Some(id) })
    }

    /// What the router has for these things of the board, also what became of them.
    pub fn items_of(&self, places: &[Place]) -> Vec<ItemId> {
        let all = self.places.iter().enumerate().filter(|(_, p)| places.contains(p));
        let origins: HashSet<u32> = all.map(|(i, _)| i as u32).collect();
        let is_one = |id: &ItemId| {
            let item = self.world.item(*id);
            let origin = item.parent.or(item.source);
            !id.is_hole() && origin.is_some_and(|p| origins.contains(&p))
        };
        self.world.placed().filter(is_one).collect()
    }

    /// The thing on the board that belongs to a spot. None if it is new.
    pub fn place(&self, item: ItemId) -> Option<Place> {
        self.world.item(item).parent.map(|p| self.places[p as usize])
    }

    pub fn net_of(&self, item: ItemId) -> NetId {
        NetId(self.world.item(item).net.code().unwrap_or(0))
    }

    /// Pads and vias come before tracks, and what is on the active layer before others.
    fn pick(&self, pointer: &Pointer, wanted: &Wanted) -> Option<ItemId> {
        let top = wanted.layer.or_else(|| self.layers.number(pointer.layer));
        let shown = |i: &Item| self.layers.numbers(pointer.shown).any(|l| i.layers.has(l));
        let mut best: [Option<(i64, ItemId)>; 5] = [None; 5];
        for reach in [0, pointer.reach] {
            for id in self.near(pointer.at, reach) {
                let item = self.world.item(id);
                if !item.routable || item.traits.is_virtual || !shown(item) {
                    continue;
                }
                let on_top = top.is_some_and(|l| item.layers.has(l));
                let mut offer = |class: usize, distance: i64| {
                    if best[class].is_none_or(|b| distance < b.0) {
                        best[class] = Some((distance, id));
                    }
                };
                let distance = |p: Pt| distance_sq(p, pointer.at);
                if wanted.nets.as_ref().is_none_or(|n| n.contains(&item.net)) {
                    let (class, distance) = if item.is_track() {
                        (1, distance(item.anchor(0)).min(distance(item.anchor(1))))
                    } else {
                        let b = item.shape_on(top.unwrap_or(item.layers.start)).bounds();
                        (0, distance(crate::seg::halved(b.max - b.min) + b.min))
                    };
                    offer(class + 2, distance);
                    if on_top {
                        offer(class, distance);
                    }
                } else if item.kind == Kinds::SOLID && item.traits.free_pad {
                    if item.shape.contains(pointer.at) {
                        offer(0, 0);
                    }
                } else if item.net == Net::NONE
                    && self.settings.mode == Mode::MarkObstacles
                    && on_top
                {
                    offer(4, 0);
                }
            }
            if best.iter().any(Option::is_some) {
                break;
            }
        }
        let fits = |id: &ItemId| wanted.layer.is_none_or(|l| self.world.item(*id).layers.has(l));
        best.into_iter().flatten().map(|b| b.1).find(fits)
    }

    /// What lies at a point or near it, by age.
    fn near(&self, at: Pt, reach: Nm) -> Vec<ItemId> {
        let node = match &self.action {
            Action::Route(p) => p.current(),
            _ => ROOT,
        };
        if reach == 0 {
            return self.world.at_point(node, at);
        }
        let mut dot = Item::segment(seg(at, at), 1, Net::NONE, 0);
        dot.layers = Layers::ALL;
        let clearance = |_: &Thing, _: &Thing| Some(reach);
        let search = Search {
            other_nets_only: false,
            clearance: Some(&clearance),
            override_exempt: true,
            ..Search::any(Kinds::ANY)
        };
        let hits = self.world.hits(node, &(&dot).into(), &search);
        hits.into_iter().map(|h| h.item).filter(|id| !id.is_hole()).collect()
    }

    /// The point of an item to connect to.
    fn point_on(&self, item: &Item, pointer: &Pointer) -> Pt {
        let at = pointer.at;
        if !item.is_track() {
            let all = (0..item.anchor_count()).map(|i| item.anchor(i));
            return all.min_by_key(|&p| distance_sq(p, at)).unwrap_or(item.pos);
        }
        let ends = item.ends();
        let half = i64::from(item.width() / 2);
        let nearest =
            if distance_sq(ends.a, at) < distance_sq(ends.b, at) { ends.a } else { ends.b };
        if distance_sq(nearest, at) < half * half {
            return nearest;
        }
        let sides: Vec<Segment> = match &item.shape {
            Shape::Arc(arc) => arc.points(FINE).windows(2).map(|p| seg(p[0], p[1])).collect(),
            _ => vec![ends],
        };
        let Some(grid) = pointer.grid else {
            let all = sides.iter().map(|s| s.nearest(at));
            return all.min_by_key(|&p| distance_sq(p, at)).unwrap_or(nearest);
        };
        // Where the track crosses the lines of the grid and its diagonals.
        let aligned = grid.nearest(at);
        let mut best = (distance_sq(nearest, at), nearest);
        for (dx, dy) in [(1, 0), (0, 1), (1, 1), (1, -1)] {
            let line = seg(aligned, aligned + pt(dx, dy));
            let crossings = sides.iter().filter_map(|s| Some((s, s.lines_meet(&line)?)));
            for (_, p) in crossings.filter(|(s, p)| s.distance_sq_to(*p) <= 4) {
                best = best.min((distance_sq(p, aligned), p));
            }
        }
        best.1
    }
}
