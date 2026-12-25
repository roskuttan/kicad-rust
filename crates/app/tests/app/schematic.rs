//! On a schematic.

use crate::person::Person;
use ecad_app::document::{Document, Goal, Target};
use ecad_app::input::{Event, Key, Mods};
use ecad_schematic::Page;
use std::path::PathBuf;

const LIBRARY: &str = r#"
  (lib_symbols
    (symbol "R" (pin_numbers hide) (pin_names (offset 0) hide) (in_bom yes) (on_board yes)
      (property "Reference" "R" (at 0 0 0)) (property "Value" "R" (at 0 0 0))
      (symbol "R_0_1" (rectangle (start -2.54 1.27) (end 2.54 -1.27) (stroke (width 0.2)) (fill (type none))))
      (symbol "R_1_1"
        (pin passive line (at -5.08 0 0) (length 2.54) (name "~") (number "1"))
        (pin passive line (at 5.08 0 180) (length 2.54) (name "~") (number "2")))))"#;

fn resistor(reference: &str, uuid: &str, path: &str, x: f64, y: f64) -> String {
    format!(
        r#"
  (symbol (lib_id "R") (at {x} {y} 0) (unit 1) (in_bom yes) (on_board yes) (uuid "{uuid}")
    (property "Reference" "{reference}" (at {x} {} 0) (effects (font (size 1.27 1.27))))
    (property "Value" "10k" (at {x} {} 0) (effects (font (size 1.27 1.27))))
    (property "MPN" "RC0402" (at {x} {y} 0) (effects (font (size 1.27 1.27)) (hide yes)))
    (instances (project "test" (path "{path}" (reference "{reference}") (unit 1)))))"#,
        y - 5.08,
        y + 5.08,
    )
}

/// Two parts and a wire on the top sheet, which leads to a third part on the sheet below.
fn files() -> [(&'static str, String); 2] {
    let head = r#"(kicad_sch (version 20231120) (generator "test")"#;
    let size = "(effects (font (size 1.27 1.27))";
    let top = format!(
        r#"{head} (uuid "top") (paper "A4"){LIBRARY}
  (wire (pts (xy 55.88 50.8) (xy 71.12 50.8)) (stroke (width 0)) (uuid "w1"))
  (wire (pts (xy 81.28 50.8) (xy 101.6 50.8)) (stroke (width 0)) (uuid "w2"))
  (label "IN" (at 60.96 50.8 0) {size} (justify left bottom)) (uuid "l1"))
  {}{}
  (sheet (at 101.6 40.64) (size 25.4 25.4) (stroke (width 0.1)) (fill (color 0 0 0 0)) (uuid "s1")
    (property "Sheetname" "Power" (at 101.6 40 0) {size} (justify left bottom)))
    (property "Sheetfile" "power.kicad_sch" (at 101.6 67 0) {size} (justify left top)))
    (pin "OUT" input (at 101.6 50.8 180) {size} (justify left)) (uuid "p1"))
    (instances (project "test" (path "/top" (page "2")))))
  (sheet_instances (path "/" (page "1"))))"#,
        resistor("R1", "r1", "/top", 50.8, 50.8),
        resistor("R2", "r2", "/top", 76.2, 50.8),
    );
    let below = format!(
        r#"{head} (uuid "below") (paper "A4"){LIBRARY}
  (hierarchical_label "OUT" (shape input) (at 45.72 101.6 180) {size} (justify right)) (uuid "h1"))
  {})"#,
        resistor("R3", "r3", "/top/s1", 50.8, 101.6),
    );
    [("test.kicad_sch", top), ("power.kicad_sch", below)]
}

impl Person {
    /// Opens the schematic in a folder of its own.
    pub fn with_schematic(name: &str) -> (Person, PathBuf) {
        let dir = std::env::temp_dir().join(format!("ecad-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, text) in files() {
            std::fs::write(dir.join(name), text).unwrap();
        }
        let doc = Document::open(&dir.join("test.kicad_sch")).unwrap();
        assert_eq!(doc.pages.as_ref().unwrap().design.warnings, [""; 0]);
        (Person::at(doc), dir)
    }

    pub fn sheet(&self) -> &str {
        let pages = self.doc().pages.as_ref().unwrap();
        pages.sheet_name(pages.sheet)
    }

    fn double_clicks(&mut self, x: f64, y: f64) {
        self.clicks(x, y);
        self.clicks(x, y);
    }
}

#[test]
fn clicks_take_parts_wires_pins_and_labels() {
    let (mut p, _) = Person::with_schematic("clicks");
    p.clicks(50.8, 50.8);
    assert_eq!(p.has(), ["Part  R1"]);
    p.clicks(200.0, 150.0);
    p.clicks(48.3, 51.9);
    assert_eq!(p.has(), ["Part  R1"]);
    p.clicks(54.6, 50.8);
    assert_eq!(p.has(), ["Pin  R1 2  /IN"]);
    p.clicks(68.0, 50.8);
    assert_eq!(p.has(), ["Wire  /IN"]);
    // Between the letters.
    p.clicks(62.0, 50.1);
    assert_eq!(p.has(), ["Label  IN"]);
    p.clicks(50.8, 45.7);
    assert_eq!(p.has(), ["Reference  R1"]);
    p.clicks(110.0, 60.0);
    assert_eq!(p.has(), ["Sheet  Power"]);
    p.clicks(200.0, 150.0);
    assert!(p.has().is_empty());
}

#[test]
fn a_double_click_opens_a_sheet_or_takes_the_net() {
    let (mut p, _) = Person::with_schematic("double");
    p.double_clicks(110.0, 60.0);
    assert_eq!(p.sheet(), "Power");
    assert!(p.has().is_empty());
    p.does(Event::Mods(Mods { alt: true, ..Mods::default() }));
    p.presses(Key::Up);
    p.does(Event::Mods(Mods::default()));
    assert_eq!((p.sheet(), p.has()), ("Root", vec!["Sheet  Power".to_owned()]));
    p.presses(Key::Enter);
    assert_eq!(p.sheet(), "Power");
    p.presses(Key::PageUp);
    assert_eq!(p.sheet(), "Root");
    p.wait(1.0);
    p.double_clicks(68.0, 50.8);
    assert_eq!(p.has(), ["Net  /IN"]);
}

#[test]
fn a_net_stays_selected_on_every_sheet() {
    let (mut p, _) = Person::with_schematic("nets");
    p.double_clicks(90.0, 50.8);
    let [net @ Target::Net(n)] = p.doc().selection[..] else { panic!("a net is selected") };
    let here = p.doc().net_items(n).len();
    let facts = p.doc().facts(net, Default::default());
    let pins: Vec<&str> = facts.links.iter().map(|l| l.label.as_str()).collect();
    assert_eq!(pins, ["R2  2", "R3  1"]);
    p.presses(Key::PageDown);
    assert_eq!((p.sheet(), p.doc().selection.as_slice()), ("Power", &[net][..]));
    assert_ne!(p.doc().net_items(n).len(), here);

    // A link leads to the pin, wherever it is.
    p.app.go_to(facts.links[0].target);
    assert_eq!((p.sheet(), p.has().len()), ("Root", 1));
    assert!(p.has()[0].starts_with("Pin  R2 2"));
}

#[test]
fn search_finds_parts_on_other_sheets() {
    let (mut p, _) = Person::with_schematic("search");
    p.command('k');
    p.types("r3");
    p.presses(Key::Enter);
    assert_eq!((p.sheet(), p.has()), ("Power", vec!["Part  R3".to_owned()]));
    p.command('k');
    p.types("root");
    p.presses(Key::Enter);
    assert_eq!(p.sheet(), "Root");
}

#[test]
fn each_sheet_keeps_its_view() {
    let (mut p, _) = Person::with_schematic("views");
    p.points(50.8, 50.8);
    p.does(Event::Wheel(6.0));
    p.wait(1.0);
    let scale = p.app.camera.scale();
    p.app.go_to(Goal::Sheet(1));
    assert!(p.app.camera.scale() < scale / 2.0, "the whole page is shown");
    p.app.go_to(Goal::Sheet(0));
    assert_eq!(p.app.camera.scale(), scale);
}

#[test]
fn a_part_shows_its_fields_and_nets() {
    let (p, _) = Person::with_schematic("facts");
    let doc = p.doc();
    let part = doc.pages.as_ref().unwrap().owner(1);
    assert_eq!(part, ecad_app::pages::Owner::Symbol(0));
    let facts = doc.facts(Target::Part(1), Default::default());
    assert_eq!(facts.fields, [("MPN".to_owned(), "RC0402".to_owned())]);
    let pins: Vec<_> = facts.links.iter().map(|l| (l.label.as_str(), l.note.as_str())).collect();
    assert_eq!(pins, [("1", "not connected"), ("2", "/IN")]);
}

impl Person {
    fn page(&self) -> &Page {
        self.doc().pages.as_ref().unwrap().page()
    }

    fn symbol(&self, reference: &str) -> [f64; 2] {
        let pages = self.doc().pages.as_ref().unwrap();
        let part = pages.design.parts.iter().find(|p| p.reference == reference).unwrap();
        let at = pages.design.symbol(part).at;
        [at.x as f64 / 1e6, at.y as f64 / 1e6]
    }

    /// The pins of a net, wherever they are.
    fn net(&self, name: &str) -> Vec<String> {
        let pages = self.doc().pages.as_ref().unwrap();
        let net = pages.nets.all.iter().find(|n| n.name == name).unwrap();
        let mut pins: Vec<String> =
            net.nodes.iter().map(|n| format!("{} {}", n.reference, n.pin)).collect();
        pins.sort();
        pins
    }
}

#[test]
fn a_dragged_part_takes_its_wires_along() {
    let (mut p, _) = Person::with_schematic("drag");
    p.clicks(76.2, 50.8);
    p.drags([76.2, 50.8], [76.6, 61.2]);
    // On the grid.
    assert_eq!(p.symbol("R2"), [76.2, 60.96]);
    assert_eq!(p.has(), ["Part  R2"]);
    assert_eq!(p.net("/IN"), ["R1 2", "R2 1"]);
    assert!(p.page().lines.len() > 2, "the wires have bends");
    assert!(p.page().lines.iter().all(|l| l.from.x == l.to.x || l.from.y == l.to.y));
    p.command('z');
    assert_eq!((p.symbol("R2"), p.page().lines.len()), ([76.2, 50.8], 2));
    assert!(!p.doc().is_unsaved());
}

#[test]
fn wires_stay_when_told_to() {
    let (mut p, _) = Person::with_schematic("leave");
    p.app.run(ecad_app::app::Command::Follow);
    p.clicks(76.2, 50.8);
    p.drags([76.2, 50.8], [76.2, 60.96]);
    assert_eq!((p.symbol("R2"), p.page().lines.len()), ([76.2, 60.96], 2));
    assert_eq!(p.net("/IN"), ["R1 2"]);
}

#[test]
fn what_is_shown_while_moving_is_what_comes_out() {
    let (mut p, _) = Person::with_schematic("shown");
    p.clicks(76.2, 50.8);
    p.points(76.2, 50.8);
    p.presses(Key::Letter('m'));
    p.points(86.36, 71.12);
    p.presses(Key::Letter('r'));
    p.presses(Key::Letter('f'));
    let shown = p.app.on_trial().unwrap().bounds;
    // Nothing has changed until it is put down.
    assert_eq!((p.symbol("R2"), p.doc().is_unsaved()), ([76.2, 50.8], false));
    p.clicks(86.36, 71.12);
    assert_eq!((p.symbol("R2"), p.doc().scene.bounds), ([86.36, 71.12], shown));
    p.command('z');
    assert_eq!(p.symbol("R2"), [76.2, 50.8]);
}

#[test]
fn escape_puts_things_back() {
    let (mut p, _) = Person::with_schematic("escape");
    p.clicks(76.2, 50.8);
    p.presses(Key::Letter('m'));
    p.points(100.0, 90.0);
    p.presses(Key::Escape);
    assert!(p.app.on_trial().is_none());
    assert_eq!((p.symbol("R2"), p.doc().can_undo()), ([76.2, 50.8], false));
}

#[test]
fn a_copy_gets_the_next_free_reference() {
    let (mut p, _) = Person::with_schematic("copy");
    p.clicks(50.8, 50.8);
    p.command('d');
    p.clicks(50.8, 81.28);
    // R3 is on the other sheet.
    assert_eq!(p.has(), ["Part  R4"]);
    assert_eq!((p.symbol("R1"), p.symbol("R4")), ([50.8, 50.8], [50.8, 81.28]));
    // A sheet is used once more, with numbers of its own for the parts in it.
    let sheets = |p: &Person| p.doc().pages.as_ref().unwrap().design.sheets.len();
    let before = sheets(&p);
    p.clicks(110.0, 60.0);
    p.command('d');
    assert_eq!(sheets(&p), before + 1);
    p.command('z');
    assert_eq!(sheets(&p), before);
}

#[test]
fn delete_takes_parts_and_the_wires_of_a_net() {
    let (mut p, _) = Person::with_schematic("delete");
    p.clicks(50.8, 50.8);
    p.presses(Key::Delete);
    assert_eq!((p.page().symbols.len(), p.has().len()), (1, 0));
    p.wait(1.0);
    p.double_clicks(68.0, 50.8);
    p.presses(Key::Delete);
    assert_eq!((p.page().lines.len(), p.page().labels.len()), (1, 1));
    p.command('z');
    p.command('z');
    assert_eq!((p.page().symbols.len(), p.page().lines.len()), (2, 2));
}

#[test]
fn a_field_moves_by_itself() {
    let (mut p, _) = Person::with_schematic("field");
    let at = |p: &Person| p.page().symbols[0].fields[0].at;
    let before = at(&p);
    p.clicks(50.8, 45.72);
    assert_eq!(p.has(), ["Reference  R1"]);
    p.drags([50.8, 45.72], [58.42, 45.72]);
    assert_eq!((at(&p).x - before.x, p.symbol("R1")), (7_620_000, [50.8, 50.8]));
}

#[test]
fn undo_goes_to_the_sheet_and_saving_writes_only_changed_pages() {
    let (mut p, dir) = Person::with_schematic("save");
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
    p.presses(Key::PageDown);
    p.clicks(50.8, 101.6);
    p.presses(Key::Letter('r'));
    p.presses(Key::PageUp);
    p.command('z');
    assert_eq!((p.sheet(), p.doc().is_unsaved()), ("Power", false));
    p.does(Event::Mods(Mods { command: true, shift: true, ..Mods::default() }));
    p.presses(Key::Letter('z'));
    p.does(Event::Mods(Mods::default()));
    assert!(p.doc().is_unsaved());
    p.command('s');
    assert!(!p.doc().is_unsaved());
    let [(top, before), (below, _)] = files();
    assert_eq!(read(top), before);
    assert!(read(below).contains("(at 50.8 101.6 90)"));

    // Another program's work is not overwritten without a question.
    p.presses(Key::Letter('r'));
    std::fs::write(dir.join(below), "(kicad_sch (version 20231120))").unwrap();
    p.command('s');
    assert!(p.app.question.is_some());
    p.presses(Key::Escape);
    assert_eq!(read(below), "(kicad_sch (version 20231120))");
}

#[test]
fn a_move_that_joins_nets_says_so() {
    let (mut p, _) = Person::with_schematic("joins");
    p.clicks(50.8, 50.8);
    p.points(50.8, 50.8);
    p.presses(Key::Letter('m'));
    p.points(50.8, 60.96);
    p.wait(0.1);
    assert_eq!(p.app.move_warning(), None);
    // R1 comes to lie on the wire at the other end of R2.
    p.points(91.44, 50.8);
    p.wait(0.1);
    let warning = p.app.move_warning().unwrap();
    assert!(warning.starts_with("Joins /IN and "), "{warning}");
    p.clicks(91.44, 50.8);
    let said = p.app.notice.as_ref().unwrap().text.clone();
    assert!(said.starts_with("Joined /IN and ") && said.ends_with("Ctrl Z takes it back"));
}
