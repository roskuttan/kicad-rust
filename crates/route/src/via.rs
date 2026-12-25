//! Finds a place for a via.

use crate::item::{Item, Kinds, Thing};
use crate::seg::distance_sq;
use crate::world::{NodeId, Search, World};
use ecad_geom::Pt;
use ecad_poly::{length, resized};
use ecad_shape::Shape;

fn circle_of(shape: &Shape) -> Option<(Pt, i32)> {
    match shape {
        Shape::Circle { center, radius } => Some((*center, *radius)),
        _ => None,
    }
}

impl World<'_> {
    /// How far a via has to move to get clear of one thing.
    pub fn push_of(&self, via: &Item, other: &Thing) -> Pt {
        let search = Search { with_epsilon: false, ..Search::default() };
        let mut most = Pt::default();
        for part in [Some(Thing::from(via)), Thing::hole_of(via)].into_iter().flatten() {
            let clearance = self.clearance(&part, other, &search);
            for layer in part.common_shape_layers(other) {
                let Some((center, radius)) = circle_of(part.shape(layer)) else { continue };
                let force = other.shape(layer).push_off(center, radius, clearance);
                let force = force.unwrap_or_default();
                if distance_sq(force, Pt::default()) > distance_sq(most, Pt::default()) {
                    most = force;
                }
            }
        }
        most
    }

    /// Moves a via until nothing is in its way, and tells how far. If that does not work out, it
    /// is moved along `lead`. None if there is no room nearby.
    pub fn make_room(
        &self,
        node: NodeId,
        via: &Item,
        lead: Pt,
        kinds: Kinds,
        steps: usize,
    ) -> Option<Pt> {
        let mut via = via.clone();
        let start = via.pos;
        let most = via.diameter(via.size_layer(0)) / 4;
        let search = Search {
            limit: Some(1),
            oldest: true,
            kinds,
            with_epsilon: false,
            ..Search::default()
        };
        for step in 0..steps {
            let hits = self.hits_hole_first(node, &(&via).into(), &search);
            let Some(hit) = hits.first() else { return Some(via.pos - start) };
            let mut force = self.push_of(&via, &self.thing(hit.item));
            if force == Pt::default() {
                return None;
            }
            if step > steps / 2 && length(force) > most {
                force = resized(lead, most);
            }
            via.move_to(via.pos + force);
        }
        None
    }
}
