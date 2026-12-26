//! Taking what the schematic says over to the board.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::document::{Document, Target};
use ecad_app::facts::Unit;
use ecad_app::input::{Event, Key, Mods};
use ecad_app::settings::Setting;
use ecad_outline::{Kind, find};
use std::path::Path;

const SMALL: &str = r#"(footprint "Small" (version 20240108) (generator "test") (layer "F.Cu")
  (property "Reference" "REF**" (at 0 -2 0) (layer "F.SilkS") (effects (font (size 1 1))))
  (property "Value" "Small" (at 0 2 0) (layer "F.Fab") (effects (font (size 1 1))))
  (pad "1" smd rect (at -1 0) (size 1 1) (layers "F.Cu" "F.Mask" "F.Paste"))
  (pad "2" smd rect (at 1 0) (size 1 1) (layers "F.Cu" "F.Mask" "F.Paste")))"#;

pub fn library(dir: &Path) {
    let folder = dir.join("Parts.pretty");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("Small.kicad_mod"), SMALL).unwrap();
    let table = r#"(fp_lib_table (version 7)
  (lib (name "Parts")(type "KiCad")(uri "${KIPRJMOD}/Parts.pretty")(options "")(descr "")))"#;
    std::fs::write(dir.join("fp-lib-table"), table).unwrap();
}

#[test]
fn a_board_is_made_from_a_schematic_and_follows_it() {
    let (mut p, dir) = Person::with_schematic("update");
    library(&dir);
    for (x, y) in [(50.8, 50.8), (76.2, 50.8)] {
        p.clicks(x, y);
        let doc = p.app.doc.as_mut().unwrap();
        let (all, footprint) = (doc.selection.clone(), Setting::Field("Footprint".into()));
        doc.set(&all, &footprint, "Parts:Small", Unit::default()).unwrap();
    }
    // Nothing is made if one thinks better of it.
    p.presses(Key::F8);
    assert!(p.app.review.is_some());
    p.presses(Key::Escape);
    assert!(p.app.review.is_none() && p.app.other.is_none());

    p.presses(Key::F8);
    let report = &p.app.review.as_ref().unwrap().report;
    assert_eq!(
        report.notes.iter().map(|n| n.to_string()).collect::<Vec<_>>(),
        ["R3 has no footprint"]
    );
    p.presses(Key::Enter);
    assert!(!p.doc().is_schematic());
    assert_eq!(p.has(), ["Part on the front  R1", "Part on the front  R2"]);
    let board = &p.doc().board;
    let nets: Vec<_> = board.footprints[0].pads.iter().map(|p| p.net).collect();
    assert_eq!(board.nets[nets[1].0 as usize], "/IN");

    // One step takes it back, and the file is only there once it is saved.
    p.command('z');
    assert_eq!(p.doc().board.footprints.len(), 0);
    p.command('y');
    assert!(!dir.join("test.kicad_pcb").exists());
    p.command('s');
    assert!(std::fs::read_to_string(dir.join("test.kicad_pcb")).unwrap().contains("Parts:Small"));

    // The files for the board house would be made without the third part.
    p.waits_for_the_path();
    let left = "1 part of the schematic is not on the board";
    assert!(p.asks_for_files().iter().any(|d| d == left));
    p.presses(Key::Escape);

    // A new value goes over as well.
    p.presses(Key::Tab);
    assert!(p.doc().is_schematic());
    p.presses(Key::Escape);
    p.clicks(50.8, 50.8);
    p.presses(Key::Letter('v'));
    p.types("47k");
    p.presses(Key::Enter);
    // R3 still has no footprint, so there is something to look at.
    p.app.run(Command::Update);
    assert_eq!(p.app.review.as_ref().unwrap().report.changes.len(), 1);
    p.presses(Key::Enter);
    let value = |p: &Person| {
        let all = &p.doc().board.footprints;
        all.iter().find(|f| f.reference() == "R1").unwrap().value().to_owned()
    };
    assert_eq!(value(&p), "47k");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_whole_board_is_made_in_one_go() {
    let (mut p, dir) = Person::with_schematic("whole");
    library(&dir);
    let schematic = &p.doc().path;
    let rules = r#"{"net_settings": {"classes": [{"name": "Default", "track_width": 0.7}]}}"#;
    std::fs::write(schematic.with_extension("kicad_pro"), rules).unwrap();
    for (x, y) in [(50.8, 50.8), (76.2, 50.8)] {
        p.clicks(x, y);
        let doc = p.app.doc.as_mut().unwrap();
        let (all, footprint) = (doc.selection.clone(), Setting::Field("Footprint".into()));
        doc.set(&all, &footprint, "Parts:Small", Unit::default()).unwrap();
    }
    p.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
    p.presses(Key::F8);
    p.does(Event::Mods(Mods::default()));
    // The last part gets the footprint that the others of its kind have. So nothing is asked.
    p.waits_until("it is made", |p| !p.doc().is_schematic() && !p.app.is_making_whole());
    assert!(!p.doc().is_schematic() && !p.doc().board.shapes.is_empty());
    // As the project says, though the board was only just made.
    assert!(p.doc().board.tracks.iter().all(|t| t.width == 700_000));
    let places: Vec<_> = p.doc().board.footprints.iter().map(|f| f.transform.translate).collect();
    assert!(places.len() == 3 && places[0] != places[1], "{places:?}");
    // One undo takes all of it back, and one more click makes it again.
    p.command('z');
    assert!(p.doc().board.footprints.is_empty() && p.doc().board.shapes.is_empty());
    p.command('y');
    assert_eq!(p.doc().board.footprints.len(), 3);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_whole_board_asks_for_footprints_that_nobody_can_guess() {
    let (mut p, dir) = Person::with_schematic("whole-asks");
    library(&dir);
    p.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
    p.presses(Key::F8);
    p.does(Event::Mods(Mods::default()));
    p.waits_until("a footprint is asked for", |p| p.app.is_choosing_part());
    // One choice is enough for all of a kind.
    p.presses(Key::Enter);
    p.waits_until("it is made", |p| !p.doc().is_schematic() && !p.app.is_making_whole());
    assert_eq!(p.doc().board.footprints.len(), 3);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_footprint_is_changed_on_the_board_and_the_schematic_follows() {
    let (mut p, dir) = Person::with_schematic("exchange");
    library(&dir);
    let wide = SMALL.replace("Small", "Wide").replace(r#"(pad "2""#, r#"(pad "3""#);
    std::fs::write(dir.join("Parts.pretty/Wide.kicad_mod"), wide).unwrap();
    for (x, y) in [(50.8, 50.8), (76.2, 50.8)] {
        p.clicks(x, y);
        let doc = p.app.doc.as_mut().unwrap();
        let (all, footprint) = (doc.selection.clone(), Setting::Field("Footprint".into()));
        doc.set(&all, &footprint, "Parts:Small", Unit::default()).unwrap();
    }
    p.presses(Key::F8);
    p.presses(Key::Enter);
    p.waits_until("the board is there", |p| !p.doc().is_schematic());
    p.wait(0.1);
    let f = &p.doc().board.footprints[0];
    let (name, at) = (f.reference().to_owned(), f.transform.translate);
    p.app.doc.as_mut().unwrap().selection = vec![Target::Part(0)];

    p.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
    p.presses(Key::Letter('p'));
    p.does(Event::Mods(Mods::default()));
    p.waits_until("the libraries are read", |p| !p.app.is_reading_libraries());
    p.types("wide");
    p.wait(0.05);
    assert_eq!(p.app.offered_parts()[0], "Parts:Wide");
    p.presses(Key::Enter);
    let id = |p: &Person| {
        let all = &p.doc().board.footprints;
        let f = all.iter().find(|f| f.reference() == name).unwrap();
        (f.lib_id.clone(), f.transform.translate)
    };
    assert_eq!(id(&p), ("Parts:Wide".to_owned(), at));
    let said = &p.app.notice.as_ref().unwrap().text;
    assert_eq!(*said, format!("Wide has no pad for {name}.2. Ctrl Z takes it back"));

    // The schematic says the same.
    let noted = |p: &mut Person| {
        p.app.run(Command::Switch);
        let page = p.doc().pages.as_ref().unwrap().page();
        let has = page.symbols.iter().filter(|s| s.field("Footprint") == Some("Parts:Wide"));
        let count = has.count();
        p.app.run(Command::Switch);
        count
    };
    assert_eq!(noted(&mut p), 1);
    p.command('z');
    assert_eq!(id(&p).0, "Parts:Small");
    std::fs::remove_dir_all(dir).unwrap();
}

/// Gives all parts of the test's schematic a footprint.
pub fn gives_footprints(p: &mut Person) {
    for (sheet, x, y) in [("Root", 50.8, 50.8), ("Root", 76.2, 50.8), ("Power", 50.8, 101.6)] {
        if p.sheet() != sheet {
            p.app.run(Command::NextSheet);
            p.wait(1.0);
        }
        p.clicks(x, y);
        let doc = p.app.doc.as_mut().unwrap();
        let (all, footprint) = (doc.selection.clone(), Setting::Field("Footprint".into()));
        doc.set(&all, &footprint, "Parts:Small", Unit::default()).unwrap();
    }
    p.app.run(Command::PreviousSheet);
    p.wait(1.0);
}

#[test]
fn an_update_asks_only_if_something_would_get_lost() {
    let (mut p, dir) = Person::with_schematic("no-question");
    library(&dir);
    gives_footprints(&mut p);
    p.presses(Key::F8);
    assert!(p.app.review.is_none() && p.sees_board());
    assert_eq!(p.doc().board.footprints.len(), 3);

    // A new value comes over at once, and one undo takes it back.
    p.presses(Key::Tab);
    p.presses(Key::Escape);
    p.clicks(50.8, 50.8);
    p.presses(Key::Letter('v'));
    p.types("47k");
    p.presses(Key::Enter);
    p.presses(Key::F8);
    let has = |p: &Person| p.doc().board.footprints.iter().any(|f| f.value() == "47k");
    assert!(p.app.review.is_none() && p.sees_board() && has(&p));
    let words = &p.app.notice.as_ref().unwrap().text;
    assert!(words.contains("R1") && words.contains("Ctrl Z"), "{words}");
    p.command('z');
    assert!(!has(&p));
    p.command('y');

    // Another footprint takes the place of one that is there.
    p.presses(Key::Tab);
    let from = dir.join("Parts.pretty");
    std::fs::write(from.join("Other.kicad_mod"), SMALL.replace("Small", "Other")).unwrap();
    p.clicks(50.8, 50.8);
    let doc = p.app.doc.as_mut().unwrap();
    let (all, footprint) = (doc.selection.clone(), Setting::Field("Footprint".into()));
    doc.set(&all, &footprint, "Parts:Other", Unit::default()).unwrap();
    p.presses(Key::F8);
    assert!(p.app.review.is_some());
    std::fs::remove_dir_all(dir).unwrap();
}

fn copper(p: &Person) -> usize {
    p.doc().board.layers.iter().filter(|l| l.layer.is_copper()).count()
}

/// A schematic whose signal has this name, and whose parts have footprints.
fn with_signal(folder: &str, name: &str) -> (Person, std::path::PathBuf) {
    let (_, dir) = Person::with_schematic(folder);
    library(&dir);
    for file in ["test.kicad_sch", "power.kicad_sch"] {
        let text = std::fs::read_to_string(dir.join(file)).unwrap();
        let footprint = r#"(property "Footprint" "Parts:Small" (at 0 0 0)) (property "MPN""#;
        let text = text.replace(r#"(label "IN""#, &format!(r#"(label "{name}""#));
        std::fs::write(dir.join(file), text.replace(r#"(property "MPN""#, footprint)).unwrap();
    }
    (Person::at(Document::open(&dir.join("test.kicad_sch")).unwrap()), dir)
}

#[test]
fn a_new_board_gets_the_layers_that_its_signals_need() {
    let (mut p, dir) = with_signal("layers", "RGMII_TXC");
    p.presses(Key::F8);
    p.waits_until("the layers are chosen", |p| p.app.layers_offered().is_some());
    assert_eq!(p.app.layers_offered().unwrap().1, 4);
    assert_eq!(copper(&p), 4);
    assert_eq!(p.has().len(), 3, "the new parts are still selected");
    // It came with the parts, and goes with them.
    p.command('z');
    assert_eq!((copper(&p), p.doc().board.footprints.len()), (2, 0));
    p.command('y');
    assert_eq!((copper(&p), p.doc().board.footprints.len()), (4, 3));

    // Whoever wants fewer gets them, and they stay.
    p.app.take_layers(2);
    assert_eq!(copper(&p), 2);
    p.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
    p.presses(Key::F8);
    p.does(Event::Mods(Mods::default()));
    p.waits_until("it is made", |p| !p.app.is_making_whole());
    assert!(!p.doc().board.shapes.is_empty());
    assert_eq!(copper(&p), 2);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_finished_board_is_made_again_in_another_shape() {
    let (mut p, dir) = with_signal("shape", "IN");
    p.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
    p.presses(Key::F8);
    p.does(Event::Mods(Mods::default()));
    let is_done = |p: &Person| !p.doc().is_schematic() && !p.app.is_making_whole();
    p.waits_until("it is made", is_done);
    let form = |p: &Person| find(&p.doc().board).unwrap().form.unwrap().to_string();
    let first = form(&p);
    p.presses(Key::Letter('o'));
    p.app.choose_shape(Kind::Circle);
    p.presses(Key::Tab);
    p.types("30");
    p.presses(Key::Enter);
    p.presses(Key::Enter);
    p.waits_until("it is made again", is_done);
    let board = &p.doc().board;
    assert_eq!((form(&p).as_str(), board.footprints.len()), ("circle 30", 3));
    assert!(!board.tracks.is_empty());
    let c = find(board).unwrap().center();
    let is_on =
        |f: &ecad_board::Footprint| f.pads.iter().all(|p| p.position.distance(c) < 14_500_000.0);
    assert!(board.footprints.iter().all(is_on));
    p.command('z');
    p.wait(0.1);
    assert_eq!((form(&p), p.doc().board.footprints.len()), (first, 3));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_shape_can_be_drawn_before_the_board_is_made() {
    let (mut p, dir) = with_signal("shape-first", "IN");
    p.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
    p.presses(Key::F8);
    p.does(Event::Mods(Mods::default()));
    let is_done = |p: &Person| !p.doc().is_schematic() && !p.app.is_making_whole();
    p.waits_until("it is made", is_done);
    // Back to a board with nothing on it.
    p.command('z');
    assert!(p.doc().board.footprints.is_empty() && p.doc().board.shapes.is_empty());
    p.presses(Key::Letter('o'));
    p.app.choose_shape(Kind::Ring);
    p.presses(Key::Enter);
    let ring = find(&p.doc().board).unwrap().form.unwrap();
    assert_eq!(ring.kind(), Kind::Ring);
    p.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
    p.presses(Key::F8);
    p.does(Event::Mods(Mods::default()));
    p.waits_until("it is made", |p| is_done(p) && !p.doc().board.tracks.is_empty());
    assert_eq!(find(&p.doc().board).unwrap().form, Some(ring));
    assert_eq!(p.doc().board.footprints.len(), 3);
    assert!(p.app.layers_offered().is_some(), "the layers are still for us to choose");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_finished_board_is_made_again_with_other_layers() {
    let (mut p, dir) = with_signal("again", "IN");
    p.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
    p.presses(Key::F8);
    p.does(Event::Mods(Mods::default()));
    let is_done = |p: &Person| p.app.layers_offered().is_some() && !p.app.is_making_whole();
    p.waits_until("it is made", is_done);
    assert_eq!((copper(&p), p.app.layers_offered().unwrap().1), (2, 2));
    p.app.take_layers(4);
    p.waits_until("it is made again", is_done);
    assert_eq!((copper(&p), p.doc().board.footprints.len()), (4, 3));
    assert!(!p.doc().board.tracks.is_empty());
    // One undo brings the first one back, and it can still be made another way.
    p.command('z');
    p.wait(0.1);
    assert_eq!((copper(&p), p.doc().board.footprints.len()), (2, 3));
    assert!(p.app.layers_offered().is_some());
    // Once somebody works on it, it is theirs.
    let place = p.doc().board.footprints[0].transform.translate;
    p.clicks(place.x as f64 * 1e-6, place.y as f64 * 1e-6);
    p.presses(Key::Letter('r'));
    p.wait(1.0);
    assert!(p.app.layers_offered().is_none());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_smaller_board_takes_its_rules_and_packages_along() {
    let (mut p, dir) = Person::with_schematic("compare");
    library(&dir);
    // The same capacitor in two packages.
    for (name, k) in [("C_1206_3216Metric", 6.0), ("C_0402_1005Metric", 1.5)] {
        let of = |v: f64| format!("{}", v * k);
        let text = SMALL
            .replace("\"Small\" (version", &format!("\"{name}\" (version"))
            .replace("at -1 0", &format!("at {} 0", of(-1.0)))
            .replace("at 1 0", &format!("at {} 0", of(1.0)))
            .replace("size 1 1) (layers", &format!("size {0} {0}) (layers", of(1.0)));
        std::fs::write(dir.join(format!("Parts.pretty/{name}.kicad_mod")), text).unwrap();
    }
    for x in [50.8, 76.2] {
        p.clicks(x, 50.8);
        let doc = p.app.doc.as_mut().unwrap();
        let all = doc.selection.clone();
        let footprint = Setting::Field("Footprint".into());
        doc.set(&all, &footprint, "Parts:C_1206_3216Metric", Unit::default()).unwrap();
        doc.set(&all, &Setting::Value, "100n", Unit::default()).unwrap();
    }
    // There is nothing to compare yet.
    p.app.run(Command::Compare);
    assert!(!p.app.is_comparing());
    p.app.run(Command::Whole);
    p.waits_until("it is made", |p| !p.doc().is_schematic() && !p.app.is_making_whole());
    let size = |p: &Person| find(&p.doc().board).unwrap().bounds.size();
    let packages = |p: &Person| {
        let pages = p.app.other.as_ref().unwrap().doc.pages.as_ref().unwrap();
        let all = pages.design.components(&pages.nets, ecad_schematic::Audience::Board);
        all.iter().filter(|c| c.footprint.contains("0402")).count()
    };
    // The edge says how large the board is, and where the smaller ones are.
    let edge = find(&p.doc().board).unwrap().bounds;
    let at = |v: i32| f64::from(v) / 1e6;
    p.wait(1.0);
    p.points(at(edge.min.x), at(edge.min.y) + 3.0);
    p.presses(Key::Letter('?'));
    let says = p.app.asked().unwrap().says.join(" ");
    let (w, h) = (at(edge.max.x - edge.min.x), at(edge.max.y - edge.min.y));
    assert!(says.contains(&format!("{w} × {h} mm, {:.1} cm² in all", w * h / 100.0)), "{says}");
    p.presses(Key::Escape);
    let first = size(&p);
    p.does(Event::Mods(Mods { alt: true, ..Mods::default() }));
    p.presses(Key::F8);
    p.does(Event::Mods(Mods::default()));
    assert!(p.app.is_comparing() && p.app.is_making_boards());
    p.waits_until("the others are made", |p| !p.app.is_making_boards());
    let all = p.app.boards_compared();
    let area = |s: &[f64; 2]| s[0] * s[1];
    assert!(all.len() > 1 && all.is_sorted_by(|a, b| area(a) >= area(b)), "{all:?}");
    // They fit any window.
    let mut wrong = Vec::new();
    crate::tiny::squeeze(&mut p, "boards side by side", &mut wrong);
    assert!(wrong.is_empty() && p.app.is_comparing(), "{wrong:?}");
    // The smallest one is picked already.
    p.presses(Key::Enter);
    assert!(!p.app.is_comparing());
    let small = size(&p);
    assert!(small.0 * small.1 < first.0 * first.1);
    let last = all.last().unwrap();
    assert!((small.0 as f64 / 1e6 - last[0]).abs() < 0.01);
    assert_eq!(packages(&p), 2, "the schematic goes along");
    assert_eq!(p.doc().path, dir.join("test.kicad_pcb"));
    // One undo takes all of it back, and one more click makes it again.
    p.command('z');
    assert_eq!((size(&p), packages(&p)), (first, 0));
    p.command('y');
    assert_eq!((size(&p), packages(&p)), (small, 2));
    // The others are still there. The first one is the largest.
    p.app.run(Command::Compare);
    assert_eq!(p.app.boards_compared(), all);
    (0..all.len()).for_each(|_| p.presses(Key::Left));
    p.presses(Key::Enter);
    assert_eq!((size(&p), packages(&p)), (first, 0));
    // Another change, and they are for something that is no more.
    p.app.run(Command::Compare);
    p.presses(Key::Escape);
    assert!(!p.app.is_comparing());
    p.app.select(vec![Target::Part(0)]);
    p.app.run(Command::Turn);
    p.wait(0.1);
    assert!(p.app.boards_compared().is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}
