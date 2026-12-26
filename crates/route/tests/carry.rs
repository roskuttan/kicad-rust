//! Parts that move, with the tracks that go along and those that make way.

use ecad_board::{Board, NetId};
use ecad_geom::{Pt, pt};
use ecad_route::{Changes, Copper, Mode, Pose, Router, Settings};
use ecad_rules::Rules;
use ecad_shape::Places;
use std::time::Duration;

const MM: i32 = 1_000_000;

/// J1 is left, J2 right and R1 in the middle, which is part 2. A joins J1 and R1, B joins J1 and
/// J2 below that.
fn board(more: &str) -> Board {
    let pad = |name: &str, x: i32, y: i32, net: &str| {
        format!(
            r#"(footprint "P" (layer "F.Cu") (uuid "f{name}") (at {x} {y})
  (property "Reference" "{name}" (at 0 0) (layer "F.SilkS") (uuid "r{name}"))
  (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net "{net}") (uuid "p{name}")))"#
        )
    };
    let parts = [pad("J1", 5, 14, "B"), pad("J2", 40, 14, "B"), pad("R1", 20, 10, "A"), pad("J3", 5, 10, "A")];
    let text = format!(
        r#"(kicad_pcb (version 20260710) (generator "x")
(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user) (5 "F.SilkS" user))
(gr_rect (start 0 0) (end 60 40) (stroke (width 0.1) (type solid)) (fill none) (layer "Edge.Cuts") (uuid "d"))
{}
(segment (start 5 10) (end 20 10) (width 0.3) (layer "F.Cu") (net "A") (uuid "s1"))
{more})"#,
        parts.join("\n")
    );
    Board::parse(&text).unwrap()
}

const B: &str = r#"(segment (start 5 14) (end 40 14) (width 0.3) (layer "F.Cu") (net "B") (uuid "s2"))"#;

struct Moved {
    changes: Changes,
    open: usize,
    clashes: usize,
    is_ok: bool,
}

/// Moves R1.
fn moved(board: &Board, by: Pt) -> Moved {
    let rules = Rules::load(board, &Places::new(board));
    let places = Places::with_rules(board, &rules);
    let settings = Settings { mode: Mode::Shove, ..Settings::default() };
    let mut router = Router::new(rules.on(board, &places), settings);
    router.start_carry(&[2], &[]);
    let pose = Pose { about: board.footprints[2].transform.translate, by, ..Pose::default() };
    router.carry_to(&pose, Duration::from_secs(20));
    Moved {
        changes: router.changes(),
        open: router.open_ends().len(),
        clashes: router.clashes().len(),
        is_ok: router.is_ok(),
    }
}

fn after(board: &Board, changes: &Changes, by: Pt) -> Board {
    let (mut new, node) = (board.clone(), board.footprints[2].node);
    new.edit("Move", |e| {
        changes.apply(e)?;
        e.translate(&[node], by)
    })
    .unwrap();
    new
}

fn faults(board: &Board) -> Vec<String> {
    use ecad_drc::Kind::*;
    let bad = [Clearance, ShortingItems, TracksCrossing, UnconnectedItems, TrackDangling, ViaDangling];
    let found = ecad_drc::check(board.clone(), true).findings;
    found.iter().filter(|f| bad.contains(&f.kind)).map(|f| f.message.clone()).collect()
}

fn net(board: &Board, name: &str) -> NetId {
    NetId(board.nets.iter().position(|n| n == name).unwrap() as u32)
}

#[test]
fn others_make_way_and_all_stays_joined() {
    let board = board(B);
    for by in [pt(0, 4 * MM), pt(3 * MM, 5 * MM), pt(-4 * MM, 3_700_000), pt(0, 12 * MM)] {
        let m = moved(&board, by);
        assert!(m.is_ok, "{by:?}: {} open, {} in the way", m.open, m.clashes);
        let new = after(&board, &m.changes, by);
        assert_eq!(faults(&new), Vec::<String>::new(), "{by:?}");
    }
    assert!(moved(&board, pt(0, 0)).changes.is_empty());
}

#[test]
fn a_far_way_round_is_not_taken() {
    let board = board(B);
    let by = pt(0, 12 * MM);
    let new = after(&board, &moved(&board, by).changes, by);
    let long = |net: NetId| -> f64 {
        new.tracks.iter().filter(|t| t.net == net).map(|t| t.start.distance(t.end)).sum()
    };
    // B is in between from end to end, so A needs vias, or else goes all around J2.
    let (a, b) = (long(net(&new, "A")), long(net(&new, "B")));
    assert!(a < 25e6 && b < 40e6, "A is {a} long and B {b}");
}

#[test]
fn a_locked_track_is_named() {
    let board = board(&B.replace("(width 0.3)", "(width 0.3) (locked yes)"));
    let m = moved(&board, pt(0, 4 * MM));
    assert!(!m.is_ok && m.clashes == 1, "{}", m.clashes);
    let mut hidden = m.changes.hidden();
    assert!(hidden.all(|p| p != ecad_route::Place::Track(1)));
}

#[test]
fn a_loose_track_stays_whole() {
    // It leads from nowhere to nowhere.
    let board = board(r#"(segment (start 12 14) (end 30 14) (width 0.3) (layer "F.Cu") (net "C") (uuid "s2"))"#);
    let by = pt(0, 4 * MM);
    let new = after(&board, &moved(&board, by).changes, by);
    let c = net(&new, "C");
    let tracks: Vec<_> = new.tracks.iter().filter(|t| t.net == c).collect();
    for end in [pt(12 * MM, 14 * MM), pt(30 * MM, 14 * MM)] {
        assert!(tracks.iter().any(|t| t.start == end || t.end == end), "{end:?}: {tracks:?}");
    }
}

#[test]
fn new_tracks_are_as_wide_as_the_old_ones() {
    let board = board(&B.replace("0.3", "0.5"));
    let by = pt(0, 12 * MM);
    let changes = moved(&board, by).changes;
    let new = after(&board, &changes, by);
    let b = net(&new, "B");
    let wrong = changes.shown().filter(|c| match c {
        Copper::Track(t) => t.width != if t.net == b { 500_000 } else { 300_000 },
        Copper::Via(_) => false,
    });
    assert_eq!(wrong.count(), 0);
}
