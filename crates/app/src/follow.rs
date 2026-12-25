//! Tracks that stay joined to what moves.

use crate::document::Document;
use crate::moving::Step;
use ecad_board::{Edit, EditError, Layer, NetId, ViaKind};
use ecad_edit::values::set_point;
use ecad_geom::{Pt, Rect, Vec2, pt};
use ecad_scene::{Bar, Scene, Sheet, Source, Surface};
use ecad_sexpr::NodeId;
use std::collections::{BTreeSet, HashSet};

/// A track with one end on something that moves.
struct Loose {
    /// The track it is, or whose looks it gets if it is new.
    node: NodeId,
    is_new: bool,
    is_arc: bool,
    layer: Layer,
    width: i32,
    /// The end that stays.
    fixed: Pt,
    /// The end that goes along, where it was.
    held: Pt,
    /// Whether what holds it is still on this layer when it is flipped.
    both_sides: bool,
}

/// What goes along with things that move, and is not one of them.
#[derive(Default)]
pub(crate) struct Followers {
    /// Items that move as they are: vias in pads, and tracks with both ends on what moves.
    pub carried: Vec<u32>,
    loose: Vec<Loose>,
    /// Items that are drawn anew all the time.
    pub replaced: Vec<u32>,
    /// Pads that need no line to show where their net goes on.
    pub tied: HashSet<(u32, u32)>,
}

/// Where a point goes.
pub(crate) struct Way<'a> {
    pub steps: &'a [Step],
    pub about: Pt,
    pub by: Pt,
}

impl Way<'_> {
    pub fn of(&self, p: Pt) -> Pt {
        self.steps.iter().fold(p, |p, s| s.point(p, self.about)) + self.by
    }

    /// Takes things there that move as they are.
    pub fn apply(&self, e: &mut Edit, nodes: &[NodeId]) -> Result<(), EditError> {
        self.steps.iter().try_for_each(|s| s.apply(e, nodes, self.about))?;
        if self.by == pt(0, 0) { Ok(()) } else { e.translate(nodes, self.by) }
    }

    pub fn flips(&self) -> bool {
        self.steps.iter().filter(|s| !matches!(s, Step::Turn(_))).count() % 2 == 1
    }
}

impl Followers {
    /// Finds what is joined to some items, which are in order.
    pub fn of(doc: &Document, items: &[u32]) -> Followers {
        let mut out = Followers::default();
        let nets: BTreeSet<u32> = items.iter().map(|&i| doc.item(i).net.0).collect();
        let nets: Vec<NetId> = nets.into_iter().map(NetId).filter(|n| *n != NetId::NONE).collect();
        let bounds = |items: &[u32]| {
            items.iter().fold(Rect::EMPTY, |r, &i| r.union(doc.index.boxes[i as usize]))
        };
        let mut moving: HashSet<u32> = items.iter().copied().collect();

        // Vias in the pads of a part belong to the part.
        let area = bounds(items);
        let on_board = nets.iter().flat_map(|n| doc.net_items(*n)).copied();
        let near: Vec<u32> = on_board
            .filter(|i| !moving.contains(i) && doc.index.boxes[*i as usize].touches(&area))
            .collect();
        for &i in &near {
            let Source::Via(v) = doc.item(i).source else { continue };
            let via = &doc.board.vias[v as usize];
            let layers = [via.top, via.bottom];
            let mut pads = layers.iter().flat_map(|l| doc.joined(via.position, *l, via.net));
            let pad = pads.find_map(|p| match doc.item(p).source {
                Source::Pad { footprint, pad } if moving.contains(&p) => Some((footprint, pad)),
                _ => None,
            });
            if let Some(pad) = pad.filter(|_| !via.locked) {
                out.carried.push(i);
                out.tied.insert(pad);
            }
        }
        moving.extend(&out.carried);

        let held_by = |p: Pt, layer: Layer, net: NetId| {
            let all = doc.joined(p, layer, net);
            // A pad or via holds better than the end of a track.
            let holds = |i: &u32| moving.contains(i);
            all.into_iter()
                .filter(holds)
                .min_by_key(|i| matches!(doc.item(*i).source, Source::Track(_)))
        };
        let mut both = Vec::new();
        for &i in &near {
            let Source::Track(t) = doc.item(i).source else { continue };
            let t = &doc.board.tracks[t as usize];
            if t.locked {
                continue;
            }
            let ends = [t.start, t.end].map(|p| held_by(p, t.layer, t.net));
            for by in ends.into_iter().flatten() {
                if let Source::Pad { footprint, pad } = doc.item(by).source {
                    out.tied.insert((footprint, pad));
                }
            }
            let (by, held, fixed) = match ends {
                [Some(_), Some(_)] => {
                    both.push(i);
                    continue;
                }
                [Some(by), None] => (by, t.start, t.end),
                [None, Some(by)] => (by, t.end, t.start),
                [None, None] => continue,
            };
            out.replaced.push(i);
            out.loose.push(Loose {
                node: t.node,
                is_new: false,
                is_arc: t.mid.is_some(),
                layer: t.layer,
                width: t.width,
                fixed,
                held,
                both_sides: doc.is_on_both(by, t.layer),
            });
        }

        // Where a track leaves something that stays, a new one goes there.
        let mut left = HashSet::new();
        for &i in items {
            let Source::Track(t) = doc.item(i).source else { continue };
            let t = &doc.board.tracks[t as usize];
            for p in [t.start, t.end] {
                let stays =
                    |i: &u32| !moving.contains(i) && !both.contains(i) && !out.replaced.contains(i);
                if t.net != NetId::NONE
                    && doc.joined(p, t.layer, t.net).iter().any(stays)
                    && left.insert((p, t.layer))
                {
                    out.loose.push(Loose {
                        node: t.node,
                        is_new: true,
                        is_arc: t.mid.is_some(),
                        layer: t.layer,
                        width: t.width,
                        fixed: p,
                        held: p,
                        both_sides: false,
                    });
                }
            }
        }
        out.carried.extend(both);
        out.carried.sort_unstable();
        out
    }

    pub fn is_empty(&self) -> bool {
        self.loose.is_empty()
    }

    /// The tracks as they run while things are on their way.
    pub fn shapes(&self, way: &Way) -> Scene {
        let mut sheets: Vec<Sheet> = Vec::new();
        for l in &self.loose {
            let path = l.path(way).unwrap_or(if l.is_new { vec![] } else { vec![l.fixed, l.held] });
            let surface = Surface::Layer(l.layer);
            let at = sheets.iter().position(|s| s.surface == surface).unwrap_or_else(|| {
                let (bars, vertices, indices) = (Vec::new(), Vec::new(), Vec::new());
                sheets.push(Sheet { surface, bars, vertices, indices });
                sheets.len() - 1
            });
            sheets[at].bars.extend(path.windows(2).map(|w| bar(w[0], w[1], l.width)));
        }
        Scene {
            sheets,
            tiles: Vec::new(),
            items: Vec::new(),
            bounds: Rect::EMPTY,
            bad_outlines: Vec::new(),
        }
    }

    /// The tracks that get another form.
    pub fn pulled(&self) -> Vec<NodeId> {
        self.loose.iter().filter(|l| !l.is_new).map(|l| l.node).collect()
    }

    /// Changes the tracks in the board.
    pub fn apply(&self, e: &mut Edit, way: &Way) -> Result<(), EditError> {
        for l in &self.loose {
            let Some(path) = l.path(way) else { continue };
            if path.len() < 2 {
                if !l.is_new {
                    e.delete(&[l.node])?;
                }
                continue;
            }
            let pieces = path.windows(2).enumerate();
            for (i, w) in pieces {
                let node = if i > 0 || l.is_new { e.duplicate(&[l.node])?[0] } else { l.node };
                e.change(node, |doc| {
                    if l.is_arc {
                        if let Some(head) = doc.children(node).next() {
                            doc.set_atom(head, "segment");
                        }
                        doc.remove_where(node, |doc, n| doc.head(n) == Some("mid"));
                    }
                    for (name, p) in [("start", w[0]), ("end", w[1])] {
                        if let Some(n) = doc.find(node, name) {
                            set_point(doc, n, p);
                        }
                    }
                })?;
            }
        }
        Ok(())
    }
}

impl Loose {
    /// The corners of the track from the end that stays, or `None` if it stays as it is.
    fn path(&self, way: &Way) -> Option<Vec<Pt>> {
        let to = way.of(self.held);
        if to == self.held || (way.flips() && !self.both_sides) {
            return None;
        }
        Some(path(self.fixed, to, self.held - self.fixed))
    }
}

/// A way in steps of 45 degrees that starts as near as it can to the direction `first`. A track
/// that was not at such an angle is not forced into it.
fn path(from: Pt, to: Pt, first: Pt) -> Vec<Pt> {
    if from == to {
        return vec![from];
    }
    let straight = |d: Pt| d.x == 0 || d.y == 0 || d.x.abs() == d.y.abs();
    let d = to - from;
    if straight(d) || !straight(first) {
        return vec![from, to];
    }
    let both = d.x.abs().min(d.y.abs());
    let slant = pt(both * d.x.signum(), both * d.y.signum());
    let fits = |leg: Pt| leg.vec().dot(first.vec()) / leg.vec().length();
    let corner = if fits(slant) > fits(d - slant) { from + slant } else { to - slant };
    vec![from, corner, to]
}

fn bar(a: Pt, b: Pt, width: i32) -> Bar {
    let d = b.vec() - a.vec();
    let (length, half) = (d.length(), width as f64 / 2.0);
    let along = if length > 0.0 { d.scaled(0.5 + half / length) } else { Vec2::new(half, 0.0) };
    let c = (a.vec() + d.scaled(0.5)).round();
    Bar {
        center: [c.x, c.y],
        along: [along.x as f32, along.y as f32],
        across: half as f32,
        radius: half as f32,
        item: 0,
    }
}

impl Document {
    /// Pads, vias and tracks of a net that have copper at a point.
    fn joined(&self, at: Pt, layer: Layer, net: NetId) -> Vec<u32> {
        let mut found = Vec::new();
        self.index.near(&self.scene, Surface::Layer(layer), at, 0.0, |h| {
            let item = self.item(h.item);
            let joins =
                matches!(item.source, Source::Pad { .. } | Source::Via(_) | Source::Track(_));
            if joins && item.net == net && !found.contains(&h.item) {
                found.push(h.item);
            }
        });
        found
    }

    /// Whether a pad or via that has copper on a layer still has some there once it is flipped.
    fn is_on_both(&self, item: u32, layer: Layer) -> bool {
        match self.item(item).source {
            Source::Pad { footprint, pad } => {
                let pad = &self.board.footprints[footprint as usize].pads[pad as usize];
                pad.layers.contains(self.board.opposite(layer))
            }
            Source::Via(v) => self.board.vias[v as usize].kind == ViaKind::Through,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_way_starts_as_the_track_did_and_bends_once() {
        let right = pt(10, 0);
        assert_eq!(path(pt(0, 0), pt(10, 0), right), [pt(0, 0), pt(10, 0)]);
        assert_eq!(path(pt(0, 0), pt(10, 4), right), [pt(0, 0), pt(6, 0), pt(10, 4)]);
        assert_eq!(path(pt(0, 0), pt(10, 4), pt(5, 5)), [pt(0, 0), pt(4, 4), pt(10, 4)]);
        assert_eq!(path(pt(0, 0), pt(-3, 9), pt(0, 2)), [pt(0, 0), pt(0, 6), pt(-3, 9)]);
        assert_eq!(path(pt(0, 0), pt(10, 4), pt(7, 2)), [pt(0, 0), pt(10, 4)]);
        assert_eq!(path(pt(3, 3), pt(3, 3), right), [pt(3, 3)]);
    }
}
