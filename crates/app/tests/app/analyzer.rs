//! The network analyzer: antennas and ways between two pads.

use crate::person::Person;
use ecad_app::document::Document;
use ecad_app::input::{Button, Event, Key, Mods};
use ecad_board::Board;

#[allow(dead_code)]
#[path = "../../../antenna/tests/boards/mod.rs"]
mod boards;

/// A board with a bought antenna at (25, 6.6) and the radio's pad at (25, 18).
fn bought() -> Person {
    let text = boards::board([40.0, 40.0], boards::Kind::Bought, "");
    Person::at(Document::new("a.kicad_pcb".into(), Board::parse(text).unwrap()))
}

impl Person {
    fn waits_for(&mut self, title: &str) -> (String, Vec<String>) {
        let is_so = |p: &Person| p.app.analyzed().is_some_and(|a| a.0 == title);
        self.waits_until(title, is_so);
        let (_, head, fixes) = self.app.analyzed().unwrap();
        (head, fixes)
    }
}

#[test]
fn a_bought_antenna_is_found_and_measured_at_once() {
    let mut p = bought();
    assert!(p.app.antennas().is_none());
    p.presses(Key::F(12));
    let (head, fixes) = p.waits_for("AE1 on ANT");
    assert_eq!(p.app.antennas().unwrap(), ["AE1 on ANT"]);
    assert!(head.starts_with("The line leads 9") && head.contains("% of the power"), "{head}");
    assert!(fixes.is_empty(), "{fixes:?}");
    // The same key puts it away.
    p.presses(Key::F(12));
    assert!(p.app.analyzed().is_none());
}

#[test]
fn two_pads_are_measured_as_a_way() {
    let mut p = bought();
    p.presses(Key::F(12));
    p.waits_for("AE1 on ANT");
    p.clicks(25.0, 18.0);
    p.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
    p.clicks(25.0, 6.6);
    p.does(Event::Mods(Mods::default()));
    let (head, _) = p.waits_for("From U1.1 to AE1.1");
    assert!(head.starts_with("More than half of the power gets through"), "{head}");
}

#[test]
fn a_measured_file_is_laid_over_it() {
    let folder = std::env::temp_dir().join(format!("ecad-analyzer-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let (good, bad) = (folder.join("mine.s1p"), folder.join("bad.s1p"));
    std::fs::write(&good, "# GHZ S MA R 50\n2.3 0.5 10\n2.45 0.2 40\n2.6 0.5 80\n").unwrap();
    std::fs::write(&bad, "nothing of use").unwrap();

    // Opening the file opens the analyzer as well.
    let mut p = bought();
    p.app.open_measured(&good);
    assert_eq!(p.app.measured(), Some("mine.s1p"));
    p.waits_for("AE1 on ANT");
    // One that can't be read says so, and the good one stays.
    p.app.open_measured(&bad);
    assert_eq!(p.app.measured(), Some("mine.s1p"));
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn only_one_panel_is_open() {
    let mut p = bought();
    p.presses(Key::F(12));
    p.waits_for("AE1 on ANT");
    p.presses(Key::F(10));
    p.wait(0.1);
    assert!(p.app.analyzed().is_none());
    p.presses(Key::F(12));
    p.waits_for("AE1 on ANT");
}

#[test]
fn a_board_without_an_antenna_says_so() {
    let text = boards::board([40.0, 40.0], boards::Kind::Bought, "");
    let text = text.replace("RF_Antenna:Johanson_2450AT18x100", "Resistor_SMD:R_0603");
    let text = text.replace("AE1", "R1").replace("/ANT", "/A").replace("2450AT18A100", "50");
    let mut p = Person::at(Document::new("a.kicad_pcb".into(), Board::parse(text).unwrap()));
    p.presses(Key::F(12));
    p.waits_until("looked for", |p| p.app.antennas().is_some());
    assert_eq!(p.app.antennas().unwrap(), Vec::<&str>::new());
}

#[test]
#[ignore = "takes a minute: the fields around the copper are calculated"]
fn a_copper_antenna_is_kept_until_asked_again() {
    let text = boards::measured();
    let mut p = Person::at(Document::new("a.kicad_pcb".into(), Board::parse(text).unwrap()));
    p.presses(Key::F(12));
    p.waits_until("found", |p| p.app.antennas().is_some_and(|a| !a.is_empty()));
    let end = std::time::Instant::now() + std::time::Duration::from_secs(400);
    while p.app.analyzed().is_none() && std::time::Instant::now() < end {
        p.wait(0.01);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let (_, head, _) = p.app.analyzed().expect("it is calculated");
    // Another board does not start it again by itself, and the answer is said to be old.
    assert!(!p.app.is_analysis_old());
    p.clicks(8.5, 14.1);
    p.presses(Key::Delete);
    p.wait(1.0);
    assert!(p.app.is_analysis_old());
    assert_eq!(p.app.analyzed().unwrap().1, head);
    assert!(head.contains("% of the power gets into it"), "{head}");
}

/// Four turns of track between two pads of a chip.
fn coil() -> Person {
    let (mut at, mut tracks) = ([10.0, 10.0], String::new());
    for i in 0..4 {
        let t = f64::from(i);
        let around = [
            [40.0 - t, 10.0 + t],
            [40.0 - t, 40.0 - t],
            [10.0 + t, 40.0 - t],
            [10.0 + t, 11.0 + t],
        ];
        for to in around {
            tracks += &format!(
                r#"(segment (start {} {}) (end {} {}) (width 0.5) (layer "F.Cu") (net "/NFC"))"#,
                at[0], at[1], to[0], to[1]
            );
            at = to;
        }
    }
    let text = format!(
        r#"(kicad_pcb (version 20260206) (generator "x") (general (thickness 1.6))
        (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
        (gr_rect (start 0 0) (end 50 50) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))
        (footprint "x:U1" (layer "F.Cu") (at 0 0) (property "Reference" "U1" (at 0 0) (layer "F.SilkS"))
            (property "Value" "NT3H2111" (at 0 0) (layer "F.Fab"))
            (pad "1" thru_hole circle (at 10 10) (size 0.8 0.8) (drill 0.3) (layers "*.Cu") (net "/NFC"))
            (pad "2" thru_hole circle (at {} {}) (size 0.8 0.8) (drill 0.3) (layers "*.Cu") (net "/NFC")))
        {tracks})"#,
        at[0], at[1]
    );
    Person::at(Document::new("a.kicad_pcb".into(), Board::parse(text).unwrap()))
}

#[test]
fn a_coil_is_tuned_to_its_chip() {
    let mut p = coil();
    p.presses(Key::F(12));
    let (head, _) = p.waits_for("Coil at U1 on NFC");
    assert!(head.starts_with("To ring at 13.56 MHz it wants 14"), "{head}");
    // The field for the capacitor of the chip is in the panel, below the title.
    let at = [380.0, 159.0];
    for (typed, wanted) in [("50", "With 50 pF in the chip, fit 9"), ("300", "too many turns")] {
        for e in [Event::Pointer(at), Event::Press(Button::Left), Event::Release(Button::Left)] {
            p.does(e);
        }
        p.wait(0.1);
        p.types(typed);
        p.presses(Key::Enter);
        let is_so = |p: &Person| p.app.analyzed().is_some_and(|a| a.1.contains(wanted));
        p.waits_until(wanted, is_so);
    }
}
