//! Connections that a board still needs.

use ecad_board::{Board, NetId};
use ecad_connect::Network;
use ecad_sexpr::NodeId;
use ecad_shape::item::Outlines;

/// Two items of one net that are not connected.
pub struct Missing {
    pub ends: [NodeId; 2],
    /// Between them, in nanometres.
    pub distance: f64,
}

/// The connections that KiCad would show as missing on a net, or on each. The shortest one comes
/// first.
pub fn missing(board: &Board, net: Option<NetId>) -> Vec<Missing> {
    let outlines = Outlines::without_rules(board, super::CURVES);
    let network = Network::new(&outlines);
    let gaps = network.gaps().into_iter().filter(|g| net.is_none_or(|n| n == g.net));
    let new = |g: ecad_connect::Gap| {
        let [a, b] = g.ends;
        let mut ends = [network.node(a.part)?, network.node(b.part)?];
        ends.sort_unstable();
        Some(Missing { ends, distance: (a.at.distance_sq(b.at) as f64).sqrt() })
    };
    let mut out: Vec<Missing> = gaps.filter_map(new).collect();
    out.sort_by(|a, b| a.distance.total_cmp(&b.distance).then(a.ends.cmp(&b.ends)));
    out
}
