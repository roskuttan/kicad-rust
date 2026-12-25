//! What people decided about findings stays decided, also for KiCad.

mod common;

use common::board;
use ecad_board::Board;
use ecad_drc::{Decisions, Finding, Kind, Severity, check, usual};
use serde_json::{Value, json};

const PADS: &str = r#"(footprint "x" (layer "F.Cu") (uuid "f0000000-0000-4000-8000-000000000001") (at 5 5)
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net "A") (uuid "a0000000-0000-4000-8000-000000000001"))
    (pad "2" smd rect (at 1.1 0) (size 1 1) (layers "F.Cu") (net "B") (uuid "a0000000-0000-4000-8000-000000000002"))
    (pad "3" smd rect (at 2.2 0) (size 1 1) (layers "F.Cu") (net "C") (uuid "a0000000-0000-4000-8000-000000000003")))"#;

/// A board with two gaps of 0.1 mm, and what its project file has.
fn with_project(name: &str, project: &Value) -> Board {
    let board = board(name, "", PADS);
    std::fs::write(board.path.with_extension("kicad_pro"), project.to_string()).unwrap();
    board
}

fn project(board: &Board) -> Value {
    serde_json::from_slice(&std::fs::read(board.path.with_extension("kicad_pro")).unwrap()).unwrap()
}

fn gaps(board: &Board) -> Vec<Finding<Kind>> {
    check(board.clone(), false).findings.into_iter().filter(|f| f.kind == Kind::Clearance).collect()
}

fn words(board: &Board) -> Vec<Option<String>> {
    gaps(board).into_iter().map(|f| f.excluded).collect()
}

#[test]
fn a_finding_that_is_fine_stays_fine() {
    for version in [2, 4] {
        let settings = json!({ "meta": { "version": version }, "rules": { "min_clearance": 0.2 } });
        let project_file = json!({ "board": { "design_settings": settings }, "ecad": { "checks": {} } });
        let board = with_project(&format!("fine{version}"), &project_file);
        let found = gaps(&board);
        assert_eq!(found.len(), 2);
        let mut decisions = Decisions::of(&board);
        decisions.exclude(&found[1], "Same part");
        decisions.save(&board).unwrap();
        assert_eq!(words(&board), [None, Some("Same part".to_owned())]);
        let saved = project(&board);
        let list = &saved["board"]["design_settings"]["drc_exclusions"];
        assert_eq!(list[0].is_object(), version == 4, "{list}");
        assert_eq!(saved["ecad"]["checks"], json!({}));
        assert_eq!(saved["board"]["design_settings"]["rules"], settings["rules"]);

        // Later someone thinks better of it.
        let mut decisions = Decisions::of(&board);
        decisions.include(&found[1]);
        decisions.save(&board).unwrap();
        assert_eq!(words(&board), [None, None]);
    }
}

#[test]
fn a_finding_comes_back_after_a_change_for_the_worse() {
    let board = with_project("moved", &json!({}));
    let mut decisions = Decisions::of(&board);
    gaps(&board).iter().for_each(|f| decisions.exclude(f, ""));
    decisions.save(&board).unwrap();
    let fine = Some(String::new());
    let with = |old: &str, new: &str| {
        let mut other = common::board("changed", "", &PADS.replace(old, new));
        other.path = board.path.clone();
        other
    };
    assert_eq!(words(&board), [fine.clone(), fine.clone()]);
    // The place that is closest stays where it is.
    let closer = with("(at 2.2 0)", "(at 2.15 0)");
    assert_eq!(words(&closer), [fine.clone(), None]);
    assert_eq!(gaps(&closer)[1].details, ["Someone decided that 0.1000 mm is fine here. It is worse now"]);
    let farther = with("(at 2.2 0)", "(at 2.25 0)");
    assert_eq!(words(&farther), [fine.clone(), fine.clone()]);
    let elsewhere = with("(at 5 5)", "(at 6 5)");
    assert_eq!(words(&elsewhere), [None, None]);

    // Whoever decides again decides about what it is now.
    let mut decisions = Decisions::of(&closer);
    decisions.exclude(&gaps(&closer)[1], "");
    decisions.save(&closer).unwrap();
    assert_eq!(words(&closer), [fine.clone(), fine]);
    let sizes = project(&board)["ecad"]["accepted_sizes"].clone();
    assert_eq!(sizes.as_object().unwrap().values().collect::<Vec<_>>(), [&json!(100_000), &json!(50_000)]);
}

/// KiCad can have another place for a finding that somebody accepted there.
#[test]
fn what_is_fine_in_kicad_is_fine_here() {
    let [a, b, c] = [1, 2, 3].map(|n| format!("a0000000-0000-4000-8000-00000000000{n}"));
    let with = |marks: Value| {
        let settings = json!({ "meta": { "version": 2 }, "drc_exclusions": marks });
        words(&with_project("kicad", &json!({ "board": { "design_settings": settings } })))
    };
    let fine = Some(String::new());
    let near = json!([format!("clearance|5550000|5400000|{b}|{a}")]);
    assert_eq!(with(near), [fine.clone(), None]);
    let far = json!([format!("clearance|5550000|9400000|{a}|{b}")]);
    assert_eq!(with(far), [None, None]);
    let of_others = json!([format!("clearance|5550000|5400000|{a}|{c}")]);
    assert_eq!(with(of_others), [None, None]);
}

/// Two things can be too close to each other at two places, and one of them may be fine.
#[test]
fn one_place_says_nothing_about_another() {
    let zone = r#"(footprint "x" (layer "F.Cu") (uuid "f0000000-0000-4000-8000-000000000001") (at 5 5)
        (pad "1" thru_hole circle (at 0 0) (size 1 1) (drill 0.5) (layers "*.Cu") (net "A")
            (uuid "a0000000-0000-4000-8000-000000000001")))
        (zone (net "B") (layers "F.Cu" "B.Cu") (uuid "a0000000-0000-4000-8000-000000000002") (hatch edge 0.5)
            (connect_pads (clearance 0.2)) (min_thickness 0.2) (fill yes)
            (polygon (pts (xy 0 0) (xy 10 0) (xy 10 10) (xy 0 10)))
            (filled_polygon (layer "F.Cu") (pts (xy 5.6 1) (xy 9 1) (xy 9 9) (xy 5.6 9)))
            (filled_polygon (layer "B.Cu") (pts (xy 1 1) (xy 4.4 1) (xy 4.4 9) (xy 1 9))))"#;
    let board = board("two", "", zone);
    std::fs::write(board.path.with_extension("kicad_pro"), "{}").unwrap();
    let found = gaps(&board);
    assert_eq!(found.iter().map(|f| f.layer.as_deref().unwrap()).collect::<Vec<_>>(), ["B.Cu", "F.Cu"]);
    let mut decisions = Decisions::of(&board);
    decisions.exclude(&found[0], "");
    decisions.save(&board).unwrap();
    assert_eq!(words(&board), [Some(String::new()), None]);
}

/// Boards of KiCad 5 have tracks without ids, and what is about a whole board has none either.
#[test]
fn things_without_ids_are_known_too() {
    let track = |y: f64, net: &str| {
        format!(r#"(segment (start 2 {y}) (end 8 {y}) (width 0.2) (layer "F.Cu") (net "{net}"))"#)
    };
    let items = |more: &str| track(2.0, "A") + &track(2.3, "B") + &track(5.0, "C") + &track(5.3, "D") + more;
    let kinds = [Kind::Clearance, Kind::InvalidOutline];
    let look = |more: &str| {
        let mut board = board("no_ids", "", &items(more));
        board.path = board.path.with_file_name("no_ids.kicad_pcb");
        let found = check(board.clone(), false).findings;
        (board, found.into_iter().filter(|f| kinds.contains(&f.kind)).collect::<Vec<_>>())
    };
    let (board, found) = look("");
    let _ = std::fs::remove_file(board.path.with_extension("kicad_pro"));
    assert_eq!(found.len(), 3);
    let mut decisions = Decisions::of(&board);
    let outline = found.iter().find(|f| f.kind == Kind::InvalidOutline).unwrap();
    decisions.exclude(outline, "Only a part");
    decisions.exclude(found.iter().find(|f| f.kind == Kind::Clearance).unwrap(), "");
    decisions.save(&board).unwrap();
    // The middle of the board is elsewhere now.
    let (_, found) = look(&track(9.0, "E"));
    let told: Vec<_> = found.iter().map(|f| (f.kind, f.excluded.as_deref())).collect();
    assert!(told.contains(&(Kind::InvalidOutline, Some("Only a part"))), "{told:?}");
    assert!(told.contains(&(Kind::Clearance, Some(""))) && told.contains(&(Kind::Clearance, None)), "{told:?}");
}

#[test]
fn what_nobody_knows_stays_in_the_file() {
    let unknown = json!({ "marker": { "error_type": "DRCET_FROM_THE_FUTURE" }, "comment": "c" });
    let own = json!(["nothing|1|2|a|b", "old"]);
    let settings = json!({ "meta": { "version": 4 }, "drc_exclusions": [unknown, own] });
    let board = with_project("unknown", &json!({ "board": { "design_settings": settings } }));
    let mut decisions = Decisions::of(&board);
    decisions.exclude(&gaps(&board)[0], "");
    decisions.save(&board).unwrap();
    let list = project(&board)["board"]["design_settings"]["drc_exclusions"].clone();
    assert_eq!(list.as_array().unwrap().len(), 3);
    assert_eq!([&list[1], &list[2]], [&unknown, &own]);
}

#[test]
fn a_kind_can_be_hidden_and_shown_again() {
    let given = json!({ "rule_severities": { "text_thickness": "error" }, "meta": { "version": 2 } });
    let board = with_project("hidden", &json!({ "board": { "design_settings": given } }));
    assert_eq!(Decisions::of(&board).hidden().count(), 0);
    let mut decisions = Decisions::of(&board);
    decisions.set_severity(Kind::Clearance, Severity::Ignore);
    decisions.set_severity(Kind::LineWidth, Severity::Ignore);
    decisions.save(&board).unwrap();
    assert_eq!(gaps(&board), []);
    assert_eq!(check(board.clone(), false).hidden, [Kind::Clearance, Kind::LineWidth]);
    // KiCad 10 knows the one name, KiCad 11 the other.
    let severities = project(&board)["board"]["design_settings"]["rule_severities"].clone();
    assert_eq!(severities, json!({ "clearance": "ignore", "line_width": "ignore", "text_thickness": "ignore" }));

    let mut decisions = Decisions::of(&board);
    decisions.set_severity(Kind::Clearance, usual(Kind::Clearance));
    decisions.save(&board).unwrap();
    assert_eq!((gaps(&board).len(), gaps(&board)[0].severity), (2, Severity::Error));
}

#[test]
fn a_board_without_a_project_gets_one() {
    let mut alone = board("alone", "", PADS);
    let file = alone.path.with_extension("kicad_pro");
    let _ = std::fs::remove_file(&file);
    let mut decisions = Decisions::of(&alone);
    decisions.exclude(&gaps(&alone)[0], "");
    decisions.save(&alone).unwrap();
    assert_eq!(words(&alone), [Some(String::new()), None]);
    assert_eq!(project(&alone)["board"]["design_settings"]["meta"]["version"], 2);
    alone.path = Default::default();
    assert!(decisions.save(&alone).is_err());
}
