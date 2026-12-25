//! Whether two things that are too close to each other are still so at a place where somebody saw it.

use crate::Kind;
use crate::sheet::{is_drawn, with_cells};
use crate::site::Site;
use ecad_board::Layer;
use ecad_finding::Finding;
use ecad_geom::{Nm, Pt};
use ecad_rules::Item;
use ecad_sexpr::NodeId;
use ecad_shape::Shape;
use ecad_shape::closed::courtyard;
use ecad_shape::item::hole;
use std::cell::OnceCell;
use std::collections::HashMap;

/// Copper that is poured anew moves a little.
const SLACK: Nm = 100_000;

/// Openings of the solder mask are larger than what they are for.
const SLACK_OF_MASK: Nm = 500_000;

pub(crate) struct Near<'s, 'a> {
    site: &'s Site<'a>,
    items: OnceCell<HashMap<NodeId, Item<'a>>>,
}

impl<'s, 'a> Near<'s, 'a> {
    pub fn new(site: &'s Site<'a>) -> Self {
        Near { site, items: OnceCell::new() }
    }

    fn item(&self, node: NodeId) -> Option<Item<'a>> {
        let all = || Item::all(self.site.board).flat_map(with_cells).filter_map(|(i, _)| Some((i.node()?, i)));
        self.items.get_or_init(|| all().collect()).get(&node).copied()
    }

    /// Whether all things that a finding is about are near this place, too.
    pub fn is_at(&self, finding: &Finding<Kind>, place: Pt) -> bool {
        let is_mask = matches!(finding.kind, Kind::SolderMaskBridge | Kind::SilkOverCopper);
        let slack = if is_mask { SLACK_OF_MASK } else { SLACK };
        let reach = finding.wanted.unwrap_or(0).max(0) + slack;
        finding.items.iter().all(|i| self.item(i.node).is_some_and(|i| self.has_part_at(i, place, reach)))
    }

    fn has_part_at(&self, item: Item, place: Pt, reach: Nm) -> bool {
        let Site { board, outlines, .. } = *self.site;
        let place = Shape::track(place, place, 0);
        let is_near = |shape: &Shape| !shape.is_empty() && shape.touches(&place, reach);
        if let Item::Footprint(f) = item {
            let rooms = [Layer::F_COURTYARD, Layer::B_COURTYARD].map(|l| courtyard(f, l).area);
            return rooms.into_iter().any(|room| is_near(&Shape::Area(room.into())));
        }
        let is_area = matches!(item, Item::Zone(_, z) if z.keepout.is_some());
        if is_area {
            return is_near(&outlines.shape(item, Layer::F_CU));
        }
        let mut layers = (0..Layer::COUNT).filter_map(Layer::from_index);
        hole(item).is_some_and(|(line, width)| is_near(&Shape::Track { line, width }))
            || layers.any(|l| is_drawn(board, item, l) && is_near(&outlines.shape(item, l)))
    }
}
