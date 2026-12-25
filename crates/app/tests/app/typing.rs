//! Settings that are changed in the side panel.

use crate::person::Person;
use ecad_app::app::{Command, Request};
use ecad_app::document::Target;
use ecad_app::facts::Unit;
use ecad_app::input::{Event, Key, Mods};
use ecad_app::settings::Setting;

impl Person {
    /// The first thing that is selected.
    fn it(&self) -> Target {
        self.doc().selection[0]
    }

    fn setting(&self, s: Setting) -> String {
        self.doc().setting(self.it(), &s, Unit::default())
    }

    /// The rows of the side panel.
    fn row(&self, name: &str) -> String {
        let facts = self.doc().facts(self.it(), Unit::default());
        let own = facts.rows.into_iter().map(|(n, v)| (n.to_owned(), v)).chain(facts.fields);
        own.into_iter().find(|r| r.0 == name).map(|r| r.1).unwrap_or_default()
    }

    fn told(&self) -> &str {
        self.app.notice.as_ref().map_or("", |n| &n.text)
    }

    fn set(&mut self, s: Setting, text: &str) -> Result<(), String> {
        let doc = self.app.doc.as_mut().unwrap();
        let all = doc.selection.clone();
        doc.set(&all, &s, text, Unit::default())
    }
}

#[test]
fn a_value_is_typed_over_the_old_one() {
    let (mut p, dir) = Person::with_schematic("value");
    p.clicks(50.8, 50.8);
    // The letter that opens the field does not end up in it.
    p.presses(Key::Letter('v'));
    p.types("v");
    p.types("4k7");
    p.presses(Key::Enter);
    assert_eq!((p.setting(Setting::Value), p.row("Value")), ("4k7".into(), "4k7".into()));
    // Letters are commands again.
    p.presses(Key::Letter('r'));
    p.command('z');
    assert_eq!(p.setting(Setting::Value), "4k7");
    p.command('z');
    assert_eq!(p.setting(Setting::Value), "10k");
    p.command('y');
    p.command('s');
    let text = std::fs::read_to_string(dir.join("test.kicad_sch")).unwrap();
    assert!(text.contains(r#""Value" "4k7""#));
}

#[test]
fn escape_leaves_a_field_and_a_click_elsewhere_takes_it_over() {
    let (mut p, _) = Person::with_schematic("leave");
    p.clicks(50.8, 50.8);
    p.presses(Key::Letter('v'));
    p.types("1k");
    p.presses(Key::Escape);
    assert_eq!((p.setting(Setting::Value), p.has().len()), ("10k".into(), 1));
    p.presses(Key::Letter('v'));
    p.types("2k");
    p.clicks(200.0, 150.0);
    p.wait(1.0);
    p.clicks(50.8, 50.8);
    assert_eq!(p.setting(Setting::Value), "2k");
}

#[test]
fn tab_goes_on_to_the_next_setting() {
    let (mut p, _) = Person::with_schematic("tab");
    p.clicks(50.8, 50.8);
    p.presses(Key::Letter('e'));
    p.types("R7");
    p.presses(Key::Tab);
    p.types("3k3");
    p.presses(Key::Enter);
    assert_eq!(p.has(), ["Part  R7"]);
    assert_eq!(p.setting(Setting::Value), "3k3");
}

#[test]
fn a_reference_that_is_taken_is_told() {
    let (mut p, _) = Person::with_schematic("taken");
    p.clicks(50.8, 50.8);
    p.presses(Key::Letter('e'));
    p.types("R3");
    p.presses(Key::Enter);
    assert_eq!(p.has(), ["Part  R3"]);
    assert!(p.told().contains("R3 too"), "{}", p.told());
    p.presses(Key::Letter('e'));
    p.does(Event::Key(Key::Backspace));
    p.presses(Key::Enter);
    assert!(p.told().contains("needs a name"), "{}", p.told());
}

#[test]
fn a_label_with_a_new_name_says_what_it_joins() {
    let (mut p, _) = Person::with_schematic("rename");
    p.clicks(62.0, 50.1);
    assert_eq!(p.has(), ["Label  IN"]);
    p.presses(Key::Enter);
    p.types("OUT");
    p.presses(Key::Enter);
    assert_eq!(p.has(), ["Label  OUT"]);
    p.clicks(68.0, 50.8);
    assert_eq!(p.has(), ["Wire  /OUT"]);
}

#[test]
fn fields_are_added_changed_and_taken_out() {
    let (mut p, _) = Person::with_schematic("fields");
    p.clicks(50.8, 50.8);
    assert_eq!(p.row("MPN"), "RC0402");
    let maker = || Setting::Field("Maker".into());
    p.set(maker(), "Yageo").unwrap();
    assert_eq!(p.row("Maker"), "Yageo");
    p.set(maker(), "").unwrap();
    assert!(!p.doc().settings(p.it()).iter().any(|s| s.1 == maker()));
    for (s, row) in [
        (Setting::Fitted, "Fitted"),
        (Setting::InPartsList, "In the parts list"),
        (Setting::OnBoard, "On the board"),
    ] {
        assert_eq!(p.row(row), "yes");
        p.set(s.clone(), "no").unwrap();
        assert_eq!((p.setting(s), p.row(row)), ("no".into(), "no".into()));
    }
}

#[test]
fn a_part_goes_to_where_it_is_typed_and_wires_follow() {
    let (mut p, _) = Person::with_schematic("place");
    p.clicks(50.8, 50.8);
    p.set(Setting::Y, "45.72").unwrap();
    assert_eq!(p.setting(Setting::Y), "45.72 mm");
    p.clicks(200.0, 150.0);
    p.clicks(55.6, 45.72);
    assert_eq!(p.has(), ["Pin  R1 2  /IN"]);
}

#[test]
fn several_things_change_in_one_step() {
    let mut p = Person::new();
    p.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
    p.clicks(25.0, 10.0);
    p.clicks(20.0, 6.0);
    p.does(Event::Mods(Mods::default()));
    assert_eq!(p.has().len(), 2);
    p.presses(Key::Letter('v'));
    p.types("0.1+0.2");
    p.presses(Key::Enter);
    let widths = |p: &Person| p.doc().board.tracks.iter().map(|t| t.width).collect::<Vec<_>>();
    assert_eq!(widths(&p), [300_000, 300_000]);
    p.command('z');
    assert_eq!(widths(&p), [500_000, 500_000]);
}

#[test]
fn settings_of_a_part_on_a_board() {
    let mut p = Person::new();
    p.clicks(10.0, 10.0);
    p.set(Setting::Reference, "R9").unwrap();
    p.set(Setting::Value, "1k").unwrap();
    p.set(Setting::X, "12").unwrap();
    p.set(Setting::Angle, "90").unwrap();
    assert_eq!(p.has(), ["Part on the front  R9"]);
    let got = [Setting::Value, Setting::X, Setting::Y, Setting::Angle].map(|s| p.setting(s));
    assert_eq!(got, ["1k", "12 mm", "10 mm", "90"]);
    assert_eq!(p.set(Setting::X, "far").unwrap_err(), "“far” is not a length");
    p.app.run(Command::Lock);
    assert!(p.set(Setting::X, "1").unwrap_err().contains("locked"));
}

#[test]
fn settings_of_zones_and_tracks() {
    let mut p = Person::new();
    p.clicks(2.0, 2.0);
    assert_eq!(p.has(), ["Zone  B.Cu  GND"]);
    p.set(Setting::Priority, "3").unwrap();
    p.set(Setting::Clearance, "0.3").unwrap();
    p.set(Setting::Thinnest, "0.2").unwrap();
    let z = &p.doc().board.zones[0];
    assert_eq!((z.priority, z.clearance, z.min_thickness), (3, 300_000, 200_000));
    p.clicks(25.0, 10.0);
    p.set(Setting::Layer, "B.Cu").unwrap();
    assert_eq!(p.has(), ["Track  B.Cu  /power/VCC"]);
    assert!(p.set(Setting::Width, "0").is_err());
}

#[test]
fn text_is_copied_out_of_a_field_and_put_into_it() {
    let (mut p, _) = Person::with_schematic("clipboard");
    p.clicks(50.8, 50.8);
    p.presses(Key::Letter('v'));
    p.command('c');
    assert!(p.app.requests.contains(&Request::Copy("10k".into())));
    p.command('v');
    assert!(p.app.requests.contains(&Request::Paste));
    p.does(Event::Paste("22k".into()));
    p.presses(Key::Enter);
    assert_eq!(p.setting(Setting::Value), "22k");
}

#[test]
fn a_double_click_on_words_changes_them() {
    let (mut p, _) = Person::with_schematic("words");
    p.clicks(50.8, 45.7);
    p.clicks(50.8, 45.7);
    p.types("R5");
    p.presses(Key::Enter);
    assert_eq!(p.has(), ["Reference  R5"]);
}
