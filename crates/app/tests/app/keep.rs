//! A person says where parts have to be, and how tall they may be.

use crate::person::Person;
use crate::update::{gives_footprints, library};
use ecad_app::app::Command;
use ecad_app::document::{Document, Target};
use ecad_app::input::{Event, Key, Mods};
use ecad_geom::Pt;
use std::path::PathBuf;

const FIELD: &str = "Placement";

/// The test's schematic with its board, all made by the app.
fn finished(name: &str) -> (Person, PathBuf) {
    let (mut p, dir) = Person::with_schematic(name);
    library(&dir);
    gives_footprints(&mut p);
    p.app.run(Command::Whole);
    p.waits_until("it is made", |p| !p.doc().is_schematic() && !p.app.is_making_whole());
    p.wait(0.1);
    (p, dir)
}

fn picks(p: &mut Person, name: &str) {
    let i = p.doc().board.footprints.iter().position(|f| f.reference() == name).unwrap();
    p.app.select(vec![Target::Part(i as u32)]);
}

/// What the board says about the place of a part.
fn said(p: &Person, name: &str) -> Option<String> {
    let all = &p.doc().board.footprints;
    all.iter().find(|f| f.reference() == name)?.field(FIELD).map(str::to_owned)
}

/// The same for the schematic.
fn noted(p: &mut Person, name: &str) -> Option<String> {
    p.app.run(Command::Switch);
    let pages = p.doc().pages.as_ref().unwrap();
    let part = pages.design.parts.iter().find(|p| p.reference == name).unwrap();
    let text = pages.design.symbol(part).field(FIELD).map(str::to_owned);
    p.app.run(Command::Switch);
    text
}

fn place(p: &Person, name: &str) -> (Pt, f64) {
    let all = &p.doc().board.footprints;
    let t = all.iter().find(|f| f.reference() == name).unwrap().transform;
    (t.translate, t.rotate.normalized().0)
}

#[test]
fn a_part_is_kept_where_it_is_in_both_halves() {
    let (mut p, dir) = finished("keep");
    let before = place(&p, "R1");
    picks(&mut p, "R1");
    p.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
    p.presses(Key::Letter('k'));
    p.does(Event::Mods(Mods::default()));
    let kept = said(&p, "R1").unwrap();
    assert!(kept.starts_with("at "), "{kept}");
    assert_eq!(noted(&mut p, "R1"), Some(kept.clone()));
    p.wait(1.0);

    // One undo takes it back in both, and one redo makes it again.
    p.command('z');
    assert_eq!((said(&p, "R1"), noted(&mut p, "R1")), (None, None));
    p.command('y');
    assert_eq!((said(&p, "R1"), noted(&mut p, "R1")), (Some(kept.clone()), Some(kept.clone())));

    // All parts are placed anew around it, once another layout is picked for the finished board.
    p.app.select(Vec::new());
    let steps = p.doc().board.doc.write(Default::default());
    p.app.run(Command::Arrange);
    p.waits_until("the layouts are known", |p| p.app.layouts_wait() == Some((true, true)));
    assert_eq!(p.doc().board.doc.write(Default::default()), steps);
    p.app.choose_layout(0);
    assert_ne!(p.doc().board.doc.write(Default::default()), steps);
    assert_eq!(place(&p, "R1"), before);
    p.command('z');

    // Turned by hand, it is wanted like that. That is one step as well.
    picks(&mut p, "R1");
    p.app.run(Command::Turn);
    p.wait(0.01);
    let turned = said(&p, "R1").unwrap();
    assert!(turned != kept && turned.contains("turned"), "{turned}");
    assert_eq!(noted(&mut p, "R1"), Some(turned));
    p.command('z');
    assert_eq!(place(&p, "R1"), before);
    assert_eq!((said(&p, "R1"), noted(&mut p, "R1")), (Some(kept.clone()), Some(kept)));

    // Pressed again, it may go.
    p.app.run(Command::Keep);
    assert_eq!((said(&p, "R1"), noted(&mut p, "R1")), (None, None));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_place_is_chosen_or_typed() {
    let (mut p, dir) = finished("wish");
    picks(&mut p, "R1");
    assert!(!p.app.set_place("somewhere"));
    assert_eq!(said(&p, "R1"), None);
    // It goes there at once.
    let before = place(&p, "R1");
    assert!(p.app.set_place("at 2 2 turned 90"));
    p.waits_until("it is there", |p| place(p, "R1") != before);
    assert_eq!(place(&p, "R1").1, 90.0);
    let edge = ecad_shape::closed::board_area(&p.doc().board, 5_000).area.bounds();
    assert_eq!(place(&p, "R1").0, edge.min + ecad_geom::pt(2_000_000, 2_000_000));

    // On the schematic, for the next board.
    p.app.run(Command::Switch);
    p.wait(1.0);
    p.clicks(76.2, 50.8);
    assert_eq!(p.has(), ["Part  R2"]);
    assert!(p.app.set_place("left edge"));
    assert!(p.app.set_place("on the back"));
    let part = &p.doc().facts(p.doc().selection[0], Default::default());
    assert!(part.rows.contains(&("Place", "left edge, on the back".to_owned())), "{:?}", part.rows);
    assert!(part.fields.iter().all(|f| f.0 != FIELD));
    std::fs::remove_dir_all(dir).unwrap();
}

const TALL: &str = r#"(kicad_pcb (version 20260206) (generator "x") (general (thickness 1.6))
    (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
    (gr_rect (start 0 0) (end 40 30) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
    (footprint "R:R" (layer "F.Cu") (at 10 10) (property "Reference" "R1" (at 0 0) (layer "F.SilkS"))
        (property "Height" "8" (at 0 0) (layer "F.Fab") (hide yes))
        (property "Placement" "at 20 10" (at 0 0) (layer "F.Fab") (hide yes))
        (pad "1" smd rect (at -1 0) (size 1 1) (layers "F.Cu") (net "A"))))"#;

#[test]
fn what_is_not_as_wanted_is_in_the_list() {
    let dir = std::env::temp_dir().join(format!("ecad-unmet-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("tall.kicad_pcb");
    std::fs::write(&file, TALL).unwrap();
    let mut p = Person::at(Document::open(&file).unwrap());
    let found = |p: &mut Person, wanted: &[&str]| {
        p.waits_until(&format!("{wanted:?}"), |p| {
            let all = p.app.checks.found().unwrap_or_default();
            let own = all.iter().map(|f| f.kind.title()).filter(|t| t.starts_with("Part "));
            own.collect::<Vec<_>>() == wanted
        });
    };
    found(&mut p, &["Part is not where it is wanted"]);

    // Two lines below the size of the board.
    p.presses(Key::Letter('o'));
    p.app.choose_shape(ecad_outline::Kind::Rectangle);
    for _ in 0..3 {
        p.presses(Key::Tab);
    }
    p.types("low");
    p.presses(Key::Enter);
    assert!(p.app.notice.as_ref().unwrap().text.contains("is not a height"));
    p.command('a');
    p.types("5");
    p.presses(Key::Enter);
    let text = std::fs::read_to_string(dir.join("tall.kicad_pro")).unwrap();
    assert!(text.contains(r#""MAX_HEIGHT_FRONT": "5""#), "{text}");
    found(&mut p, &["Part is not where it is wanted", "Part is too tall"]);

    // One finding goes when the part may stay, the other when it may be tall.
    p.presses(Key::Escape);
    picks(&mut p, "R1");
    assert!(p.app.set_place("here"));
    found(&mut p, &["Part is too tall"]);
    std::fs::remove_dir_all(dir).unwrap();
}
