//! Shorter ways for connections that are too long even when straight.

use ecad_board::{Board, NetId};
use ecad_tune::{Ask, Options, tune};

/// A track that goes 10 mm down and up again, and `more` around it.
fn board(more: &str) -> Board {
    let text = format!(
        r#"(kicad_pcb (version 20260710) (generator "x")
(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
(net_class "Default" "" (clearance 0.2) (trace_width 0.2))
(footprint "P" (layer "F.Cu") (uuid "f1") (at 10 10)
  (pad "1" smd rect (at 0 0) (size 0.4 0.4) (layers "F.Cu") (net "D0") (uuid "a1")))
(footprint "P" (layer "F.Cu") (uuid "f2") (at 30 10)
  (pad "1" smd rect (at 0 0) (size 0.4 0.4) (layers "F.Cu") (net "D0") (uuid "b1")))
(segment (start 10 10) (end 12 10) (width 0.15) (layer "F.Cu") (net "D0") (uuid "t1"))
(segment (start 12 10) (end 12 20) (width 0.15) (layer "F.Cu") (net "D0") (uuid "t2"))
(segment (start 12 20) (end 28 20) (width 0.15) (layer "F.Cu") (net "D0") (uuid "t3"))
(segment (start 28 20) (end 28 10) (width 0.15) (layer "F.Cu") (net "D0") (uuid "t4"))
(segment (start 28 10) (end 30 10) (width 0.15) (layer "F.Cu") (net "D0") (uuid "t5"))
{more})"#
    );
    Board::parse(&text).unwrap()
}

fn tuned(board: &mut Board, to: i32) -> ecad_tune::Told {
    let net = NetId(board.nets.iter().position(|n| &**n == "D0").unwrap() as u32);
    let ask = Ask::Nets { nets: vec![net], to: Some(to) };
    tune(board, &ask, &Options::default()).unwrap().all.remove(0)
}

#[test]
fn a_detour_is_left_out() {
    let mut board = board("");
    let told = tuned(&mut board, 24_000_000);
    assert_eq!(told.want.length, 40_000_000);
    // What is then too short gets a shape.
    assert!(told.is_shorter && told.shapes == 1 && told.is_good(), "{told:?}");
    assert!(board.tracks.iter().all(|t| t.width == 150_000 && t.start.y < 15_000_000));
    assert!(board.undo().is_some());
    assert_eq!(board.tracks.len(), 5);
}

#[test]
fn others_stay_where_they_are() {
    let wall = r#"(segment (start 20 2) (end 20 18) (width 0.2) (layer "F.Cu") (net "W") (uuid "w1"))"#;
    let mut around = board(wall);
    let told = tuned(&mut around, 34_000_000);
    assert!(told.is_shorter && told.is_good(), "{told:?}");
    let is_wall = |t: &&ecad_board::Track| &*around.nets[t.net.0 as usize] == "W";
    assert_eq!(around.tracks.iter().filter(is_wall).count(), 1);
    // The wall leaves no way that is this short.
    let mut around = board(wall);
    let told = tuned(&mut around, 21_000_000);
    assert!(!told.is_shorter && !told.is_good() && told.length == 40_000_000, "{told:?}");
}
