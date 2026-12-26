//! One mistake at a time, on boards that are as small as they can be.

use ecad_board::Board;
use ecad_compute::{Choice, Compute, Watch};
use ecad_drc::Kind;
use ecad_mend::{Mend, Mender, Refusal};

const EDGE: &str = r#"(gr_rect (start 0 0) (end 20 10) (stroke (width 0.1) (type solid)) (fill none) (layer "Edge.Cuts"))"#;

/// A part with one round pad for each place and net.
fn pads(name: &str, all: &[(f64, f64, &str)]) -> String {
    let pads: String = all
        .iter()
        .enumerate()
        .map(|(i, (x, y, net))| {
            let i = i + 1;
            format!(r#"(pad "{i}" thru_hole circle (at {x} {y}) (size 1.6 1.6) (drill 0.8) (layers "*.Cu" "*.Mask") (net "{net}") (uuid "{name}-{i}"))"#)
        })
        .collect();
    format!(
        r#"(footprint "x:{name}" (layer "F.Cu") (at 0 0) (uuid "{name}") (property "Reference" "{name}" (at 5 -5) (layer "F.Fab")) {pads})"#
    )
}

fn track(net: &str, from: [f64; 2], to: [f64; 2], width: f64, more: &str) -> String {
    let [a, b] = [from, to].map(|p| format!("{} {}", p[0], p[1]));
    format!(
        r#"(segment (start {a}) (end {b}) (width {width}) (layer "F.Cu") (net "{net}") {more} (uuid "{net} {a} {b}"))"#
    )
}

fn mender(items: &str) -> Mender {
    let layers = r#"(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user)
        (5 "F.SilkS" user) (25 "Edge.Cuts" user) (35 "F.Fab" user))"#;
    let text =
        format!("(kicad_pcb (version 20260206) (generator \"test\") {layers} {EDGE} {items})");
    Mender::new(Board::parse(text).unwrap())
}

fn mend(mender: &Mender, kind: Kind) -> Result<Mend, Refusal> {
    let all: Vec<_> = mender.findings().map(|f| (f.kind, &f.message)).collect();
    let f = mender.findings().find(|f| f.kind == kind);
    let f = f.unwrap_or_else(|| panic!("no {kind:?} in {all:?}"));
    mender.mend(f, &Compute::new(Choice::default()), &Watch::default())
}

/// Nothing is wrong any more, but for footprints that no library has.
fn is_good(board: &Board) -> bool {
    let is_known = |k: Kind| matches!(k, Kind::LibFootprintIssues | Kind::MissingCourtyard);
    Mender::new(board.clone()).findings().all(|f| is_known(f.kind))
}

/// Two pads on the left and right that belong together, and one between them that does not.
fn three() -> String {
    pads("J1", &[(3.0, 5.0, "A"), (17.0, 5.0, "A"), (10.0, 5.0, "B")])
}

#[test]
fn a_track_that_is_too_close_goes_around() {
    let close = track("A", [3.0, 5.0], [10.0, 6.0], 0.2, "")
        + &track("A", [10.0, 6.0], [17.0, 5.0], 0.2, "");
    let mender = mender(&(three() + &close));
    let old = mender.board().doc.write(Default::default());
    let mut mend = mend(&mender, Kind::Clearance).unwrap();
    assert!(is_good(&mend.board));
    assert_eq!(mend.gone.len(), 2);
    assert!(mend.words.starts_with("Lays A anew here: "), "{}", mend.words);
    // One step back leads to where it was.
    assert_eq!(mend.board.undo().as_deref(), Some("Repair"));
    assert_eq!(mend.board.doc.write(Default::default()), old);
}

#[test]
fn a_loose_end_goes_and_a_missing_track_comes() {
    let joined = track("A", [3.0, 5.0], [3.0, 2.0], 0.2, "")
        + &track("A", [3.0, 2.0], [17.0, 2.0], 0.2, "")
        + &track("A", [17.0, 2.0], [17.0, 5.0], 0.2, "");
    let loose = joined + &track("A", [10.0, 2.0], [10.0, 3.5], 0.2, "");
    let first = mend(&mender(&(three() + &loose)), Kind::TrackDangling).unwrap();
    assert_eq!(first.words, "Takes away 1.5 mm of track, which nothing needs.");
    assert!(first.new.is_empty() && is_good(&first.board));

    let second = mend(&mender(&three()), Kind::UnconnectedItems).unwrap();
    assert!(second.words.starts_with("Joins A with "), "{}", second.words);
    assert!(second.gone.is_empty() && is_good(&second.board));
}

#[test]
fn only_the_size_changes_where_that_is_enough() {
    let two = pads("J1", &[(3.0, 5.0, "A"), (17.0, 5.0, "A")]);
    let thin = track("A", [3.0, 5.0], [17.0, 5.0], 0.05, "");
    let mend_thin = mend(&mender(&(two.clone() + &thin)), Kind::TrackWidth).unwrap();
    assert_eq!(mend_thin.words, "Makes the track 0.2 mm wide.");
    assert_eq!(mend_thin.gone, mend_thin.new);
    assert!(is_good(&mend_thin.board));

    let on_back = track("A", [10.0, 5.0], [17.0, 5.0], 0.2, "").replace("F.Cu", "B.Cu");
    let via =
        r#"(via (at 10 5) (size 0.6) (drill 0.1) (layers "F.Cu" "B.Cu") (net "A") (uuid "via"))"#;
    let small = two + &track("A", [3.0, 5.0], [10.0, 5.0], 0.2, "") + &on_back + via;
    let mend_small = mend(&mender(&small), Kind::DrillOutOfRange).unwrap();
    assert_eq!(mend_small.words, "Makes the via 0.6 mm wide, with a hole of 0.3 mm.");
    assert!(is_good(&mend_small.board));
}

#[test]
fn what_is_locked_stays_and_what_nobody_can_do_is_said() {
    let close = track("A", [3.0, 5.0], [10.0, 6.0], 0.2, "(locked yes)")
        + &track("A", [10.0, 6.0], [17.0, 5.0], 0.2, "(locked yes)");
    assert_eq!(mend(&mender(&(three() + &close)), Kind::Clearance).unwrap_err(), Refusal::Locked);
    let near = pads("J1", &[(3.0, 5.0, "A"), (4.65, 5.0, "B")]);
    assert_eq!(mend(&mender(&near), Kind::Clearance).unwrap_err(), Refusal::Parts);
    // Walls of locked copper on both sides leave no way.
    let wall = |x: f64, layer: &str| {
        track("B", [x, 0.5], [x, 9.5], 0.2, "(locked yes)").replace("F.Cu", layer)
    };
    let shut = three() + &wall(10.0, "F.Cu") + &wall(10.0, "B.Cu");
    assert_eq!(mend(&mender(&shut), Kind::UnconnectedItems).unwrap_err(), Refusal::NoWay);
}

#[test]
fn all_at_once_is_one_step() {
    let items = three()
        + &track("A", [3.0, 5.0], [10.0, 6.0], 0.2, "")
        + &track("A", [10.0, 6.0], [17.0, 5.0], 0.2, "")
        + &track("B", [10.0, 5.0], [10.0, 3.0], 0.05, "");
    let mender = mender(&items);
    let old = mender.board().doc.write(Default::default());
    let (after, done, _) =
        mender.mend_all(true, &Compute::new(Choice::default()), &Watch::default());
    let mut board = after.board().clone();
    assert!(!done.is_empty() && is_good(&board), "{done:?}");
    assert_eq!(board.undo().as_deref(), Some("Repair"));
    assert_eq!(board.doc.write(Default::default()), old);
    assert_eq!(board.undo(), None);
}
