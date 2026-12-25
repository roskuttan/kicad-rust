//! How many copper layers a new board gets.

use crate::ground::{Purpose, planned, purposes};
use ecad_board::{Board, Layer};
use ecad_intent::{Bus, Intent};
use ecad_roles::Roles;
use ecad_rules::Rules;
use ecad_shape::Places;

/// Pairs with edges faster than this, in picoseconds, need ground right beside them. On two layers
/// it is a whole board's thickness away, and their tracks would be 3 mm wide.
const FAST: f64 = 300.0;
/// The pads of the largest part, and the layers that it takes to get all of them out.
const LARGE: [(usize, usize); 3] = [(1000, 10), (600, 8), (256, 6)];

/// How many layers the parts of a new board want, and why it is more than two.
pub fn wanted(board: &Board, roles: &Roles) -> (usize, Option<String>) {
    let rules = Rules::load(board, &Places::new(board));
    let intent = Intent::of(board, roles, &rules);
    let has = |bus: Bus| intent.nets.iter().any(|n| n.bus == bus);
    let pads = |f: &ecad_board::Footprint| f.pads.iter().filter(|p| !p.number.is_empty()).count();
    let largest = board.footprints.iter().zip(&roles.parts).max_by_key(|(f, _)| pads(f));
    if let Some((f, part)) = largest
        && let Some((_, layers)) = LARGE.iter().find(|l| pads(f) >= l.0)
    {
        return (*layers, Some(format!("{} has {} pads", part.reference, pads(f))));
    }
    if has(Bus::Ddr) {
        return (6, Some(format!("{} needs ground beside its tracks", Bus::Ddr.needs().name)));
    }
    let pairs = intent.pairs().map(|(net, _)| intent.net(net).bus);
    let fastest = pairs.min_by(|a, b| a.needs().edge.total_cmp(&b.needs().edge));
    match fastest.map(Bus::needs).filter(|n| n.edge <= FAST) {
        Some(needs) => (4, Some(format!("{} needs ground beside its tracks", needs.name))),
        None => (2, None),
    }
}

/// The same board with the layers for planes marked as such, so that no tracks go there. Only for
/// boards that nobody began to draw copper on.
pub fn with_planes(board: &Board) -> Option<Board> {
    let planes = planned(board).into_iter().filter(|p| p.1 != Purpose::Tracks).map(|p| p.0);
    let planes: Vec<Layer> = planes.collect();
    let is_marked = |l: &Layer| board.layers.iter().any(|d| d.layer == *l && d.kind == "power");
    if planes.iter().all(is_marked) {
        return None;
    }
    let mut text = board.doc.write(Default::default());
    for layer in planes {
        let name = format!("\"{}\" ", layer.name());
        // The list of layers comes before anything that is on one.
        text = text.replacen(&format!("{name}signal"), &format!("{name}power"), 1);
    }
    Board::open_as(&board.path, text).ok()
}

/// The same board with so many copper layers. It must have two.
pub fn with_layers(board: &Board, layers: usize) -> Board {
    const FRONT: &str = "(0 \"F.Cu\" signal)";
    let inner: String = purposes(layers).iter().enumerate().take(layers - 1).skip(1).map(|(i, p)| {
        let kind = if *p == Purpose::Tracks { "signal" } else { "power" };
        format!(" ({i} \"In{i}.Cu\" {kind})")
    }).collect();
    let text = board.doc.write(Default::default());
    let text = text.replacen(FRONT, &format!("{FRONT}{inner}"), 1);
    Board::open_as(&board.path, text).unwrap_or_else(|_| board.clone())
}
