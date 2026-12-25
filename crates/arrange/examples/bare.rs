//! Makes a new board from a finished one, to try the placement: all parts in a row beside each other,
//! nothing locked, no tracks, fills, texts or outline.
//!
//!     bare BOARD OUT

use ecad_board::Board;
use ecad_geom::{MM, pt};

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(from), Some(to)) = (args.next(), args.next()) else { return eprintln!("usage: bare BOARD OUT") };
    let mut board = Board::open(from.as_ref()).unwrap();
    let mut gone: Vec<_> = board.tracks.iter().map(|t| t.node).collect();
    gone.extend(board.vias.iter().map(|v| v.node));
    gone.extend(board.zones.iter().map(|z| z.node));
    gone.extend(board.shapes.iter().map(|s| s.node));
    gone.extend(board.texts.iter().map(|t| t.node));
    // Logos and the like.
    gone.extend(board.footprints.iter().filter(|f| f.pads.is_empty()).map(|f| f.node));
    let parts: Vec<_> = board.footprints.iter().filter(|f| !f.pads.is_empty()).map(|f| (f.node, f.transform.translate, f.locked)).collect();
    board.edit("Start anew", |e| {
        for (i, &(node, at, locked)) in parts.iter().enumerate() {
            if locked {
                e.set_locked(node, false)?;
            }
            e.translate(&[node], pt(i as i32 * MM, 0) - at)?;
        }
        e.delete(&gone)
    }).unwrap();
    std::fs::write(to, board.doc.write(Default::default())).unwrap();
}
