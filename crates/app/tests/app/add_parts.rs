//! Part files that are dropped on the window.

use crate::person::Person;
use ecad_app::input::{Event, Key};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn symbol(name: &str) -> String {
    let font = "(effects (font (size 1.27 1.27)))";
    format!(
        "(kicad_symbol_lib (version 20231120) (generator \"site\") (symbol \"{name}\" (in_bom yes) (on_board yes)
          (property \"Reference\" \"U\" (at 0 2.54 0) {font}) (property \"Value\" \"{name}\" (at 0 -2.54 0) {font})
          (property \"Footprint\" \"Two\" (at 0 0 0) {font})
          (symbol \"{name}_1_1\"
            (pin input line (at -5.08 0 0) (length 2.54) (name \"A\" {font}) (number \"1\" {font}))
            (pin input line (at 5.08 0 180) (length 2.54) (name \"B\" {font}) (number \"2\" {font})))))"
    )
}

const FOOTPRINT: &str = r#"(footprint "Two" (version 20240108) (generator "site") (layer "F.Cu")
  (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu")) (pad "2" smd rect (at 2 0) (size 1 1) (layers "F.Cu")))"#;

/// Drops them in one go, and waits until they are in the library.
fn drops(p: &mut Person, files: &[PathBuf]) {
    p.now += 0.01;
    p.app.update(files.iter().cloned().map(Event::File), p.now);
    while p.app.is_adding_parts() {
        std::thread::sleep(Duration::from_millis(2));
        p.wait(0.01);
    }
}

fn file(dir: &Path, name: &str, text: &str) -> PathBuf {
    std::fs::write(dir.join(name), text).unwrap();
    dir.join(name)
}

fn notice(p: &Person) -> &str {
    p.app.notice.as_ref().map_or("", |n| &n.text)
}

#[test]
fn a_dropped_part_hangs_on_the_pointer() {
    let (mut p, dir) = Person::with_schematic("drop-part");
    p.app.own_parts = Some(dir.join("own"));
    let before = p.doc().pages.as_ref().unwrap().design.parts.len();
    p.points(100.0, 100.0);
    // Two files that belong together.
    let files =
        [file(&dir, "Gauge.kicad_sym", &symbol("Gauge")), file(&dir, "Two.kicad_mod", FOOTPRINT)];
    drops(&mut p, &files);
    assert_eq!(notice(&p), "Gauge is in your library");
    p.clicks(101.6, 101.6);
    let design = &p.doc().pages.as_ref().unwrap().design;
    assert_eq!(design.parts.len(), before + 1);
    assert!(design.parts.iter().any(|p| p.value == "Gauge"));
    let page = design.pages[0].1.doc.write(Default::default());
    assert!(page.contains("\"My_Parts:Two\""), "it knows its footprint");
    p.presses(Key::Escape);

    drops(&mut p, &files);
    assert_eq!(notice(&p), "Gauge was in your library already");
}

#[test]
fn several_parts_are_listed_with_what_to_know() {
    let (mut p, dir) = Person::with_schematic("drop-parts");
    p.app.own_parts = Some(dir.join("own"));
    let bare = FOOTPRINT.replace("(pad \"2\"", "(pad \"3\"");
    let files = [
        file(&dir, "a.kicad_sym", &symbol("Dial")),
        file(&dir, "b.kicad_sym", &symbol("Gauge")),
        file(&dir, "Two.kicad_mod", &bare),
        file(&dir, "old.olb", "?"),
    ];
    drops(&mut p, &files);
    let (names, notes) = p.app.added_parts().unwrap();
    assert_eq!(names, ["My_Parts:Dial", "My_Parts:Gauge"]);
    assert_eq!(notes.len(), 3, "{notes:?}");
    assert!(notes[2].starts_with("Gauge: these pins have no pad"), "{notes:?}");
    p.presses(Key::Escape);
    assert!(p.app.added_parts().is_none());
}

#[test]
fn a_file_without_a_part_says_why() {
    let (mut p, dir) = Person::with_schematic("drop-nothing");
    p.app.own_parts = Some(dir.join("own"));
    drops(&mut p, &[file(&dir, "x.step", "ISO-10303-21;")]);
    assert!(notice(&p).starts_with("No part was added. Only a 3D model"), "{}", notice(&p));
    drops(&mut p, &[file(&dir, "x.zip", "no zip")]);
    assert!(notice(&p).starts_with("No part was added."), "{}", notice(&p));
}

#[test]
fn nothing_hangs_on_the_pointer_where_one_only_looks() {
    let (mut p, dir) = Person::with_schematic("drop-looking");
    p.app.own_parts = Some(dir.join("own"));
    p.app.run(ecad_app::app::Command::Look);
    let before = p.doc().pages.as_ref().unwrap().design.parts.len();
    drops(&mut p, &[file(&dir, "Gauge.kicad_sym", &symbol("Gauge"))]);
    assert_eq!(notice(&p), "Gauge is in your library");
    p.clicks(101.6, 101.6);
    assert_eq!(p.doc().pages.as_ref().unwrap().design.parts.len(), before);
}
