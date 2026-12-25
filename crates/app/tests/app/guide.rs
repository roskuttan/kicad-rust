//! The guide: what is still open, what comes next, and lessons.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::document::Document;
use ecad_app::input::Key;
use ecad_app::origin::Origin;
use ecad_board::Board;
use ecad_guide::{Stage, State};
use std::time::Duration;

impl Person {
    pub fn waits_for_the_path(&mut self) {
        self.wait(0.5);
        for _ in 0..5_000 {
            if !self.app.guide.is_behind() && self.app.guide.path().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
            self.wait(0.01);
        }
        panic!("there is no path");
    }

    /// The tips of a step, by their titles.
    pub fn open_in(&self, stage: Stage) -> Vec<String> {
        let step = self.app.guide.path().unwrap().step(stage);
        step.tips.iter().map(|t| t.title.clone()).collect()
    }
}

#[test]
fn a_tip_is_settled_with_one_click_and_one_undo_takes_it_back() {
    let (mut p, _) = Person::with_schematic("guide");
    p.waits_for_the_path();
    let before = p.open_in(Stage::Schematic);
    let i = before.iter().position(|t| t == "Pin 2 of R3 is open").expect("it is open");

    // R3 is on the sheet below, so one gets there.
    p.app.look_at_stage(Stage::Schematic);
    p.app.show_tip(i);
    p.wait(1.0);
    assert_eq!(p.doc().pages.as_ref().unwrap().sheet, 1);
    assert_eq!(p.has(), ["Part  R3"]);

    p.app.fix_tip(i);
    assert_eq!(p.open_in(Stage::Schematic).len(), before.len() - 1);
    assert_eq!(p.doc().pages.as_ref().unwrap().page().no_connects.len(), 1);
    p.command('z');
    p.waits_for_the_path();
    assert_eq!(p.open_in(Stage::Schematic), before);
}

#[test]
fn the_path_follows_what_is_drawn() {
    let (mut p, _) = Person::with_schematic("follow");
    p.waits_for_the_path();
    let of_r3 = |p: &Person| p.open_in(Stage::Schematic).iter().any(|t| t.contains("R3"));
    assert!(of_r3(&p));
    p.app.run(Command::NextSheet);
    p.wait(1.0);
    p.clicks(50.8, 101.6);
    p.presses(Key::Delete);
    assert!(p.app.guide.is_behind());
    p.waits_for_the_path();
    assert!(!of_r3(&p));
    // Without footprints there is nothing to place yet.
    let path = p.app.guide.path().unwrap();
    assert_eq!(path.step(Stage::Placement).state, State::Ahead);
    assert_eq!(p.app.next_step().unwrap().stage, Stage::Schematic);
}

#[test]
fn f1_opens_the_card_and_escape_closes_a_lesson() {
    let (mut p, _) = Person::with_schematic("lesson");
    p.waits_for_the_path();
    p.presses(Key::F1);
    assert!(p.app.guide.shown);
    p.app.read("open-pin");
    p.app.read("net");
    p.clicks(50.8, 50.8);
    let selected = p.has();
    p.presses(Key::Escape);
    // First the lessons go, then the selection.
    assert!(p.app.guide.lesson().is_none());
    assert_eq!(p.has(), selected);
    p.presses(Key::Escape);
    assert!(p.has().is_empty());
    p.presses(Key::F1);
    assert!(!p.app.guide.shown);
}

#[test]
fn a_course_begins_in_a_project_of_its_own_and_goes_on_there() {
    let home = std::env::temp_dir().join(format!("ecad-course-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let (mut p, _) = Person::with_schematic("course");
    p.app.home = Some(home.clone());
    p.waits_for_the_path();
    let before = p.doc().path.clone();

    // Escape leads back to what was open.
    p.app.run(Command::Start);
    p.wait(0.1);
    assert!(p.app.is_at_start());
    p.presses(Key::Escape);
    assert!(!p.app.is_at_start());

    let light = ecad_guide::course("light").unwrap();
    let opens = |p: &mut Person| {
        while p.app.is_loading() || p.app.is_loading_other() {
            std::thread::sleep(Duration::from_millis(1));
            p.wait(0.01);
        }
        p.waits_for_the_path();
    };
    p.app.take_course(light);
    opens(&mut p);
    let file = home.join("Light an LED/Light an LED.kicad_sch");
    assert_eq!(p.doc().path, file);
    assert_eq!(p.app.kept.courses, [(file.clone(), "light".to_owned())]);
    assert!(p.app.guide.shown);
    assert_eq!(p.app.guide.run().unwrap().task().unwrap().0, 0);

    // Another project has no course, and the course is found again.
    p.app.open(before);
    opens(&mut p);
    assert!(p.app.guide.run().is_none() && !p.app.guide.shown);
    p.app.take_course(light);
    opens(&mut p);
    assert_eq!(p.doc().path, file);
    assert_eq!(p.app.kept.courses.len(), 1);
    std::fs::remove_dir_all(&home).unwrap();
}

/// A memory line that changes layers, with the only ground via far from there.
const LINE: &str = r#"(kicad_pcb (version 20260206) (generator "x") (general (thickness 1.6))
    (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
    (gr_rect (start 0 0) (end 100 60) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))
    (footprint "Package_DFN:QFN-56" (layer "F.Cu") (at 10 30) (property "Reference" "U1" (at 0 0) (layer "F.SilkS"))
        (pad "1" smd rect (at 0 0) (size 0.3 0.2) (layers "F.Cu") (net "/DDR_A3")) (pad "2" thru_hole circle (at 0 20) (size 1 1) (drill 0.5) (layers "*.Cu") (net "GND")))
    (footprint "Package_DFN:QFN-56" (layer "B.Cu") (at 90 30) (property "Reference" "U2" (at 0 0) (layer "B.SilkS"))
        (pad "1" smd rect (at 0 0) (size 0.3 0.2) (layers "B.Cu") (net "/DDR_A3")) (pad "2" thru_hole circle (at 0 20) (size 1 1) (drill 0.5) (layers "*.Cu") (net "GND")))
    (segment (start 10 30) (end 50 30) (width 0.2) (layer "F.Cu") (net "/DDR_A3"))
    (via (at 50 30) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "/DDR_A3"))
    (segment (start 50 30) (end 90 30) (width 0.2) (layer "B.Cu") (net "/DDR_A3"))
    (zone (net "GND") (layers "In1.Cu" "In2.Cu") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2) (fill yes)
        (polygon (pts (xy 1 1) (xy 99 1) (xy 99 59) (xy 1 59)))
        (filled_polygon (layer "In1.Cu") (pts (xy 1 1) (xy 99 1) (xy 99 59) (xy 1 59)))
        (filled_polygon (layer "In2.Cu") (pts (xy 1 1) (xy 99 1) (xy 99 59) (xy 1 59)))))"#;

#[test]
fn advice_about_a_fast_track_is_taken_with_one_click() {
    let mut p = Person::at(Document::new("line.kicad_pcb".into(), Board::parse(LINE).unwrap()));
    p.waits_for_the_path();
    p.app.look_at_stage(Stage::Tracks);
    assert_eq!(p.open_in(Stage::Tracks), ["DDR_A3 needs a GND via beside it"]);
    // Advice holds nothing up.
    assert_eq!(p.app.guide.path().unwrap().step(Stage::Tracks).state, State::Done);
    p.app.show_tip(0);
    p.wait(1.0);
    p.app.fix_tip(0);
    assert_eq!(p.doc().board.vias.len(), 2);
    assert!(p.open_in(Stage::Tracks).is_empty());
    p.waits_for_the_path();
    assert!(p.open_in(Stage::Tracks).is_empty());
    p.command('z');
    assert_eq!(p.doc().board.vias.len(), 1);
    p.waits_for_the_path();
    assert_eq!(p.open_in(Stage::Tracks), ["DDR_A3 needs a GND via beside it"]);
}

#[test]
fn ground_flows_in_with_one_click() {
    let zone = LINE.find("(zone").unwrap();
    let bare = format!("{})", &LINE[..zone]);
    let mut p = Person::at(Document::new("bare.kicad_pcb".into(), Board::parse(&bare).unwrap()));
    p.waits_for_the_path();
    p.app.look_at_stage(Stage::Tracks);
    let title = "DDR_A3 has no ground under it";
    let i = p.open_in(Stage::Tracks).iter().position(|t| t == title).expect("there is none");
    p.app.fix_tip(i);
    for _ in 0..5_000 {
        if !p.doc().board.zones[0].fills.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
        p.wait(0.01);
    }
    p.waits_for_the_path();
    let zone = &p.doc().board.zones[0];
    assert!(!zone.fills.is_empty(), "the copper follows by itself");
    assert!(!p.open_in(Stage::Tracks).iter().any(|t| t == title));
    // Both are one step.
    p.command('z');
    assert!(p.doc().board.zones.is_empty());
}

#[test]
fn a_capacitor_goes_to_its_chip_with_one_click() {
    let far = LINE.replacen(
        "(segment",
        r#"(footprint "Capacitor_SMD:C_0603" (layer "F.Cu") (at 80 10) (property "Reference" "C1" (at 0 0) (layer "F.SilkS"))
        (pad "1" smd rect (at -0.8 0) (size 0.8 0.9) (layers "F.Cu") (net "+3V3")) (pad "2" smd rect (at 0.8 0) (size 0.8 0.9) (layers "F.Cu") (net "GND")))
        (footprint "Package_SO:SOIC-8" (layer "F.Cu") (at 20 10) (property "Reference" "U3" (at 0 0) (layer "F.SilkS"))
        (pad "1" smd rect (at -2.7 0) (size 1.5 0.6) (layers "F.Cu") (net "GND") (pintype "power_in"))
        (pad "2" smd rect (at 2.7 0) (size 1.5 0.6) (layers "F.Cu") (net "+3V3") (pintype "power_in"))) (segment"#,
        1,
    );
    let mut p = Person::at(Document::new("far.kicad_pcb".into(), Board::parse(&far).unwrap()));
    p.waits_for_the_path();
    p.app.look_at_stage(Stage::Placement);
    let title = "U3 needs a capacitor closer to its supply pin";
    let i = p.open_in(Stage::Placement).iter().position(|t| t == title).expect("it is far away");
    p.app.fix_tip(i);
    p.waits_for_the_path();
    assert!(!p.open_in(Stage::Placement).iter().any(|t| t == title));
    let c = p.doc().board.footprints.iter().find(|f| f.reference() == "C1").unwrap();
    assert!(c.pads[0].position.x < 30_000_000, "{:?}", c.pads[0].position);
}

#[test]
fn everything_on_the_start_screen_can_be_reached_with_keys() {
    let home = std::env::temp_dir().join(format!("ecad-keys-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let (mut p, _) = Person::with_schematic("keys");
    p.app.home = Some(home.clone());
    p.app.recent.clear();
    p.app.run(Command::Start);
    p.wait(0.1);
    p.presses(Key::Tab);
    let first = p.app.ui.focus().expect("the first button");
    let mut stops = 1;
    loop {
        p.presses(Key::Tab);
        if p.app.ui.focus() == Some(first) {
            break;
        }
        stops += 1;
    }
    // New, open, a folder, back, tools one may know, preferences, and the courses.
    assert_eq!(stops, 4 + Origin::ALL.len() + 1 + ecad_guide::courses().len());

    // From "Open" to the right is the first course.
    p.presses(Key::Down);
    p.presses(Key::Right);
    p.presses(Key::Enter);
    p.wait(0.1);
    while p.app.is_loading() || p.app.is_loading_other() {
        std::thread::sleep(Duration::from_millis(1));
        p.wait(0.01);
    }
    assert_eq!(p.app.kept.courses[0].1, "light");
    assert!(!p.app.is_at_start());
    std::fs::remove_dir_all(&home).unwrap();
}
