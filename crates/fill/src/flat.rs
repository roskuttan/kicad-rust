//! Fills on layers without copper: legends, masks and so on.

use crate::plot::{Extent, Plot};
use crate::site::Site;
use ecad_board::{Layer, Pour};
use ecad_poly::{Corners, PolySet};
use ecad_rules::Item;

impl<'a> Site<'a> {
    /// Only drawings that are cut out of what is around them leave a gap.
    pub fn pour_flat(&self, plot: &Plot<'a>, layer: Layer) -> PolySet {
        let Extent { wide: mut fill, .. } = self.extent(plot, layer);
        let mut cuts = PolySet::new();
        for item in self.drawings.near(&plot.bounds) {
            let is_cut_out = match item {
                Item::Text(_, t) => t.knockout,
                Item::TextBox(_, t) => t.text.knockout,
                Item::Barcode(_, b) => b.knockout,
                _ => false,
            };
            if is_cut_out && item.layers(self.board).contains(layer) {
                cuts.append(self.outlines.moat(item, layer, 0, true));
            }
        }
        fill.subtract(&cuts);
        let areas = self.plots.iter().filter(|p| p.forbids_copper() && p.layers.contains(layer));
        let mut forbidden = PolySet::new();
        areas.filter(|p| p.bounds.touches(&plot.bounds)).for_each(|p| forbidden.append(p.outline.clone()));
        if !forbidden.is_empty() {
            fill.subtract(&forbidden);
        }
        fill.inflate(crate::solid::SLACK - plot.zone.min_thickness / 2, Corners::ChamferAll, self.max_error);
        match &plot.zone.pour {
            Pour::Solid => {}
            Pour::Hatch(hatch) => self.hatch(plot, hatch, layer, &mut fill, &PolySet::new()),
            Pour::Thieving(look) => self.thieve(plot, look, layer, &mut fill),
        }
        if let Some(by) = self.shrink(plot) {
            fill.inflate(by, Corners::RoundAll, self.max_error);
        }
        fill.fracture();
        fill
    }
}
