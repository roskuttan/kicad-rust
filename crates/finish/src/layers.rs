//! The copper layers of a new board.

use crate::build::missing_parts;
use ecad_board::{Board, EditError, Layer};
use ecad_library::Libraries;
use ecad_roles::{Drawn, Roles};
use ecad_schematic::{Audience, Design, Nets};
use ecad_stackup::{Choice, Offer, Purpose, offer, planned};
use std::cmp::Ordering;

/// The layer stacks that a new board for a schematic could have: which one to take and why, and what
/// gets worse with fewer layers. `board` is the one to put the parts on, such as an empty one.
pub fn stacks(design: &Design, board: &Board, libraries: &Libraries) -> Result<Offer, EditError> {
    let mut board = board.clone();
    let components = design.components(&Nets::new(design), Audience::Board);
    let options = ecad_update::Options::default();
    let report = ecad_update::apply(&mut board, &components, &design.variants(), libraries, &options)?;
    let mut offer = offer(&board, &Roles::with_hints(&board, &Drawn::of(design)));
    offer.missing = missing_parts(&report).into_iter().map(str::to_owned).collect();
    Ok(offer)
}

/// What to tell about the layers that a board got.
pub(crate) fn told(offer: &Offer, taken: &Choice) -> String {
    let Choice { why, build, .. } = taken;
    let layers = taken.layers();
    let best = offer.best().layers();
    let order = match layers.cmp(&best) {
        Ordering::Equal => format!("{layers} copper layers, because {why}"),
        Ordering::Less => format!("{layers} copper layers, as you wished; {best} would be best"),
        Ordering::Greater => format!("{layers} copper layers, as you wished; {best} are enough"),
    };
    if build.is_usual { order } else { format!("{order}. Order it from {} as {}", build.maker, build.name) }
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

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_board::BLANK;

    #[test]
    fn planes_are_marked_and_follow_the_names_of_layers() {
        use Purpose::{Ground, Supply, Tracks};
        let kinds = |b: &Board| -> Vec<Purpose> { planned(b).into_iter().map(|p| p.1).collect() };
        let with = |first: &str, second: &str| {
            let front = "(0 \"F.Cu\" signal)";
            let inner = format!("{front} (1 \"In1.Cu\" {first}) (2 \"In2.Cu\" {second})");
            Board::open_as("new.kicad_pcb".as_ref(), BLANK.replacen(front, &inner, 1)).unwrap()
        };
        let four = with("power", "power");
        assert_eq!(kinds(&four), [Tracks, Ground, Supply, Tracks]);
        assert!(with_planes(&four).is_none(), "they are marked already");

        let named = with("signal \"L2 PWR\"", "signal \"L3 GND\"");
        assert_eq!(kinds(&named), [Tracks, Supply, Ground, Tracks]);
        let marked = with_planes(&named).unwrap();
        assert!(marked.layers.iter().filter(|l| l.kind == "power").count() == 2);
        assert_eq!(kinds(&marked), kinds(&named));
        assert_eq!(kinds(&with("power", "signal")), [Tracks, Ground, Tracks, Tracks]);
    }
}
