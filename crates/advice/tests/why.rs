//! Why tracks and vias are as they are: a small board where all is well, and then one thing at a
//! time that is not.

use ecad_advice::{Advisor, Because, Laid, Verdict};
use ecad_board::{Board, Layer};
use ecad_geom::{MM, Pt, pt};
use ecad_guide::Change;
use ecad_rules::{NoShapes, Rules};

/// Two resistors 20 mm apart, and one that can be in between.
fn board(items: &[&str]) -> Board {
    let resistor = |name: &str, x: f64, a: &str, b: &str| {
        let pad = |number: u32, x: f64, net: &str| {
            format!(
                r#"(pad "{number}" smd rect (at {x} 0) (size 0.8 0.8) (layers "F.Cu") (net "{net}")
                (pintype "passive"))"#
            )
        };
        format!(
            r#"(footprint "Resistor_SMD:R_0603" (layer "F.Cu") (at {x} 20)
            (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
            (property "Value" "1k" (at 0 0) (layer "F.Fab")) {} {})"#,
            pad(1, -0.8, a),
            pad(2, 0.8, b)
        )
    };
    let (left, right) =
        (resistor("R1", 10.0, "/IN", "/SIG"), resistor("R2", 31.6, "/SIG", "/OUT"));
    let text = format!(
        r#"(kicad_pcb (version 20260206) (generator "x") (general (thickness 1.6))
        (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
        (gr_rect (start 0 0) (end 60 40) (stroke (width 0.1) (type solid)) (fill no)
            (layer "Edge.Cuts"))
        {left} {right} {})"#,
        items.concat()
    );
    Board::parse(text).unwrap()
}

fn track(layer: &str, net: &str, points: &[(f64, f64)]) -> String {
    let leg = |w: &[(f64, f64)]| {
        format!(
            r#"(segment (start {} {}) (end {} {}) (width 0.25) (layer "{layer}") (net "{net}"))"#,
            w[0].0, w[0].1, w[1].0, w[1].1
        )
    };
    points.windows(2).map(leg).collect()
}

fn via(x: f64, y: f64) -> String {
    format!(
        r#"(via (at {x} {y}) (size 0.8) (drill 0.4) (layers "F.Cu" "B.Cu") (net "/SIG"))"#
    )
}

/// All that is said about one track or via, which is the one at a place.
fn why(board: &Board, x: f64, y: f64) -> Vec<Because> {
    let at = |p: Pt| p == pt((x * f64::from(MM)) as i32, (y * f64::from(MM)) as i32);
    let track = board.tracks.iter().find(|t| at(t.start)).map(Laid::Track);
    let via = board.vias.iter().find(|v| at(v.position)).map(Laid::Via);
    let laid = via.or(track).expect("nothing is there");
    let advisor = Advisor::new(board, &Rules::load(board, &NoShapes));
    advisor.reasons(board, None, &[laid], &|l: Layer| l.name()).remove(0).1
}

fn told(board: &Board, x: f64, y: f64) -> Vec<(Verdict, String)> {
    why(board, x, y).into_iter().map(|b| (b.verdict, b.says)).collect()
}

/// Makes the change that is offered.
fn settled(board: &Board, x: f64, y: f64) -> Board {
    let fix = why(board, x, y).into_iter().find_map(|b| b.fix).expect("there is no fix");
    let Change::Board(change) = fix.change else { panic!("not on the board") };
    let mut new = board.clone();
    new.edit(fix.label, |e| change(e)).unwrap();
    new
}

const STRAIGHT: [(f64, f64); 2] = [(10.8, 20.0), (30.8, 20.0)];

#[test]
fn a_short_track_is_good() {
    let board = board(&[&track("F.Cu", "/SIG", &STRAIGHT)]);
    let told = told(&board, 10.8, 20.0);
    assert_eq!(told[0], (Verdict::Fact, "It joins R1 with R2.".into()));
    assert_eq!(told[1], (Verdict::Good, "It goes the short way: 20 mm from pin to pin.".into()));
    assert_eq!(told[2].0, Verdict::Good, "{}", told[2].1);
    assert_eq!(told.len(), 3);
}

#[test]
fn a_detour_has_a_reason_or_is_a_flaw() {
    let around = track("F.Cu", "/SIG", &[(10.8, 20.0), (10.8, 10.0), (30.8, 10.0), (30.8, 20.0)]);
    let free = board(&[&around]);
    let (verdict, says) = told(&free, 10.8, 20.0).remove(1);
    assert_eq!(says, "It is 20 mm longer than the shortest way, which is free on F.Cu.");
    assert_eq!(verdict, Verdict::Flaw);

    let new = settled(&free, 10.8, 20.0);
    assert_eq!(new.tracks.len(), 1);
    assert!(told(&new, 10.8, 20.0).iter().all(|t| t.0 != Verdict::Flaw));

    let full = board(&[&around, &track("F.Cu", "/OTHER", &[(20.0, 15.0), (20.0, 25.0)])]);
    let (verdict, says) = told(&full, 10.8, 20.0).remove(1);
    assert_eq!(says, "It is 20 mm longer than the shortest way: OTHER is in between.");
    assert_eq!(verdict, Verdict::Fact);
}

#[test]
fn a_loose_end_goes_with_all_that_leads_to_it() {
    let branch = track("F.Cu", "/SIG", &[(20.0, 20.0), (20.0, 12.0)]);
    let below = track("B.Cu", "/SIG", &[(20.0, 12.0), (25.0, 12.0)]);
    let board = board(&[&track("F.Cu", "/SIG", &STRAIGHT), &branch, &via(20.0, 12.0), &below]);
    let first = why(&board, 20.0, 12.0).remove(0);
    assert_eq!(first.says, "It leads nowhere: no pin is joined beyond it. It can go.");
    let last = board.tracks.iter().find(|t| t.layer == Layer::B_CU).unwrap();
    let advisor = Advisor::new(&board, &Rules::load(&board, &NoShapes));
    let all = advisor.reasons(&board, None, &[Laid::Track(last)], &|l| l.name()).remove(0).1;
    assert!(all[0].says.starts_with("It leads nowhere"), "{}", all[0].says);
    let Some(Change::Board(change)) = all[0].fix.clone().map(|f| f.change) else { panic!() };
    let mut new = board.clone();
    new.edit("fix", |e| change(e)).unwrap();
    assert_eq!((new.tracks.len(), new.vias.len()), (1, 0));
    assert_eq!(told(&new, 10.8, 20.0)[0].1, "It joins R1 with R2.");
}

#[test]
fn a_via_is_there_for_what_is_in_the_way() {
    let front = track("F.Cu", "/SIG", &[(10.8, 20.0), (15.0, 20.0)]);
    let back = track("B.Cu", "/SIG", &[(15.0, 20.0), (25.0, 20.0)]);
    let rest = track("F.Cu", "/SIG", &[(25.0, 20.0), (30.8, 20.0)]);
    let own = [front, via(15.0, 20.0), back, via(25.0, 20.0), rest].concat();
    let wall = track("F.Cu", "/OTHER", &[(20.0, 15.0), (20.0, 25.0)]);
    let (verdict, says) = told(&board(&[&own, &wall]), 15.0, 20.0).remove(1);
    assert_eq!(says, "It changes to B.Cu, as OTHER is in the way on F.Cu.");
    assert_eq!(verdict, Verdict::Good);

    let free = board(&[&own]);
    let (verdict, says) = told(&free, 15.0, 20.0).remove(1);
    assert_eq!(says, "The 10 mm on B.Cu would fit on F.Cu too, without this via.");
    assert_eq!(verdict, Verdict::Flaw);
    let new = settled(&free, 15.0, 20.0);
    assert_eq!((new.tracks.len(), new.vias.len()), (3, 0));
    assert!(new.tracks.iter().all(|t| t.layer == Layer::F_CU));
}

#[test]
fn locked_copper_stays() {
    let around = [(10.8, 20.0), (10.8, 10.0), (30.8, 10.0), (30.8, 20.0)];
    let around = track("F.Cu", "/SIG", &around).replace("(width", "(locked yes) (width");
    let all = why(&board(&[&around]), 10.8, 20.0);
    assert_eq!(all[1].verdict, Verdict::Flaw);
    assert!(all[1].fix.is_none());
}

#[test]
fn a_board_is_judged_as_a_whole() {
    let branch = track("F.Cu", "/SIG", &[(20.0, 20.0), (20.0, 12.0), (24.0, 8.0)]);
    let board = board(&[&track("F.Cu", "/SIG", &STRAIGHT), &branch]);
    let advisor = Advisor::new(&board, &Rules::load(&board, &NoShapes));
    let judged = advisor.judge(&board, None, None, &|l| l.name());
    // The two resistors are fine as well.
    assert_eq!((judged.fine, judged.flawed, judged.open), (3, 2, 0));
    // Both tracks of the branch have the same one.
    assert_eq!(judged.flaws.len(), 1);
}
