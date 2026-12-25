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

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_board::BLANK;

    fn blank() -> Board {
        Board::open_as("new.kicad_pcb".as_ref(), BLANK).unwrap()
    }

    fn part(board: &Board, pads: usize) -> Board {
        let pad = |i: usize| {
            format!("(pad \"{i}\" smd rect (at {i} 0) (size 0.5 0.5) (layers \"F.Cu\"))")
        };
        let pads: String = (1..=pads).map(pad).collect();
        let text = board.doc.write(Default::default());
        let end = text.rfind(')').unwrap();
        let part = format!(
            "(footprint \"T:Big\" (layer \"F.Cu\") (at 0 0) (property \"Reference\" \"U1\" (at 0 0) (layer \"F.SilkS\")) {pads})"
        );
        Board::open_as(&board.path, format!("{}{part})", &text[..end])).unwrap()
    }

    #[test]
    fn large_parts_ask_for_more_layers() {
        let layers = |pads: usize| {
            let board = part(&blank(), pads);
            wanted(&board, &Roles::of(&board))
        };
        assert_eq!(layers(48), (2, None));
        assert_eq!(layers(300), (6, Some("U1 has 300 pads".into())));
        assert_eq!(layers(1200).0, 10);
    }

    #[test]
    fn planes_are_marked_and_follow_the_names_of_layers() {
        use Purpose::{Ground, Supply, Tracks};
        let kinds = |b: &Board| -> Vec<Purpose> { planned(b).into_iter().map(|p| p.1).collect() };
        let four = with_layers(&blank(), 4);
        assert_eq!(kinds(&four), [Tracks, Ground, Supply, Tracks]);
        assert!(with_planes(&four).is_none(), "they are marked already");

        let text = four.doc.write(Default::default());
        let own = |first: &str, second: &str| {
            let text = text.replacen("\"In1.Cu\" power", &format!("\"In1.Cu\" {first}"), 1);
            let text = text.replacen("\"In2.Cu\" power", &format!("\"In2.Cu\" {second}"), 1);
            Board::open_as(&four.path, text).unwrap()
        };
        let named = own("signal \"L2 PWR\"", "signal \"L3 GND\"");
        assert_eq!(kinds(&named), [Tracks, Supply, Ground, Tracks]);
        let marked = with_planes(&named).unwrap();
        assert!(marked.layers.iter().filter(|l| l.kind == "power").count() == 2);
        assert_eq!(kinds(&marked), kinds(&named));
        assert_eq!(kinds(&own("power", "signal")), [Tracks, Ground, Tracks, Tracks]);
    }
}
