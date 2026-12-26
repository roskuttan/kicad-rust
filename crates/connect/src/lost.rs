//! Connections that a change of a board has cut.

use crate::ratsnest::Gap;
use crate::{Network, Part};

use ecad_rules::Item;
use ecad_sexpr::NodeId;
use std::collections::HashMap;

impl Network<'_> {
    /// The missing connections between pads that were connected in `before`, an earlier state of
    /// the same board.
    pub fn lost(&self, before: &Network) -> Vec<Gap> {
        let known = before.groups_of_pads();
        let clusters = self.clusters();
        let mut own: HashMap<Part, usize> = HashMap::new();
        for (i, parts) in clusters.iter().enumerate() {
            own.extend(parts.iter().map(|&p| (p, i)));
        }
        let groups = |part: Part| -> Vec<usize> {
            let parts = own.get(&part).map_or(&[][..], |&i| &clusters[i]);
            parts.iter().filter_map(|&p| known.get(&self.pad(p)?).copied()).collect()
        };

        let is_lost = |gap: &Gap| {
            let [a, b] = gap.ends.map(|e| groups(e.part));
            a.iter().any(|g| b.contains(g))
        };
        self.gaps().into_iter().filter(is_lost).collect()
    }

    fn pad(&self, part: Part) -> Option<NodeId> {
        let Part::Item(i) = part else { return None };
        let item = self.contacts.items[i as usize].item;
        matches!(item, Item::Pad(..)).then(|| item.node()).flatten()
    }

    /// The number of the cluster that each pad is in.
    fn groups_of_pads(&self) -> HashMap<NodeId, usize> {
        let clusters = self.clusters().into_iter().enumerate();
        clusters
            .flat_map(|(i, parts)| {
                parts.into_iter().filter_map(|p| self.pad(p)).map(move |pad| (pad, i)).collect::<Vec<_>>()
            })
            .collect()
    }
}
