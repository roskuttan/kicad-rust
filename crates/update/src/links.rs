//! Which footprint is which component.

use crate::parts::text_of;
use ecad_board::Board;
use ecad_schematic::Component;
use ecad_sexpr::NodeId;
use std::collections::HashMap;

/// A component with one of its footprints.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Link {
    pub component: usize,
    pub footprint: NodeId,
}

/// The names a component can have in the link of a footprint: one for each of its symbols.
pub(crate) fn paths(c: &Component) -> impl Iterator<Item = String> + '_ {
    let sheet = c.sheet_path.trim_end_matches('/');
    c.ids.iter().map(move |id| format!("{sheet}/{id}"))
}

/// Finds the component of each footprint, for selecting in both at once. A footprint whose link
/// leads nowhere is found by its reference.
pub fn links(board: &Board, components: &[Component]) -> Vec<Link> {
    let (mut by_path, mut by_name) = (HashMap::new(), HashMap::new());
    for (i, c) in components.iter().enumerate() {
        paths(c).for_each(|p| {
            by_path.entry(p).or_insert(i);
        });
        by_name.entry(c.reference.to_uppercase()).or_insert(i);
    }
    let find = |f: &ecad_board::Footprint| {
        let path = text_of(&board.doc, f.node, "path");
        let component =
            by_path.get(&path).or_else(|| by_name.get(&f.reference().to_uppercase()))?;
        Some(Link { component: *component, footprint: f.node })
    };
    board.footprints.iter().filter_map(find).collect()
}
