//! Openings of the solder mask that reach over more than their own pad. Copper of another net in
//! one would lie bare, and solder could join the two.

use crate::item::{Forbids, Item, Layers, Net, Traits};
use crate::places::Place;
use crate::router::Router;
use crate::triangle::triangles;
use crate::world::{ItemId, ROOT, Search};
use crate::seg::seg;
use ecad_board::{Footprint, Layer, NetId, PadKind};
use ecad_geom::{Nm, Rect};
use ecad_rules::Item as OnBoard;
use ecad_poly::Fit;
use ecad_shape::Shape;
use ecad_shape::item::Outlines;

/// The least distance to an opening, so that rounding does not matter.
const LEAST: Nm = 1_000;

impl Router<'_> {
    /// Puts areas in the world that keep new tracks and vias out of the openings around some pads,
    /// but for the net of the pad that an opening is for.
    pub(super) fn cover_openings(&mut self, pads: &[Place]) -> Vec<ItemId> {
        let board = self.checker.board;
        let outlines = Outlines::new(board, self.checker.rules);
        let near = {
            let at = pads.iter().filter_map(|p| match *p {
                Place::Pad(f, i) => Some(board.footprints[f as usize].pads[i as usize].position),
                _ => None,
            });
            at.fold(Rect::EMPTY, |r, p| r.union(Rect::of([p]))).grown(5_000_000)
        };
        let room = self.checker.rules.settings.setup.mask_to_copper.max(LEAST);
        let mut found: Vec<Item> = Vec::new();
        for (mask, copper) in [(Layer::F_MASK, Layer::F_CU), (Layer::B_MASK, Layer::B_CU)] {
            let Some(layer) = self.layers.number(copper) else { continue };
            for item in OnBoard::all(board) {
                let is_open = match item {
                    OnBoard::Pad(_, p) => p.kind != PadKind::Mechanical && p.layers.contains(mask) && near.contains(p.position),
                    OnBoard::Shape(_, s) => s.layers.contains(mask),
                    _ => false,
                };
                if !is_open {
                    continue;
                }
                let growth = outlines.mask_growth(item, mask);
                let own = item.net().filter(|n| *n != NetId::NONE && outlines.has_copper(item, copper));
                if let (Some(net), OnBoard::Pad(_, p)) = (own, item) {
                    let track = |n| Item::segment(seg(p.position, p.position), 1, n, layer);
                    let (a, b) = (track(Net::new(net.0)), track(Net::NONE));
                    let gap = self.world.clearance(&(&a).into(), &(&b).into(), &Search { with_epsilon: false, ..Search::default() });
                    if gap >= growth + room {
                        continue;
                    }
                }
                let opening = outlines.polygons(item, mask, growth, Fit::Outside);
                let bounds = opening.bounds();
                if opening.is_empty() || !bounds.touches(&near) {
                    continue;
                }
                // Without copper of its own it is for the pads in it.
                let of_part = |f: &&Footprint| own.is_none() && item.footprint().is_none_or(|g| g.node == f.node);
                let inside = board.footprints.iter().filter(of_part).flat_map(|f| f.pads.iter().map(move |p| OnBoard::Pad(f, p)));
                let inside = inside.filter(|p| {
                    outlines.has_copper(*p, copper) && outlines.shape(*p, copper).bounds().touches(&bounds) && {
                        let mut both = outlines.polygons(*p, copper, 0, Fit::Outside);
                        both.intersect(&opening);
                        !both.is_empty()
                    }
                });
                let mut nets: Vec<NetId> = own.into_iter().chain(inside.filter_map(|p| p.net())).collect();
                nets.sort_unstable();
                nets.dedup();
                // One around several pads, as at the fingers of a card, joins them anyway.
                if nets.len() > 1 {
                    continue;
                }
                let net = nets.first().map_or(Net::NONE, |n| Net::new(n.0));
                let traits = Traits { area: Some(Forbids { tracks: true, vias: true }), ..Traits::default() };
                for t in triangles(&outlines.polygons(item, mask, growth + room, Fit::Outside)) {
                    let shape = Shape::Polygon(t.to_vec());
                    let solid = Item::solid(t[0], shape, net, Layers::one(layer));
                    found.push(Item { routable: false, traits, ..solid });
                }
            }
        }
        found.into_iter().map(|i| self.world.add(ROOT, i)).collect()
    }
}
