//! Antennas of small boards: which there are, where they are fed, and where they ring.

#![allow(dead_code)]

mod boards;

use boards::Kind;
use ecad_advice::Advisor;
use ecad_antenna::{Antenna, Case, Found, Model, Options, find};
use ecad_board::Board;
use ecad_rules::{NoShapes, Rules};

fn open(text: &str) -> (Board, Advisor) {
    let board = Board::parse(text).unwrap();
    let rules = Rules::load(&board, &NoShapes);
    let advisor = Advisor::new(&board, &rules);
    (board, advisor)
}

fn copper(found: Vec<Found>) -> Antenna {
    match found.as_slice() {
        [Found::Copper(a)] => a.clone(),
        other => panic!("{other:?}"),
    }
}

/// The frequency of the best match in gigahertz, and what comes back there as a part of the wave.
fn rings(board: &Board, advisor: &Advisor, antenna: &Antenna, step: f64, case: Option<Case>) -> (f64, f64) {
    let surface = Default::default();
    let options = Options { from: 1.6e9, to: 3.2e9, step: Some(step), case: [case, None], surface, listen: vec![] };
    let model = Model::new(advisor, board, antenna, options).unwrap();
    let seen = model.solve(&mut |_| true);
    let all = seen.hertz.iter().zip(&seen.back).map(|(f, b)| (f / 1e9, b.magnitude()));
    let best = all.min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
    println!("{} cells, {} steps: {best:.3?}", seen.cells, seen.steps);
    best
}

#[test]
fn finds_what_is_there() {
    let (board, advisor) = open(&boards::board([40.0, 40.0], Kind::Part, ""));
    let a = copper(find(&advisor, &board));
    assert_eq!(a.part, Some(0));
    assert_eq!(a.band.unwrap().name, "2.4 GHz");
    // The analyzer is joined to the line, on the side away from the antenna, over ground.
    assert!((a.feed.at.x, a.feed.layer) == (25_000_000, 0) && a.feed.at.y > 7_500_000 && a.feed.along[1] > 0.99);
    let (board, advisor) = open(&boards::board([40.0, 40.0], Kind::Tracks, ""));
    let a = copper(find(&advisor, &board));
    assert!(a.part.is_none() && a.feed.at.x == 25_000_000 && a.feed.at.y > 7_000_000);
    assert!(!a.stretches().is_empty());
    let (board, advisor) = open(&boards::board([40.0, 40.0], Kind::Bought, ""));
    assert!(matches!(find(&advisor, &board).as_slice(), [Found::Part { part: 0, .. }]));
}

#[test]
fn rings_where_a_measured_one_did() {
    let (board, advisor) = open(&boards::measured());
    let a = copper(find(&advisor, &board));
    let (at, _) = rings(&board, &advisor, &a, 0.4, None);
    assert!((at / 2.335 - 1.0).abs() < 0.04, "{at}");
    // A lid close to it makes it ring lower.
    let (lid, _) = rings(&board, &advisor, &a, 0.4, Some(Case::plastic(0.5, 2.0)));
    assert!(lid < at - 0.05, "{lid}");
}
