//! Boards that run on the table: what hands do to them, on the board and in the list.

use crate::person::Person;
use ecad_app::document::Document;
use ecad_app::input::{Button, Event, Key};
use ecad_bench::{Doing, Likeness};
use ecad_board::Board;

/// A part on the front whose two or three pads are 5 mm apart on these nets, from left to right.
fn part(lib: &str, name: &str, value: &str, x: f64, y: f64, nets: &[&str]) -> String {
    let pads: String = nets
        .iter()
        .enumerate()
        .map(|(i, net)| {
            format!(
                r#"(pad "{n}" smd rect (at {x} 0) (size 2 2) (layers "F.Cu" "F.Mask") (net "{net}") (pinfunction "{n}") (pintype "passive"))"#,
                n = i + 1,
                x = 5.0 * i as f64
            )
        })
        .collect();
    format!(
        r#"(footprint "{lib}" (layer "F.Cu") (at {x} {y}) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
        (property "Value" "{value}" (at 0 0) (layer "F.Fab")) {pads})"#
    )
}

/// A button that lights a red LED, a knob between the supply and ground, and a switch with a lamp.
fn board() -> Board {
    let resistor = "Resistor_SMD:R_0603";
    let parts = [
        part("Connector_BarrelJack:BarrelJack", "J1", "5V", 5.0, 5.0, &["+5V", "GND"]),
        part("Button_Switch_SMD:SW_Push", "SW1", "Reset", 20.0, 5.0, &["+5V", "/LIT"]),
        part(resistor, "R1", "1k", 30.0, 5.0, &["/LIT", "/A"]),
        part("LED_SMD:LED_0805", "D1", "Red", 45.0, 5.0, &["GND", "/A"]),
        part("Potentiometer_THT:Alps", "RV1", "10k", 5.0, 20.0, &["GND", "/MID", "+5V"]),
        part("Button_Switch_THT:SW_Slide_SPST", "SW2", "On", 20.0, 20.0, &["+5V", "/ON"]),
        part(resistor, "R2", "330", 30.0, 20.0, &["/ON", "/B"]),
        part("LED_SMD:LED_0805", "D2", "Green", 45.0, 20.0, &["GND", "/B"]),
    ];
    of(&parts, 55.0)
}

fn of(parts: &[String], width: f64) -> Board {
    let text = format!(
        r#"(kicad_pcb (version 20260206) (generator "test") (general (thickness 1.6))
        (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (25 "Edge.Cuts" user))
        (gr_rect (start 0 0) (end {width} 25) (stroke (width 0.1) (type solid)) (fill none) (layer "Edge.Cuts"))
        {})"#,
        parts.concat()
    );
    Board::parse(text).unwrap()
}

impl Person {
    /// Until something is seen on the running board.
    fn sees(&mut self, what: &str, is_there: impl Fn(&Person) -> bool) {
        for _ in 0..5_000 {
            self.wait(0.01);
            if is_there(self) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        panic!("{what} never happens: {:?}", self.app.live.shown());
    }

    fn amps(&self, name: &str) -> f64 {
        let part = self.doc().board.footprints.iter().position(|f| f.reference() == name);
        let lights = &self.app.live.shown().lights;
        lights.iter().find(|l| Some(l.part as usize) == part).unwrap().amps
    }

    fn volts(&self, net: &str) -> f64 {
        let i = self.doc().board.nets.iter().position(|n| n == net).unwrap();
        self.app.live.shown().volts(ecad_board::NetId(i as u32)).unwrap()
    }

    fn uses(&mut self, name: &str) {
        self.wait(0.5);
        let at = self.app.live.place_of(name).unwrap_or_else(|| panic!("no {name} in the list"));
        self.does(Event::Pointer(at));
        self.does(Event::Press(Button::Left));
        self.does(Event::Release(Button::Left));
    }
}

fn running() -> Person {
    let mut p = Person::at(Document::new("a.kicad_pcb".into(), board()));
    p.presses(Key::F(11));
    p.sees("the supply", |p| p.app.live.is_on() && p.volts("+5V") > 4.9);
    // The camera has come to rest.
    p.wait(1.0);
    p
}

#[test]
fn a_button_lights_its_led_as_long_as_it_is_held() {
    let mut p = running();
    assert!(p.amps("D1") < 1e-6);
    p.points(22.5, 5.0);
    p.does(Event::Press(Button::Left));
    // 5 V less 1.8 V or so of a red LED, over 1 kΩ.
    p.sees("light", |p| (p.amps("D1") - 3.2e-3).abs() < 3e-4);
    // It is no click on the board.
    assert!(p.app.live.probes().is_empty() && p.has().is_empty());
    p.does(Event::Release(Button::Left));
    p.sees("dark", |p| p.amps("D1") < 1e-5);
    // The same in the list, and a short click is a press, too.
    p.uses("press SW1");
    p.sees("light", |p| p.amps("D1") > 1e-3);
    p.sees("dark", |p| p.amps("D1") < 1e-5);
}

#[test]
fn a_switch_stays_and_a_knob_turns() {
    let mut p = running();
    // The switch is closed at first, and its lamp takes a moment to shine.
    p.sees("the lamp", |p| p.amps("D2") > 1e-3);
    p.clicks(22.5, 20.0);
    p.sees("the switch", |p| p.amps("D2") < 1e-3);
    p.clicks(22.5, 20.0);
    p.sees("the switch back", |p| p.amps("D2") > 1e-3);

    let before = p.volts("/MID");
    assert!((before - 2.5).abs() < 0.05, "{before}");
    p.points(10.0, 20.0);
    p.does(Event::Wheel(5.0));
    p.sees("more", |p| p.volts("/MID") > before + 0.8);
    // Dragged to the left until its end.
    p.does(Event::Press(Button::Left));
    p.does(Event::Pointer([1.0, 500.0]));
    p.does(Event::Release(Button::Left));
    p.sees("nothing", |p| p.volts("/MID") < 0.05);
}

#[test]
fn a_click_puts_a_probe_and_another_takes_it_away() {
    let mut p = running();
    // A pad of the resistor, on the net of the button.
    p.clicks(30.0, 5.0);
    assert_eq!(p.app.live.probes().len(), 1);
    assert!(p.has().is_empty(), "nothing is selected on a running board");
    p.does(Event::Pointer([1.0, 1.0]));
    p.uses("press SW1");
    p.sees("the press on the scope", |p| {
        let shown = p.app.live.shown();
        shown.probes.first().is_some_and(|(_, seen)| seen.most > 4.5 && seen.least < 1.5)
    });
    p.clicks(30.0, 5.0);
    assert!(p.app.live.probes().is_empty());
}

#[test]
fn time_stops_and_what_was_set_outlives_a_change_of_the_board() {
    let mut p = running();
    p.points(10.0, 20.0);
    p.does(Event::Wheel(5.0));
    p.sees("more", |p| p.volts("/MID") > 3.3);
    p.uses("Stop");
    p.sees("it stand", |p| {
        let before = p.app.live.shown().time;
        std::thread::sleep(std::time::Duration::from_millis(60));
        p.app.live.shown().time == before
    });
    p.uses("1:1");
    // Another resistor, and the board is plugged in again with the knob where it was.
    p.presses(Key::F(11));
    assert!(!p.app.live.is_on());
    p.clicks(37.0, 5.0);
    p.presses(Key::F(11));
    p.sees("the same", |p| p.app.live.is_on() && p.volts("/MID") > 3.3);
}

#[test]
fn only_one_list_is_open() {
    let mut p = running();
    p.presses(Key::F(10));
    assert!(p.app.power.open && !p.app.live.open);
    p.presses(Key::F(11));
    assert!(!p.app.power.open && p.app.live.open);
    p.presses(Key::F(7));
    assert!(p.app.checks.open && !p.app.live.open);
}

/// The program that `ecad-bench` is tested with: a lamp at PB5 shines while PD2 is low, and each byte
/// at the serial port is answered with the voltage at PC0.
const PROGRAM: &str = include_str!("../../../bench/tests/data/avr.hex");

/// An ATmega328P with a button, a lamp and a knob, in a folder of its own.
fn with_processor(folder: &str) -> (Person, std::path::PathBuf) {
    let mut nets = vec![""; 28];
    (nets[3], nets[18], nets[22]) = ("/BUTTON", "/LAMP", "/TURN");
    (nets[6], nets[7], nets[19], nets[21]) = ("+5V", "GND", "+5V", "GND");
    let mut chip =
        part("Package_DIP:DIP-28_W7.62mm", "U1", "ATmega328P-PU", 5.0, 15.0, &nets);
    for (number, name) in [("7", "VCC"), ("8", "GND"), ("20", "AVCC"), ("22", "GND")] {
        let old = format!(r#"(pinfunction "{number}")"#);
        chip = chip.replace(&old, &format!(r#"(pinfunction "{name}")"#));
    }
    let parts = [
        part("Connector_BarrelJack:BarrelJack", "J1", "5V", 5.0, 5.0, &["+5V", "GND"]),
        chip,
        part("Button_Switch_SMD:SW_Push", "SW1", "Mode", 20.0, 5.0, &["/BUTTON", "GND"]),
        part("Resistor_SMD:R_0603", "R1", "330", 30.0, 5.0, &["/LAMP", "/A"]),
        part("LED_SMD:LED_0805", "D1", "Red", 45.0, 5.0, &["GND", "/A"]),
        part("Potentiometer_THT:Alps", "RV1", "10k", 60.0, 5.0, &["GND", "/TURN", "+5V"]),
    ];
    let folder = std::env::temp_dir().join(format!("ecad-{folder}-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("build")).unwrap();
    let doc = Document::new(folder.join("a.kicad_pcb"), of(&parts, 150.0));
    (Person::at(doc), folder)
}

impl Person {
    fn worker(&self) -> &ecad_app::live::Worker {
        &self.app.live.shown().workers[0]
    }

    fn has_begun(&self) -> bool {
        self.app.live.is_on() && self.worker().is.does == Doing::Runs
    }
}

#[test]
fn a_processor_runs_the_program_in_the_folder() {
    let (mut p, folder) = with_processor("folder");
    std::fs::write(folder.join("build/lamp.hex"), PROGRAM).unwrap();
    p.presses(Key::F(11));
    p.sees("the program", Person::has_begun);
    assert_eq!(p.worker().file.as_deref(), Some("lamp.hex"));
    let marks = &p.app.live.shown().marks;
    assert_eq!(marks.iter().map(|m| m.like).collect::<Vec<_>>(), [Likeness::Program]);
    p.uses("chip U1");
    assert!(p.amps("D1") < 1e-6);
    p.uses("press SW1");
    p.sees("light", |p| p.amps("D1") > 5e-3);
    p.sees("dark", |p| p.amps("D1") < 1e-5);
    // The knob in the middle is half of 5 V, and it answers with a byte of half of 256.
    p.uses("say to U1");
    p.types("a");
    p.presses(Key::Enter);
    p.sees("an answer", |p| p.worker().said == "<80><80>" || p.worker().said == "<7f><7f>");
    // Keys are commands again after this.
    p.presses(Key::Escape);
    p.presses(Key::F(11));
    assert!(!p.app.live.open);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_program_is_dropped_and_built_anew() {
    let (mut p, folder) = with_processor("dropped");
    p.presses(Key::F(11));
    p.sees("the board", |p| p.app.live.is_on());
    assert_eq!(p.worker().is.does, Doing::Nothing);
    let file = folder.join("lamp.hex");
    std::fs::write(&file, ":0400000001020304F3\n:00000001FF\n").unwrap();
    p.does(Event::File(file.clone()));
    p.sees("the trouble", |p| p.worker().trouble.is_some());
    // Built anew, it is taken without a word.
    std::fs::write(&file, PROGRAM).unwrap();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    std::fs::File::open(&file).unwrap().set_modified(later).unwrap();
    p.sees("the program", Person::has_begun);
    assert_eq!(p.worker().trouble, None);
    std::fs::remove_dir_all(folder).unwrap();
}
