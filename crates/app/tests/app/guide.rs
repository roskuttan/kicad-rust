//! The guide: what is still open, what comes next, and lessons.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::input::Key;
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
