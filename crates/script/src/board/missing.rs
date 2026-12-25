//! Connections that a board still needs.

use ecad_board::{Board, NetId};
use ecad_sexpr::NodeId;

/// Two items of one net that are not connected.
pub struct Missing {
    pub ends: [NodeId; 2],
    /// Between them, in nanometres.
    pub distance: f64,
}

/// The shortest set of connections that joins everything on a net, or on each, that is not joined
/// yet. The shortest one comes first.
pub fn missing(board: &Board, net: Option<NetId>) -> Vec<Missing> {
    let nets = ecad_connect::anchors(board, super::CURVES, net);
    let of_net = |anchors: &Vec<ecad_connect::Anchor>| {
        let places: Vec<_> = anchors.iter().map(ecad_connect::Anchor::place).collect();
        let missing = ecad_connect::missing(&places).into_iter().map(|ends| {
            let [a, b] = ends.map(|i| anchors[i]);
            Missing { ends: [a.node, b.node], distance: (a.at.distance_sq(b.at) as f64).sqrt() }
        });
        missing.collect::<Vec<_>>()
    };
    let mut out: Vec<Missing> = nets.values().flat_map(of_net).collect();
    out.sort_by(|a, b| a.distance.total_cmp(&b.distance).then(a.ends.cmp(&b.ends)));
    out
}
