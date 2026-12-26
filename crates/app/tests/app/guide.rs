//! The guide: what is still open, what comes next, and lessons.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::document::Document;
use ecad_app::input::{Event, Key};
use ecad_app::origin::Origin;
use ecad_board::Board;
use ecad_guide::{Do, Stage, State};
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

/// `R1` takes one watt. `R3` is there already, in a size that is much too small for that.
#[test]
fn a_part_gets_a_size_that_exists_for_its_value() {
    let (_, dir) = Person::with_schematic("size");
    let file = dir.join("power.kicad_sch");
    let text = std::fs::read_to_string(&file).unwrap();
    let small =
        r#"(property "Footprint" "Resistor_SMD:R_0805_2012Metric" (at 0 0 0)) (property "MPN""#;
    std::fs::write(&file, text.replace("\"10k\"", "\"1R 1W\"").replace("(property \"MPN\"", small))
        .unwrap();
    let file = dir.join("test.kicad_sch");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replacen("\"10k\"", "\"1R 1W\"", 1)).unwrap();
    let mut p = Person::at(Document::open(&file).unwrap());
    p.waits_for_the_path();
    let tips = |p: &Person| p.open_in(Stage::Parts);
    let is_told =
        |p: &Person, name: &str| tips(p).contains(&format!("{name} is too small for 1 W"));
    assert!(is_told(&p, "R3") && !is_told(&p, "R1"), "{:?}", tips(&p));

    // Of those that have none yet, the one for a watt gets a large one at once.
    p.app.run(Command::Usual);
    let has = |p: &Person, name: &str| {
        let design = &p.doc().pages.as_ref().unwrap().design;
        let part = design.parts.iter().find(|s| s.reference == name).unwrap();
        design.symbol(part).field("Footprint").unwrap_or_default().to_owned()
    };
    p.waits_until("there are footprints", |p| !has(p, "R1").is_empty());
    assert_eq!(has(&p, "R1"), "Resistor_SMD:R_2512_6332Metric");
    assert_eq!(has(&p, "R2"), "Resistor_SMD:R_0805_2012Metric");

    // The other one is put right with one click.
    p.waits_for_the_path();
    let i = tips(&p).iter().position(|t| t.starts_with("R3 is too small")).unwrap();
    p.app.look_at_stage(Stage::Parts);
    p.app.show_tip(i);
    p.wait(1.0);
    p.app.fix_tip(i);
    p.waits_for_the_path();
    assert_eq!(has(&p, "R3"), "Resistor_SMD:R_2512_6332Metric");
    assert!(!is_told(&p, "R3"));
    std::fs::remove_dir_all(dir).unwrap();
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
    // Work in the background may still write there.
    drop(p);
    let _ = std::fs::remove_dir_all(&home);
}

/// Does what each task asks for by its button and by what is marked on the page, as a beginner
/// would, until the schematic is done. `places` is where the parts go.
fn follows(p: &mut Person, places: &[(f64, f64)]) {
    let mut places = places.iter();
    for _ in 0..80 {
        let run = p.app.guide.run().unwrap();
        let (_, task) = run.task().unwrap();
        let ask = run.ask.clone().unwrap_or_else(|| panic!("“{}” asks for nothing", task.title));
        let mm = |at: ecad_geom::Pt| (at.x as f64 / 1e6, at.y as f64 / 1e6);
        // On the button.
        p.does(Event::Pointer([800.0, 740.0]));
        match ask.act {
            Do::Next => return,
            Do::Place(_) | Do::Power(_) => {
                p.app.do_task();
                p.waits_until("the libraries are read", |p| !p.app.is_reading_libraries());
                p.presses(Key::Enter);
                let own =
                    || *places.next().unwrap_or_else(|| panic!("a part for “{}”", task.title));
                let (x, y) = ask.pin.map_or_else(own, |(_, at)| mm(at));
                p.clicks(x, y);
            }
            Do::Wire => {
                let gap = ask.gap.unwrap_or_else(|| panic!("“{}” shows no wire", task.title));
                p.app.do_task();
                for (x, y) in [mm(gap.from), mm(gap.to)] {
                    p.clicks(x, y);
                }
            }
            Do::Value => {
                p.app.do_task();
                p.types("10k");
                p.presses(Key::Enter);
            }
            act => panic!("{act:?}"),
        }
        p.waits_for_the_path();
    }
    panic!("“{}” does not end", p.app.guide.run().unwrap().task().unwrap().1.title);
}

/// Goes through a whole course, up to the files. The circuit has to be the one that is meant.
fn plays(id: &str, places: &[(f64, f64)], nets: &[&str]) {
    let home = std::env::temp_dir().join(format!("ecad-plays-{id}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let (mut p, _) = Person::with_schematic(&format!("{id}-before"));
    p.app.home = Some(home.clone());
    let course = ecad_guide::course(id).unwrap();
    p.app.take_course(course);
    p.waits_until("it is open", |p| !p.app.is_loading() && !p.app.is_loading_other());
    p.waits_for_the_path();
    follows(&mut p, places);
    let pages = p.doc().pages.as_ref().unwrap();
    let all = pages.nets.all.iter().map(|n| {
        let mut on: Vec<String> =
            n.nodes.iter().map(|n| format!("{}.{}", n.reference, n.pin)).collect();
        on.sort();
        on.join(" ")
    });
    let mut joined: Vec<String> = all.filter(|n| n.contains(' ')).collect();
    joined.sort();
    assert_eq!(joined, nets);
    // What no task speaks of is marked as unused.
    while !p.open_in(Stage::Schematic).is_empty() {
        let tips = p.open_in(Stage::Schematic);
        assert!(tips[0].ends_with("is open"), "{tips:?}");
        p.app.fix_tip(0);
        p.waits_for_the_path();
    }
    let title = |p: &Person| p.app.guide.run().unwrap().task().map(|(_, t)| t.title.clone());
    assert_eq!(title(&p).unwrap(), "Choose footprints and fill the board");
    p.app.run(Command::Usual);
    p.waits_until("there are footprints", |p| {
        let design = &p.doc().pages.as_ref().unwrap().design;
        design.parts.iter().all(|s| {
            s.reference.starts_with('#')
                || design.symbol(s).field("Footprint").is_some_and(|f| !f.is_empty())
        })
    });
    p.app.run(Command::Update);
    p.waits_until("the board is shown", |p| p.doc().pages.is_none());
    p.waits_for_the_path();
    p.app.run(Command::Arrange);
    p.waits_until("it is placed", |p| p.app.layouts_wait() == Some((false, true)));
    assert!(p.doc().board.tracks.is_empty());
    p.app.run(Command::Route);
    p.waits_until("it is routed", |p| title(p).is_some_and(|t| t == "Get your files"));
    assert_eq!(p.asks_for_files(), [""; 0]);
    // Work in the background can still write there.
    drop(p);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn a_beginner_can_light_an_led() {
    let places = [(165.0, 104.0), (149.0, 90.0), (130.0, 104.0)];
    plays("light", &places, &["D1.1 J1.2", "D1.2 R1.1", "J1.1 R1.2"]);
}

#[test]
fn a_beginner_can_make_a_lamp_blink() {
    let parts = [(148.5, 104.0), (122.0, 104.0), (172.0, 104.0)];
    let timing = [(132.0, 95.0), (134.0, 107.0), (134.0, 118.0)];
    let others = [(165.0, 95.0), (162.0, 115.0)];
    let nets = [
        "C1.1 R2.2 U1.2 U1.6",
        "C1.2 C2.2 D1.1 J1.2 U1.1",
        "C2.1 J1.1 R1.2 U1.4 U1.8",
        "D1.2 R3.2",
        "R1.1 R2.1 U1.7",
        "R3.1 U1.3",
    ];
    plays("blinker", &[&parts[..], &timing, &others].concat(), &nets);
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
    // New, open, a folder, back, about, tools one may know, colours, preferences, and the courses.
    assert_eq!(stops, 5 + Origin::ALL.len() + 2 + ecad_guide::courses().len());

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
    // Work in the background can still write there.
    drop(p);
    let _ = std::fs::remove_dir_all(&home);
}
