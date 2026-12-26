//! Keeps teardrops away from other copper.

use crate::Flare;
use crate::aim::Aim;
use crate::outline::outline;
use crate::tracks::Tracks;
use ecad_board::{Layer, NetId, Track, Unconnected};
use ecad_geom::{Nm, round};
use ecad_poly::{PolySet, Ring};
use ecad_rules::{Checker, Item, Kind, TeardropStyle};
use ecad_shape::item::{Outlines, hole};
use ecad_shape::{Area, Shape, Tree};
use rayon::prelude::*;

/// Checks allow distances that are smaller than asked for by this much.
const DRC_EPSILON: Nm = 500;

/// What a teardrop is made for.
pub(crate) struct Job<'a> {
    pub source: &'a Track,
    /// A part of the track, if it goes through what it leads to.
    pub stub: Option<Track>,
    pub aim: Aim<'a>,
    pub style: TeardropStyle,
}

impl Job<'_> {
    pub fn track(&self) -> &Track {
        self.stub.as_ref().unwrap_or(self.source)
    }

    fn outline(&self, tracks: &Tracks, style: &TeardropStyle, max_error: Nm) -> Option<Ring> {
        outline(style, tracks, self.track(), self.source, &self.aim, max_error)
    }
}

struct Thing<'a> {
    item: Item<'a>,
    net: NetId,
    shape: Shape,
}

/// All copper on a layer apart from zones, and the teardrops found so far.
pub(crate) struct Sheet<'a> {
    layer: Layer,
    things: Vec<Thing<'a>>,
    tree: Tree,
    flares: Vec<(Area, Flare)>,
}

/// The copper of a pad or via, also if it depends on what will be connected.
fn shape_of(outlines: &Outlines, item: Item, layer: Layer) -> Shape {
    let may_come_back = |u: &Unconnected| matches!(u, Unconnected::KeepEnds | Unconnected::Remove);
    let has_copper = outlines.has_copper(item, layer)
        || match item {
            Item::Pad(_, p) => p.kind == ecad_board::PadKind::ThroughHole && may_come_back(&p.unconnected),
            Item::Via(v) => may_come_back(&v.unconnected),
            _ => false,
        };
    outlines.shape_with(item, layer, has_copper)
}

fn net_of(item: Item) -> NetId {
    match item {
        Item::Pad(_, p) => p.net,
        Item::Track(t) => t.net,
        Item::Via(v) => v.net,
        Item::Shape(_, s) => s.net,
        _ => NetId::NONE,
    }
}

impl<'a> Sheet<'a> {
    pub fn new(outlines: &Outlines<'a>, layer: Layer) -> Sheet<'a> {
        let has_layer = outlines.board.layers.iter().any(|l| l.layer == layer);
        let items = outlines.on(layer).filter(|item| match item {
            Item::Zone(..) | Item::Footprint(_) | Item::Other(..) | Item::Board => false,
            Item::Text(Some(_), t) => t.visible && (has_layer || t.field.is_none()),
            _ => true,
        });
        let items: Vec<Item> = items.collect();
        let things = items.into_par_iter().map(|item| {
            let mut shape = shape_of(outlines, item, layer);
            if let Item::Pad(..) = item
                && let Some((line, width)) = hole(item)
            {
                shape = Shape::Group(vec![shape, Shape::Track { line, width }]);
            }
            Thing { item, net: net_of(item), shape }
        });
        let things: Vec<Thing> = things.collect();
        let tree = Tree::new(&things.iter().map(|t| t.shape.bounds()).collect::<Vec<_>>());
        Sheet { layer, things, tree, flares: Vec::new() }
    }

    pub fn add(&mut self, flare: Flare) {
        self.flares.push((PolySet::from(flare.outline.clone()).into(), flare));
    }
}

/// Looks for teardrops that leave enough distance.
pub(crate) struct Fitter<'b, 'a> {
    pub outlines: &'b Outlines<'a>,
    pub check: &'b Checker<'a>,
    pub tracks: &'b Tracks<'a>,
    pub worst_clearance: Nm,
    pub max_error: Nm,
}

impl Fitter<'_, '_> {
    /// The teardrop as large as it should be, and whether it is far enough from everything but
    /// other teardrops.
    pub fn wanted(&self, job: &Job, sheet: &Sheet) -> Option<(Ring, bool)> {
        let ring = job.outline(self.tracks, &job.style, self.max_error)?;
        let is_free = Try::new(&ring).is_none_or(|t| !self.is_near_things(job, sheet, &t));
        Some((ring, is_free))
    }

    /// The largest teardrop that is far enough from everything.
    pub fn fitted(&self, job: &Job, sheet: &Sheet, (ring, is_free): (Ring, bool)) -> Option<Ring> {
        if is_free && Try::new(&ring).is_none_or(|t| !self.is_near_flares(job, sheet, &t)) {
            return Some(ring);
        }
        let wanted = round(job.aim.width as f64 * job.style.width_ratio);
        let mut high = if job.style.max_width > 0 { wanted.min(job.style.max_width) } else { wanted };
        let mut low = job.track().width;
        if low >= high {
            return None;
        }
        let with_width = |max_width: Nm| {
            let style = TeardropStyle { max_width, ..job.style.clone() };
            let ring = job.outline(self.tracks, &style, self.max_error)?;
            let is_near = |t: Try| self.is_near_things(job, sheet, &t) || self.is_near_flares(job, sheet, &t);
            (!Try::new(&ring).is_some_and(is_near)).then_some(ring)
        };
        let mut best = with_width(low)?;
        for _ in 0..4 {
            if high - low <= 1 {
                break;
            }
            let middle = low + (high - low) / 2;
            match with_width(middle) {
                Some(ring) => (best, low) = (ring, middle),
                None => high = middle,
            }
        }
        Some(best).filter(|b| !b.is_empty())
    }

    fn is_near_things(&self, job: &Job, sheet: &Sheet, new: &Try) -> bool {
        let mut is_near = false;
        sheet.tree.visit(&new.bounds.grown(self.worst_clearance), |i| {
            let Thing { item, net, shape } = &sheet.things[i];
            is_near = !item.is(job.aim.item)
                && !item.is(Item::Track(job.source))
                && self.is_near(job, sheet.layer, new, (*item, *net, shape));
            !is_near
        });
        is_near
    }

    fn is_near_flares(&self, job: &Job, sheet: &Sheet, new: &Try) -> bool {
        let near = new.bounds.grown(self.worst_clearance);
        let mut near = sheet.flares.iter().filter(|(area, _)| area.bounds().touches(&near));
        near.any(|(area, flare)| {
            let zone = flare.zone(self.outlines.board.doc.root());
            let shape = Shape::Area(area.clone());
            self.is_near(job, sheet.layer, new, (Item::Zone(None, &zone), flare.net, &shape))
        })
    }

    fn is_near(&self, job: &Job, layer: Layer, new: &Try, (item, net, shape): (Item, NetId, &Shape)) -> bool {
        let own = job.source.net;
        // What has no net belongs together if it touches.
        let is_same = match own {
            NetId::NONE => net == NetId::NONE && self.touches_ends(job, layer, shape),
            _ => net == own,
        };
        if is_same {
            return false;
        }
        let limit = self.check.eval(Kind::Clearance, Item::Track(job.source), Some(item), Some(layer));
        let clearance = (limit.map_or(0, |l| l.min()) - DRC_EPSILON).max(0);
        new.area.touches(shape, clearance)
    }

    fn touches_ends(&self, job: &Job, layer: Layer, shape: &Shape) -> bool {
        let tracks = [Some(job.source), job.stub.as_ref()].into_iter().flatten();
        shape_of(self.outlines, job.aim.item, layer).touches(shape, 0)
            || tracks.into_iter().any(|t| crate::tracks::shape(t).touches(shape, 0))
    }
}

/// A teardrop as distances are measured to it.
struct Try {
    area: Area,
    bounds: ecad_geom::Rect,
}

impl Try {
    /// `None` if it has no area.
    fn new(ring: &Ring) -> Option<Try> {
        if ring.len() < 3 {
            return None;
        }
        let mut set = PolySet::from(ring.clone());
        set.simplify();
        let area = Area::from(set);
        (!area.is_empty()).then(|| Try { bounds: area.bounds(), area })
    }
}
