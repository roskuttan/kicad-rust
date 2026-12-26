//! Several tracks side by side.

use ecad_board::{Board, Layer, LayerSet, NetId};
use ecad_geom::{Pt, pt};
use ecad_route::{Changes, Mode, Pointer, Refusal, Router, Settings, Spot, Wish};
use ecad_rules::Rules;
use ecad_shape::Places;

const LINES: u32 = 6;

/// Two rows of six pads of the same nets, 20 mm apart, the second one turned round if `turned`.
fn board(turned: bool, more: &str) -> Board {
    let mut text = String::from(
        r#"(kicad_pcb (version 20260710) (generator "x")
(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))"#,
    );
    for (part, x) in [("a", 10), ("b", 30)] {
        text += &format!(r#"(footprint "P" (layer "F.Cu") (uuid "{part}") (at {x} 10)"#);
        for i in 0..LINES {
            let net = if turned && part == "b" { LINES - 1 - i } else { i };
            let y = f64::from(i) * 0.8;
            text += &format!(
                r#"(pad "{i}" smd rect (at 0 {y}) (size 1 0.4) (layers "F.Cu") (net "D{net}") (uuid "{part}{i}"))"#
            );
        }
        text.push(')');
    }
    Board::parse(&(text + more + ")")).unwrap()
}

fn at(x: f64, y: f64) -> Pt {
    pt((x * 1e6) as i32, (y * 1e6) as i32)
}

fn pointer(at: Pt) -> Pointer {
    let shown = LayerSet::ALL_COPPER;
    Pointer { at, reach: 0, grid: None, snaps: true, layer: Layer::F_CU, shown }
}

fn route(board: &mut Board, mode: Mode, f: impl FnOnce(&mut Router) -> Option<Changes>) {
    let changes = {
        let rules = Rules::load(board, &Places::new(board));
        let places = Places::with_rules(board, &rules);
        f(&mut Router::new(rules.on(board, &places), Settings { mode, ..Settings::default() }))
    };
    board.edit("Route", |e| changes.expect("there is something new").apply(e)).unwrap();
}

/// Starts all tracks at the first row.
fn starts(r: &mut Router) {
    let spot = r.spot(&pointer(at(10.0, 10.0)));
    let all = r.alike(spot, Layer::F_CU);
    assert_eq!(all.len(), LINES as usize);
    r.start_several(&all, Layer::F_CU, Wish::default()).unwrap();
}

/// Whether tracks of each net go all the way, and no two nets are closer than the rules say.
fn is_complete(board: &Board) {
    for net in 1..=LINES {
        let ends: Vec<Pt> = board
            .tracks
            .iter()
            .filter(|t| t.net == NetId(net))
            .flat_map(|t| [t.start, t.end])
            .collect();
        let pads = board.footprints.iter().flat_map(|f| &f.pads).filter(|p| p.net == NetId(net));
        for pad in pads {
            assert!(ends.contains(&pad.position), "{net}: {ends:?}");
        }
    }
    is_free_of_errors(board);
}

fn is_free_of_errors(board: &Board) {
    let found = ecad_drc::check(board.clone(), true).findings;
    let is_bad =
        |m: &&String| m.contains("learance") || m.contains("horting") || m.contains("rossing");
    let bad: Vec<&String> = found.iter().map(|f| &f.message).filter(is_bad).collect();
    assert!(
        bad.is_empty(),
        "{bad:?} {:?}",
        board.tracks.iter().map(|t| (t.net.0, t.layer, t.start, t.end)).collect::<Vec<_>>()
    );
}

#[test]
fn rows_that_are_alike_get_straight_tracks() {
    let mut b = board(false, "");
    route(&mut b, Mode::Shove, |r| {
        starts(r);
        r.go_to(Spot::from(at(20.0, 14.0)));
        assert!(r.is_ok());
        assert_eq!(r.nets().len(), LINES as usize);
        let end = r.spot(&pointer(at(30.0, 10.0)));
        assert!(r.fix(end, false) && r.is_done());
        r.finish(false)
    });
    is_complete(&b);
    assert!(b.tracks.iter().all(|t| t.start.y == t.end.y));
}

#[test]
fn they_go_around_what_is_in_the_way_together() {
    let wall = r#"(footprint "W" (layer "F.Cu") (uuid "w") (at 20 9)
  (pad "1" smd rect (at 0 0) (size 1 8) (layers "F.Cu") (net "X") (uuid "w1")))"#;
    let mut b = board(false, wall);
    route(&mut b, Mode::WalkAround, |r| {
        starts(r);
        let end = r.spot(&pointer(at(30.0, 10.0)));
        assert!(r.fix(end, false));
        r.finish(false)
    });
    is_complete(&b);
}

#[test]
fn clicks_and_vias_can_be_taken_back() {
    let mut b = board(false, "");
    route(&mut b, Mode::Shove, |r| {
        starts(r);
        assert!(!r.fix(Spot::from(at(16.0, 12.0)), false));
        r.add_via(Layer::B_CU);
        assert!(r.go_to(Spot::from(at(20.0, 12.0))));
        assert!(!r.fix(Spot::from(at(20.0, 12.0)), false));
        assert_eq!(r.layer(), Some(Layer::B_CU));
        r.undo();
        assert_eq!(r.layer(), Some(Layer::F_CU));
        let end = r.spot(&pointer(at(30.0, 10.0)));
        assert!(r.fix(end, false));
        r.finish(false)
    });
    is_complete(&b);
    assert!(b.vias.is_empty() && b.tracks.iter().all(|t| t.layer == Layer::F_CU));
}

#[test]
fn each_line_gets_a_via() {
    let mut b = board(false, "");
    route(&mut b, Mode::Shove, |r| {
        starts(r);
        r.add_via(Layer::B_CU);
        assert!(r.go_to(Spot::from(at(18.0, 12.0))));
        assert!(!r.fix(Spot::from(at(18.0, 12.0)), false));
        assert!(r.go_to(Spot::from(at(24.0, 12.0))));
        r.fix(Spot::from(at(24.0, 12.0)), true);
        r.finish(false)
    });
    let mut nets: Vec<u32> = b.vias.iter().map(|v| v.net.0).collect();
    nets.sort_unstable();
    assert_eq!(nets, (1..=LINES).collect::<Vec<_>>());
    assert!(b.tracks.iter().any(|t| t.layer == Layer::B_CU));
    is_free_of_errors(&b);
}

#[test]
fn one_alone_is_no_group() {
    let b = board(false, "");
    let rules = Rules::load(&b, &Places::new(&b));
    let places = Places::with_rules(&b, &rules);
    let mut r = Router::new(rules.on(&b, &places), Settings::default());
    let spot = r.spot(&pointer(at(10.0, 10.0)));
    assert_eq!(r.start_several(&[spot], Layer::F_CU, Wish::default()), Err(Refusal::NothingBeside));
    assert!(r.is_idle());
}

/// Rows in opposite order fit on one layer only by going around a row.
#[test]
fn a_turned_row_is_reached_or_refused_without_errors() {
    let mut b = board(true, "");
    let mut is_there = false;
    let before = b.clone();
    route(&mut b, Mode::WalkAround, |r| {
        starts(r);
        let end = r.spot(&pointer(at(30.0, 10.0)));
        is_there = r.fix(end, false);
        r.finish(true).or(Some(Changes::default()))
    });
    if is_there { is_complete(&b) } else { assert_eq!(b.tracks.len(), before.tracks.len()) }
}
