//! Routing on a small board the way an editor does it.

use ecad_board::{Board, Layer, LayerSet};
use ecad_geom::{Pt, pt};
use ecad_route::{
    Changes, Copper, Grid, Mode, Place, Pointer, Refusal, Router, Settings, Spot, Wish,
};
use ecad_rules::Rules;
use ecad_sexpr::Style;
use ecad_shape::Places;

/// Two pads of net A with a track of net C between them, and a via of net B.
const BOARD: &str = r#"(kicad_pcb (version 20260710) (generator "x")
(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user))
(footprint "P" (layer "F.Cu") (uuid "f1") (at 10 10)
  (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net "A") (uuid "a1"))
  (pad "2" np_thru_hole circle (at 0 10) (size 1 1) (drill 1) (layers "*.Cu") (uuid "a2")))
(footprint "P" (layer "F.Cu") (uuid "f2") (at 20 10)
  (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net "A") (uuid "b1")))
(segment (start 12 14) (end 18 14) (width 0.2) (layers "F.Cu" "F.Mask") (net "C") (uuid "s1"))
(segment (start 15 5) (end 15 7) (width 0.2) (layer "F.Cu") (net "B") (uuid "s2"))
(via (at 30 10) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (tenting (front yes) (back no)) (net "B") (uuid "v1"))
(group "" (uuid "g1") (members "s1" "s2")))"#;

fn at(x: f64, y: f64) -> Pt {
    pt((x * 1e6) as i32, (y * 1e6) as i32)
}

/// Runs `f` with a router and applies what comes out.
fn route(board: &mut Board, mode: Mode, f: impl FnOnce(&mut Router) -> Option<Changes>) -> bool {
    let changes = {
        let rules = Rules::load(board, &Places::new(board));
        let places = Places::with_rules(board, &rules);
        f(&mut Router::new(rules.on(board, &places), Settings { mode, ..Settings::default() }))
    };
    let Some(changes) = changes else { return false };
    board.edit("Route", |e| changes.apply(e)).unwrap();
    true
}

fn pointer(p: Pt) -> Pointer {
    Pointer {
        at: p,
        reach: 500_000,
        grid: Some(Grid { origin: pt(0, 0), step: 500_000.0 }),
        snaps: true,
        layer: Layer::F_CU,
        shown: LayerSet::of(&[Layer::F_CU, Layer::B_CU]),
    }
}

fn text(b: &Board) -> String {
    b.doc.write(Style::Normal)
}

#[test]
fn the_pointer_goes_to_pads_and_tracks_and_else_to_the_grid() {
    let board = &mut Board::parse(BOARD).unwrap();
    route(board, Mode::Shove, |r| {
        let spot = |p| r.spot(&pointer(p));
        assert_eq!(spot(at(3.2, 4.3)), Spot::from(at(3.0, 4.5)));
        let pad = spot(at(10.4, 10.3));
        assert_eq!((pad.at, r.place(pad.item.unwrap())), (at(10.0, 10.0), Some(Place::Pad(0, 0))));
        // Along a track the grid still counts, but its ends are magnetic.
        assert_eq!(spot(at(14.1, 14.05)).at, at(14.0, 14.0));
        assert_eq!(spot(at(17.95, 14.05)).at, at(18.0, 14.0));
        let off = Pointer { snaps: false, grid: None, ..pointer(at(10.4, 10.3)) };
        assert_eq!(r.spot(&off), Spot::from(at(10.4, 10.3)));
        None
    });
}

#[test]
fn a_track_connects_two_pads() {
    let mut board = Board::parse(BOARD).unwrap();
    let before = text(&board);
    let is_done = route(&mut board, Mode::Shove, |r| {
        let from = r.spot(&pointer(at(10.0, 10.0)));
        r.start_route(from, Layer::B_CU, Wish::default()).unwrap();
        assert_eq!(r.layer(), Some(Layer::F_CU), "the pad is only there");
        let to = r.spot(&pointer(at(20.1, 10.1)));
        assert!(r.go_to(to));
        assert!(r.changes().is_empty() && !r.head().is_empty(), "nothing is fixed yet");
        assert!(r.fix(to, false), "the pad ends the track");
        r.finish(false)
    });
    assert!(is_done);
    assert_eq!(board.tracks.len(), 3);
    let new = &board.tracks[2];
    let ends = (new.start.min(new.end), new.start.max(new.end));
    assert_eq!(ends, (at(10.0, 10.0), at(20.0, 10.0)));
    assert_eq!(board.nets[new.net.0 as usize], "A");
    board.undo();
    assert_eq!(text(&board), before);
}

#[test]
fn a_track_changes_sides_with_a_via() {
    let mut board = Board::parse(BOARD).unwrap();
    route(&mut board, Mode::WalkAround, |r| {
        let from = r.spot(&pointer(at(10.0, 10.0)));
        r.start_route(from, Layer::F_CU, Wish { width: Some(300_000), ..Wish::default() }).unwrap();
        r.go_to(at(10.0, 5.0).into());
        r.set_layer(Layer::B_CU);
        assert!(r.is_placing_via());
        assert!(!r.fix(at(10.0, 5.0).into(), false));
        assert_eq!((r.layer(), r.is_placing_via()), (Some(Layer::B_CU), false));
        r.go_to(at(25.0, 5.0).into());
        assert!(r.fix(at(25.0, 5.0).into(), true), "it ends where the user says");
        r.finish(false)
    });
    assert_eq!(board.vias.len(), 2);
    assert_eq!((board.vias[1].position, board.vias[1].top), (at(10.0, 5.0), Layer::F_CU));
    let new: Vec<_> = board.tracks[2..].iter().map(|t| (t.layer, t.width)).collect();
    assert_eq!(new, [(Layer::F_CU, 300_000), (Layer::B_CU, 300_000)]);
}

#[test]
fn a_click_can_be_taken_back() {
    let mut board = Board::parse(BOARD).unwrap();
    let is_done = route(&mut board, Mode::Shove, |r| {
        r.start_route(at(5.0, 20.0).into(), Layer::F_CU, Wish::default()).unwrap();
        r.go_to(at(5.0, 25.0).into());
        assert!(!r.fix(at(5.0, 25.0).into(), false));
        assert_eq!(r.changes().added.len(), 1);
        r.undo();
        assert!(r.changes().is_empty());
        r.go_to(at(5.0, 30.0).into());
        r.finish(false)
    });
    assert!(!is_done, "nothing was fixed in the end");
}

#[test]
fn what_is_pushed_stays_the_same_thing() {
    let mut board = Board::parse(BOARD).unwrap();
    let old = board.tracks[0].node;
    route(&mut board, Mode::Shove, |r| {
        let via = r.spot(&pointer(at(30.0, 10.0)));
        assert!(r.start_drag(via, false));
        assert!(r.go_to(at(15.0, 13.9).into()));
        let shown = r.changes();
        assert!(shown.hidden().any(|p| p == Place::Track(0)));
        assert!(shown.shown().any(|c| matches!(c, Copper::Via(v) if v.position == at(15.0, 13.9))));
        r.finish(false)
    });
    let via = &board.vias[0];
    assert_eq!((via.position, via.tented), (at(15.0, 13.9), (Some(true), Some(false))));
    assert_eq!(board.vias.len(), 1);
    let parts: Vec<_> = board.tracks.iter().filter(|t| t.mask_opening).collect();
    assert!(parts.len() > 1 && parts.iter().any(|t| t.node == old), "{parts:?}");
    // The new parts are in the group too.
    let text = text(&board);
    let group = text.split("(group").nth(1).unwrap().split("\n\t)").next().unwrap();
    assert_eq!(group.matches('"').count() / 2, 2 + 1 + parts.len(), "{group}");
}

#[test]
fn a_router_goes_on_with_its_own_tracks() {
    let mut board = Board::parse(BOARD).unwrap();
    route(&mut board, Mode::Shove, |r| {
        let mut all = None;
        for y in [20.0, 22.0] {
            r.start_route(at(5.0, y).into(), Layer::F_CU, Wish::default()).unwrap();
            assert!(r.fix(at(8.0, y).into(), true));
            all = r.finish(false);
        }
        all
    });
    assert_eq!(board.tracks.len(), 4);
}

#[test]
fn some_places_are_refused() {
    let mut board = Board::parse(BOARD).unwrap();
    route(&mut board, Mode::Shove, |r| {
        let mut start = |p: Pt, layer| r.start_route(p.into(), layer, Wish::default());
        assert_eq!(start(at(10.0, 20.0), Layer::F_CU), Err(Refusal::BareHole));
        assert_eq!(start(at(10.7, 10.0), Layer::F_CU), Err(Refusal::TooClose));
        assert_eq!(start(at(5.0, 5.0), Layer::EDGE), Err(Refusal::NotCopper));
        assert!(!r.start_drag(at(5.0, 5.0).into(), false) && r.is_idle());
        None
    });
}

#[test]
fn what_the_first_step_pushed_comes_back() {
    let board = &mut Board::parse(BOARD).unwrap();
    route(board, Mode::Shove, |r| {
        let start = r.spot(&pointer(at(10.0, 10.0)));
        r.start_route(start, Layer::F_CU, Wish::default()).unwrap();
        let mut hidden = |p| {
            r.go_to(Spot::from(p));
            r.changes().hidden().count()
        };
        // At once into the track of net C, as with a fast mouse.
        assert_eq!(hidden(at(14.0, 14.0)), 1);
        assert_eq!(hidden(at(12.0, 10.0)), 0);
        None
    });
}

#[test]
fn a_thing_can_be_taken_by_name() {
    let board = &mut Board::parse(BOARD).unwrap();
    route(board, Mode::Shove, |r| {
        // The pointer is nearer to the pad.
        let spot = r.spot_on(Place::Track(0), &pointer(at(10.4, 10.3))).unwrap();
        assert_eq!(r.place(spot.item.unwrap()), Some(Place::Track(0)));
        assert_eq!(r.sizes(spot, Layer::F_CU).width, 200_000);
        assert!(r.spot_on(Place::Track(9), &pointer(at(10.4, 10.3))).is_none());
        None
    });
}

#[test]
fn a_track_is_led_out_of_a_trap() {
    // Around the pad on the right are two rings of locked tracks, open on different sides.
    let walls = [
        [17, 6, 17, 13],
        [17, 6, 24, 6],
        [17, 13, 24, 13],
        [24, 6, 24, 9],
        [15, 4, 15, 16],
        [15, 4, 26, 4],
        [26, 4, 26, 16],
        [15, 16, 20, 16],
        [23, 16, 26, 16],
    ];
    let wall = |(i, [a, b, c, d]): (usize, [i32; 4])| {
        format!(
            "(segment (start {a} {b}) (end {c} {d}) (width 0.2) (locked yes) (layer \"F.Cu\") (net \"C\") (uuid \"w{i}\"))\n"
        )
    };
    let walls: String = walls.into_iter().enumerate().map(wall).collect();
    let mut board = Board::parse(BOARD.replace("(group", &(walls + "(group"))).unwrap();
    for mode in [Mode::Shove, Mode::WalkAround] {
        let is_done = route(&mut board, mode, |r| {
            // Else it gets past both rings by itself.
            r.settings.walk_steps = 1;
            let from = r.spot(&pointer(at(10.0, 10.0)));
            r.start_route(from, Layer::F_CU, Wish::default()).unwrap();
            let to = r.spot(&pointer(at(20.0, 10.0)));
            r.go_to(to);
            assert_ne!(r.ends().unwrap().1, to.at, "it does not get there by itself");
            let nowhere = Spot::from(at(17.0, 9.0));
            assert!(!r.lead_to(nowhere, true), "the wall is there");
            assert_eq!(r.ends().unwrap().0, from.at, "nothing is kept then");
            assert!(r.lead_to(to, false) && r.is_done(), "{mode:?}");
            r.finish(false)
        });
        assert!(is_done);
        let new = board.tracks.iter().filter(|t| board.nets[t.net.0 as usize] == "A");
        let long: f64 = new.map(|t| t.start.distance(t.end) * 1e-6).sum();
        assert!((20.0..60.0).contains(&long), "{long}");
        board.undo();
    }
}

#[test]
fn a_track_is_led_to_a_via() {
    let mut board = Board::parse(BOARD).unwrap();
    route(&mut board, Mode::Shove, |r| {
        let from = r.spot(&pointer(at(10.0, 10.0)));
        r.start_route(from, Layer::F_CU, Wish::default()).unwrap();
        r.add_via(Layer::B_CU);
        assert!(r.lead_to(at(15.0, 17.0).into(), false));
        assert_eq!((r.layer(), r.is_placing_via()), (Some(Layer::B_CU), false));
        assert!(r.lead_to(at(25.0, 17.0).into(), true));
        r.finish(false)
    });
    assert_eq!((board.vias.len(), board.vias[1].position), (2, at(15.0, 17.0)));
    assert_eq!(board.tracks.last().unwrap().layer, Layer::B_CU);
}

/// Two parts with pads near each other, and a single one that is larger.
const FINE: &str = r#"(kicad_pcb (version 20260710) (generator "x")
(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user))
(footprint "IC" (layer "F.Cu") (uuid "f1") (at 10 10)
  (pad "1" smd rect (at 0 -1) (size 1.5 0.3) (layers "F.Cu") (net "GND") (uuid "a1"))
  (pad "2" smd rect (at 0 -0.5) (size 1.5 0.3) (layers "F.Cu") (net "X") (uuid "a2"))
  (pad "3" smd rect (at 0 0) (size 1.5 0.3) (layers "F.Cu") (net "VCC") (uuid "a3"))
  (pad "4" smd rect (at 0 0.5) (size 1.5 0.3) (layers "F.Cu") (net "D+") (uuid "a4"))
  (pad "5" smd rect (at 0 1) (size 1.5 0.3) (layers "F.Cu") (net "D-") (uuid "a5"))
  (pad "6" smd rect (at 0 1.5) (size 1.5 0.3) (layers "F.Cu") (net "GND") (uuid "a6")))
(footprint "R" (layer "F.Cu") (uuid "f2") (at 25 12)
  (pad "1" smd rect (at 0 0) (size 0.6 0.6) (layers "F.Cu") (net "VCC") (uuid "b1"))
  (pad "2" smd rect (at 1.2 0) (size 0.6 0.6) (layers "F.Cu") (net "GND") (uuid "b2")))
(footprint "J" (layer "F.Cu") (uuid "f3") (at 25 18 180)
  (pad "1" smd rect (at 0 -0.8) (size 1.5 0.4) (layers "F.Cu") (net "GND") (uuid "c1"))
  (pad "2" smd rect (at 0 0) (size 1.5 0.4) (layers "F.Cu") (net "D-") (uuid "c2"))
  (pad "3" smd rect (at 0 0.8) (size 1.5 0.4) (layers "F.Cu") (net "D+") (uuid "c3"))
  (pad "4" smd rect (at 0 1.6) (size 1.5 0.4) (layers "F.Cu") (net "GND") (uuid "c4"))))"#;

/// The widths along a net, from left to right.
fn widths(board: &Board, net: &str) -> Vec<i32> {
    let own = board.tracks.iter().filter(|t| board.nets[t.net.0 as usize] == net);
    let mut own: Vec<_> = own.map(|t| (t.start.min(t.end), t.width)).collect();
    own.sort();
    own.dedup_by_key(|t| t.1);
    own.into_iter().map(|t| t.1).collect()
}

#[test]
fn a_wide_track_gets_narrower_at_small_pads() {
    for mode in [Mode::Shove, Mode::WalkAround] {
        let mut board = Board::parse(FINE).unwrap();
        let is_done = route(&mut board, mode, |r| {
            let spot = |r: &Router, p| r.spot(&pointer(p));
            let wish = Wish { width: Some(1_000_000), ..Wish::default() };
            r.start_route(spot(r, at(10.0, 10.0)), Layer::F_CU, wish).unwrap();
            // It has its full width as soon as there is room, and is one track all the time.
            r.go_to(at(14.0, 10.0).into());
            assert_eq!(r.ends(), Some((at(10.0, 10.0), at(14.0, 10.0))));
            assert_eq!(r.changes().added.len(), 1, "the neck");
            assert_eq!(r.sizes(Spot::default(), Layer::F_CU).width, 1_000_000);
            // Over the other pad, there is a neck at that end too.
            let to = spot(r, at(25.0, 12.0));
            r.go_to(to);
            assert_eq!(r.ends(), Some((at(10.0, 10.0), at(25.0, 12.0))));
            assert_eq!(r.head().len(), 1);
            // It goes away with the pointer.
            r.go_to(at(14.0, 5.0).into());
            assert_eq!(r.changes().added.len(), 1);
            // Taking a click back takes the neck back too.
            assert!(!r.fix(at(14.0, 5.0).into(), false));
            assert!(r.changes().added.len() >= 2);
            assert_eq!(r.undo(), Some(at(14.0, 5.0)));
            assert!(r.changes().is_empty());
            r.go_to(to);
            assert!(r.fix(to, false), "the pad ends the track");
            r.finish(false)
        });
        assert!(is_done);
        assert_eq!(widths(&board, "VCC"), [300_000, 1_000_000, 600_000], "{mode:?}");
    }
}

#[test]
fn nothing_but_a_neck_is_not_a_track() {
    let mut board = Board::parse(FINE).unwrap();
    let is_done = route(&mut board, Mode::Shove, |r| {
        let wish = Wish { width: Some(1_000_000), ..Wish::default() };
        let from = r.spot(&pointer(at(10.0, 10.0)));
        r.start_route(from, Layer::F_CU, wish).unwrap();
        r.go_to(at(14.0, 10.0).into());
        r.finish(false)
    });
    assert!(!is_done);
}

#[test]
fn a_wide_pair_gets_narrower_at_small_pads() {
    for mode in [Mode::Shove, Mode::WalkAround] {
        let mut board = Board::parse(FINE).unwrap();
        let is_done = route(&mut board, mode, |r| {
            let (width, gap) = (Some(600_000), Some(200_000));
            let wish = Wish { width, gap, ..Wish::default() };
            let spot = |r: &Router, p| r.spot(&pointer(p));
            r.start_pair(spot(r, at(10.0, 10.5)), Layer::F_CU, wish).unwrap();
            assert!(r.go_to(at(16.0, 12.0).into()));
            assert!(r.is_ok());
            assert_eq!(r.changes().added.len(), 6, "two necks {:?}", r.changes().added);
            let to = spot(r, at(25.0, 18.0));
            assert!(r.go_to(to) && r.is_ok());
            assert!(r.fix(to, false));
            r.finish(false)
        });
        assert!(is_done);
        for net in ["D+", "D-"] {
            assert_eq!(widths(&board, net), [300_000, 600_000, 400_000], "{mode:?}");
        }
    }
}
