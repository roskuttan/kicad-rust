//! The zones of a board, and which parts of their outlines they may fill.

use crate::corners::smooth;
use crate::site::Site;
use ecad_board::{Footprint, Layer, LayerSet, Pour, Zone, ZoneCorners};
use ecad_geom::{Nm, Rect};
use ecad_poly::{Corners, PolySet};
use ecad_rules::Item;
use ecad_shape::{Shape, polygon};
use std::cmp::Ordering;

/// Zones this much apart still count as neighbours.
pub(crate) const NEIGHBOURS: Nm = 1000;

/// A zone with its outline.
pub(crate) struct Plot<'a> {
    pub zone: &'a Zone,
    pub item: Item<'a>,
    pub outline: PolySet,
    /// The same, for questions about distances.
    shape: Shape,
    pub bounds: Rect,
    /// Without those that the board does not have.
    pub layers: LayerSet,
    id: [u8; 16],
    /// Too few corners to be filled.
    pub is_broken: bool,
}

/// What a zone may cover on a layer.
pub(crate) struct Extent {
    /// Copper ends here.
    pub limit: PolySet,
    /// Reaches into the zones of the same net that the limit cuts it off from, so that the copper
    /// is not rounded there.
    pub wide: PolySet,
}

impl<'a> Plot<'a> {
    pub fn new(owner: Option<&'a Footprint>, zone: &'a Zone, id: &str, enabled: LayerSet) -> Plot<'a> {
        let outline = polygon::outline(&zone.outline);
        let layers = zone.layers & enabled;
        Plot {
            zone,
            layers: if owner.is_some() || layers.is_empty() { zone.layers } else { layers },
            item: Item::Zone(owner, zone),
            shape: Shape::Area(outline.clone().into()),
            bounds: outline.bounds(),
            id: number(id),
            is_broken: outline.rings().map(Vec::len).sum::<usize>() <= 2,
            outline,
        }
    }

    pub fn is_area(&self) -> bool {
        self.zone.keepout.is_some()
    }

    pub fn is_teardrop(&self) -> bool {
        self.zone.teardrop.is_some()
    }

    /// Whether zones may not pour copper in this area.
    pub fn forbids_copper(&self) -> bool {
        self.zone.keepout.is_some_and(|k| k.copper)
    }

    pub fn is_solid(&self) -> bool {
        self.zone.pour == Pour::Solid
    }

    pub fn is_same_net(&self, other: &Plot) -> bool {
        self.zone.net == other.zone.net
    }

    /// Whether this zone is filled before the other one, which must then keep away from it.
    pub fn goes_before(&self, other: &Plot) -> bool {
        let teardrop = |p: &Plot| p.zone.teardrop.is_some();
        let order = teardrop(self).cmp(&teardrop(other));
        let order = order.then(self.zone.priority.cmp(&other.zone.priority));
        order.then(self.id.cmp(&other.id)).then(self.zone.net.cmp(&other.zone.net)) == Ordering::Greater
    }

    pub fn corner_size(&self) -> Nm {
        match self.zone.corners {
            ZoneCorners::Sharp => 0,
            ZoneCorners::Cut(size) | ZoneCorners::Round(size) => size,
        }
    }

    /// Whether its corners change. Teardrops keep theirs.
    pub fn is_smoothed(&self) -> bool {
        !self.is_teardrop() && self.zone.corners != ZoneCorners::Sharp
    }
}

/// The value of an id, which old files give as only eight digits.
fn number(id: &str) -> [u8; 16] {
    let digits = id.bytes().filter_map(|b| (b as char).to_digit(16));
    let value = digits.fold(0u128, |v, d| v << 4 | d as u128);
    value.to_be_bytes()
}

impl Site<'_> {
    /// Whether `other` can take copper away from `plot`.
    pub fn may_interact(&self, plot: &Plot, other: &Plot) -> bool {
        let reach = self.reach(plot, other);
        plot.bounds.grown(reach).touches(&other.bounds) && plot.shape.touches(&other.shape, reach)
    }

    fn reach(&self, plot: &Plot, other: &Plot) -> Nm {
        let corners = if self.setup.zone_external_fillets { plot.corner_size() + other.corner_size() } else { 0 };
        self.widest_reach(plot) - plot.corner_size() - self.widest_corner + corners
    }

    /// How far away from a zone others may matter.
    pub fn widest_reach(&self, plot: &Plot) -> Nm {
        let corners = plot.corner_size() + self.widest_corner;
        self.worst_clearance + crate::EXTRA_CLEARANCE + self.max_error + plot.zone.min_thickness + corners
    }

    /// What a zone may fill on a layer.
    pub fn extent(&self, plot: &Plot, layer: Layer) -> Extent {
        let max_error = self.max_error;
        let corners = if plot.is_smoothed() { plot.zone.corners } else { ZoneCorners::Sharp };
        let smooth = |set: &mut PolySet| smooth(set, corners, max_error);
        let grows = self.setup.zone_external_fillets;
        let mut limit = plot.outline.clone();
        if grows && corners != ZoneCorners::Sharp {
            smooth(&mut limit);
            limit.union(&plot.outline);
        }

        // Corners where zones of one net meet are not smoothed, so they count as one here.
        let near = plot.bounds.grown(NEIGHBOURS);
        let others = self.plots[..self.board.zones.len()].iter();
        let others = others.filter(|p| {
            !std::ptr::eq(*p, plot)
                && p.layers.contains(layer)
                && !p.is_area()
                && !p.is_teardrop()
                && p.bounds.touches(&near)
        });
        let (same, different): (Vec<&Plot>, Vec<&Plot>) = others.partition(|p| p.is_same_net(plot));
        let mut wide = plot.outline.clone();
        for same in same.into_iter().filter(|p| plot.shape.touches(&p.shape, 0)) {
            let mut between = PolySet::new();
            let nearer = different.iter().filter(|p| p.goes_before(same) && p.bounds.touches(&same.bounds));
            nearer.for_each(|p| between.union(&p.outline));
            let is_apart = !between.is_empty() && {
                let mut rest = plot.outline.clone();
                rest.subtract(&between);
                rest.is_empty()
            };
            if !is_apart {
                wide.union(&same.outline);
            }
        }
        if let Some(edge) = &self.edge {
            wide.intersect(edge);
        }
        let joined = wide.clone();
        smooth(&mut wide);

        let mut around = limit.clone();
        around.inflate(plot.zone.min_thickness, Corners::RoundAll, max_error);
        if !grows {
            around.intersect(&joined);
        }
        let mut inside = wide.clone();
        inside.intersect(&limit);
        wide.intersect(&around);
        Extent { limit: inside, wide }
    }
}
