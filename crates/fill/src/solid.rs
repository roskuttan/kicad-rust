//! Fills one zone on one layer, in the same steps as KiCad's `fillCopperZone`.

use crate::nearby::{Necks, connect};
use crate::plot::{Extent, Plot};
use crate::site::Site;
use crate::spokes::{TIP, meet};
use crate::Fills;
use ecad_board::{Layer, Pour};
use ecad_connect::Joins;
use ecad_geom::{Nm, Rect};
use ecad_poly::{Corners, PolySet};
use ecad_rules::{Item, Kind};
use ecad_shape::Area;

/// Zones shrink by this much less than half their smallest width, so that parts which are just
/// wide enough stay.
pub(crate) const SLACK: Nm = 1000;

/// What is needed to fill a zone again after zones next to it lost copper.
#[derive(Clone, Debug, Default)]
pub(crate) struct Draft {
    /// The copper before other zones take their share.
    pub whole: PolySet,
    /// The area of zones of the same net around it.
    pub apron: PolySet,
    /// Spokes that end in the copper of other zones, and the part of them that may be filled.
    pub missed: PolySet,
    pub missed_copper: PolySet,
    /// A hatched zone without its holes.
    pub solid: PolySet,
}

impl<'a> Site<'a> {
    /// How much a zone shrinks to lose the parts that are too thin. `None` if it does not.
    pub fn shrink(&self, plot: &Plot) -> Option<Nm> {
        let by = plot.zone.min_thickness / 2 - SLACK;
        (by > SLACK).then_some(by)
    }

    pub fn pour(&self, plot: &Plot<'a>, layer: Layer, joins: &Joins, fills: &Fills) -> (PolySet, Draft) {
        let max_error = self.max_error;
        let zone = plot.zone;
        let shrink = self.shrink(plot);
        let Extent { limit, wide } = self.extent(plot, layer);
        let mut fill = wide.clone();
        let reliefs = self.cut_reliefs(plot, layer, joins, &mut fill);
        let mut rings = PolySet::new();
        if let Pour::Hatch(_) = &zone.pour {
            rings = self.relief_rings(plot, layer, &reliefs.spoked, &wide, &mut fill);
        }
        let mut cuts = self.clearances(plot, layer, joins, &reliefs.apart, fills);

        let spokes = self.spokes(plot, layer, &reliefs.spoked);
        let zones = self.zone_clearances(plot, layer, fills);
        let mut missed = PolySet::new();
        if !spokes.is_empty() {
            let mut test = fill.clone();
            test.subtract(&cuts);
            if !zones.is_empty() {
                test.subtract(&zones);
            }
            if let Some(by) = shrink {
                test.inflate(-by, Corners::ChamferAll, max_error);
                test.inflate(by, Corners::ChamferAll, max_error);
            }
            let test = Area::from(test);
            let meets = meet(&spokes);
            let blocked = if plot.is_solid() { zones.bounds() } else { Rect::EMPTY };
            for (i, spoke) in spokes.iter().enumerate() {
                if test.contains(spoke[TIP]) || meets(i) {
                    fill.push(spoke.clone());
                } else if !zones.is_empty() && blocked.contains(spoke[TIP]) {
                    missed.push(spoke.clone());
                }
            }
        }
        fill.subtract(&cuts);
        if let Some(by) = shrink {
            fill.inflate(-by, Corners::ChamferAll, max_error);
            if !rings.is_empty() {
                rings.inflate(-by, Corners::ChamferAll, max_error);
            }
        }
        drop_blobs(&mut fill, zone.min_thickness);
        let mut solid = PolySet::new();
        match &zone.pour {
            Pour::Hatch(hatch) => {
                let mut around = rings.clone();
                around.union(&cuts);
                reliefs.solid.iter().for_each(|v| self.add_via(v, layer, &wide, &mut around));
                solid = fill.clone();
                if let Some(by) = shrink {
                    solid.inflate_joined(by, Corners::RoundAll, max_error);
                }
                solid.intersect(&limit);
                solid.subtract(&cuts);
                self.hatch(plot, hatch, layer, &mut fill, &around);
            }
            Pour::Thieving(look) => self.thieve(plot, look, layer, &mut fill),
            Pour::Solid => {
                let ruled = self.check.eval(Kind::ConnectionWidth, plot.item, None, Some(layer));
                let min_width = zone.min_thickness.max(ruled.map_or(0, |l| l.min()));
                fill.fracture();
                connect(&mut fill, zone.min_thickness, Some(Necks { holes: &mut cuts, min_width, max_error }));
            }
        }
        if let Some(by) = shrink {
            fill.inflate_joined(by, Corners::RoundAll, max_error);
        }
        fill.union(&rings);

        // Growing back must not add copper where none may be.
        for &item in reliefs.spoked.iter().filter(|i| matches!(i, Item::Pad(..))) {
            cuts.append(self.hole_area(item, 0));
        }
        fill.intersect(&limit);
        fill.subtract(&cuts);

        let mut missed_copper = missed.clone();
        if !missed.is_empty() {
            missed_copper.intersect(&limit);
            missed_copper.subtract(&cuts);
        }
        let mut apron = wide;
        apron.subtract(&limit);
        apron.subtract(&cuts);
        let draft = Draft { whole: fill.clone(), apron: apron.clone(), missed, missed_copper, solid };
        if !zones.is_empty() {
            fill.subtract(&zones);
            apron.subtract(&zones);
            self.drop_thin_parts(plot, &mut fill, &apron);
        }
        self.leave_to_higher_zones(plot, layer, &mut fill);
        drop_crumbs(&mut fill, max_error);
        fill.fracture();
        (fill, draft)
    }

    /// Takes away parts that became too thin where other zones cut into the copper.
    pub fn drop_thin_parts(&self, plot: &Plot, fill: &mut PolySet, apron: &PolySet) {
        let Some(by) = self.shrink(plot) else { return };
        let before = fill.clone();
        if !apron.is_empty() {
            // Overlaps the copper, so that no slit is left between them.
            let mut apron = apron.clone();
            apron.inflate(SLACK, Corners::RoundAll, self.max_error);
            fill.union(&apron);
        }
        fill.inflate(-by, Corners::ChamferAll, self.max_error);
        fill.fracture();
        connect(fill, plot.zone.min_thickness, None);
        drop_blobs(fill, plot.zone.min_thickness);
        fill.inflate_joined(by, Corners::RoundAll, self.max_error);
        fill.intersect(&before);
    }

    /// Zones of the same net with a higher priority decide what happens in their outlines.
    pub fn leave_to_higher_zones(&self, plot: &Plot<'a>, layer: Layer, fill: &mut PolySet) {
        let mut taken = PolySet::new();
        let higher = self.plots_near(plot.bounds, layer).map(|(_, p)| p);
        let higher = higher.filter(|p| {
            p.is_same_net(plot) && p.zone.priority > plot.zone.priority && !p.is_teardrop()
        });
        higher.for_each(|p| taken.append(p.outline.clone()));
        if !taken.is_empty() {
            fill.subtract(&taken);
        }
    }
}

/// Drops pieces that are no longer than they must be wide.
fn drop_blobs(fill: &mut PolySet, min_thickness: Nm) {
    fill.polygons.retain(|p| {
        let r = Rect::of(p.outline.iter().copied());
        let size = r.max - r.min;
        size.x.max(size.y) >= min_thickness
    });
}

/// Drops pieces that only come from rounding.
pub(crate) fn drop_crumbs(fill: &mut PolySet, max_error: Nm) {
    let least = max_error as f64 * max_error as f64;
    fill.polygons.retain(|p| ecad_poly::ring_area(&p.outline).abs() >= least);
}
