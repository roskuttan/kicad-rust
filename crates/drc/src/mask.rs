//! The openings in the solder mask.

use crate::sheet::is_drawn;
use crate::site::Site;
use ecad_board::Layer;
use ecad_poly::{Corners, Fit, PolySet};
use ecad_rules::Item;
use ecad_shape::Area;
use ecad_shape::item::poured;
use rayon::prelude::*;

/// Where the mask is open on one side. Openings with too little mask between them are joined.
pub(crate) fn openings(site: &Site, layer: Layer) -> Area {
    let (board, outlines, web) = (site.board, site.outlines, site.board.mask_min_width / 2);
    let copper = if layer.is_back() { Layer::B_CU } else { Layer::F_CU };
    let items: Vec<Item> = Item::all(board).filter(|i| is_drawn(board, *i, layer)).collect();
    let parts = items.par_iter().map(|&item| match item {
        Item::Zone(_, z) => poured(z, layer),
        Item::Via(_) => outlines.polygons(item, copper, web + outlines.mask_growth(item, layer), Fit::Outside),
        _ => outlines.polygons(item, layer, web + outlines.mask_growth(item, layer), Fit::Outside),
    });
    let mut open = PolySet::new();
    parts.collect::<Vec<_>>().into_iter().for_each(|p| open.append(p));
    open.simplify();
    if web > 0 {
        open.inflate(-web, Corners::ChamferAll, site.setup.max_error);
    }
    open.into()
}
