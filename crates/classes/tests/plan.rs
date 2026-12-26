//! A board with a memory, USB and an antenna on which nobody set up anything.

use ecad_board::{BLANK, Board, Layer};
use ecad_classes::{Plan, Scope, keep, plan};
use ecad_roles::Roles;
use ecad_rules::{NoShapes, Rules, Size};
use ecad_stackup::{offer, with_layers};
use std::path::Path;

fn part(library: &str, name: &str, value: &str, pads: &[(String, String)]) -> String {
    let pad = |(i, (pin, net)): (usize, &(String, String))| {
        let (x, y) = ((i % 12) as f64 * 0.8, (i / 12) as f64 * 0.8);
        let kind = if ["GND", "+1V35"].contains(&net.as_str()) { "power_in" } else { "bidirectional" };
        format!(
            "(pad \"{}\" smd circle (at {x} {y}) (size 0.4 0.4) (layers \"F.Cu\") (net \"{net}\") \
             (pinfunction \"{pin}\") (pintype \"{kind}\"))",
            i + 1
        )
    };
    let pads: String = pads.iter().enumerate().map(pad).collect();
    format!(
        "(footprint \"{library}\" (layer \"F.Cu\") (at 0 0) (property \"Reference\" \"{name}\" (at 0 0) (layer \"F.SilkS\")) \
         (property \"Value\" \"{value}\" (at 0 0) (layer \"F.Fab\")) {pads})"
    )
}

/// The lines of a DDR3 memory of 16 bits: its pin, and the net.
fn memory() -> Vec<(String, String)> {
    let mut pins: Vec<(String, String)> = Vec::new();
    let mut add = |pin: String, net: String| pins.push((pin, net));
    (0..16).for_each(|i| add(format!("DQ{i}"), format!("D{i}")));
    (0..15).for_each(|i| add(format!("A{i}"), format!("ADR{i}")));
    (0..3).for_each(|i| add(format!("BA{i}"), format!("BANK{i}")));
    for (pin, net) in [
        ("LDQS", "S0"), ("~{LDQS}", "S0N"), ("UDQS", "S1"), ("~{UDQS}", "S1N"), ("LDM", "M0"), ("UDM", "M1"),
        ("CK", "MCK"), ("~{CK}", "MCKN"), ("CKE", "MCKE"), ("~{CS}", "MCS"), ("~{RAS}", "MRAS"),
        ("~{CAS}", "MCAS"), ("~{WE}", "MWE"), ("ODT", "MODT"), ("~{RESET}", "MRST"), ("VDD", "+1V35"),
        ("VDDQ", "+1V35"), ("VSS", "GND"), ("VSSQ", "GND"),
    ] {
        add(pin.to_owned(), net.to_owned());
    }
    pins
}

fn new(path: &Path) -> Board {
    let own = |s: &str| (s.to_owned(), s.to_owned());
    let lines = memory();
    let mut chip: Vec<_> = lines.iter().enumerate().map(|(i, (_, net))| (format!("PA{i}"), net.clone())).collect();
    chip.extend(["USB_D+", "USB_D-", "RF_ANT"].map(own));
    let plug = [("D+", "USB_D+"), ("D-", "USB_D-"), ("GND", "GND")].map(|(a, b)| (a.to_owned(), b.to_owned()));
    let parts = [
        part("Package_BGA:BGA-96", "U2", "MT41K256M16", &lines),
        part("Package_BGA:BGA-256", "U1", "SoC", &chip),
        part("Connector_USB:USB_C", "J1", "USB_C", &plug),
        part("RF_Antenna:Chip", "AE1", "Antenna", &[own("RF_ANT"), own("GND")]),
    ];
    let end = BLANK.rfind(')').unwrap();
    let text = BLANK[..end].replacen("20240108", "20260206", 1);
    let board = Board::open_as(path, format!("{text}{})", parts.concat())).unwrap();
    with_layers(&board, &offer(&board, &Roles::of(&board)).with(6))
}

fn names(plan: &Plan) -> Vec<&str> {
    plan.classes.iter().map(|c| c.name.as_str()).collect()
}

fn width(board: &Board, rules: &Rules, net: &str) -> Option<i32> {
    let net = board.nets.iter().position(|n| n == net).unwrap();
    rules.net_class(ecad_board::NetId(net as u32)).get(Size::TrackWidth)
}

#[test]
fn sorts_fast_signals_by_their_impedance() {
    let board = new(Path::new(""));
    let heights = ecad_advice::Advisor::new(&board, &Rules::load(&board, &NoShapes)).lines.stack.clone();
    let plan = plan(&board, Scope::Open);
    let all = names(&plan);
    for name in ["DDR3 50 ohm", "DDR3 100 ohm pair", "USB 2.0 90 ohm pair"] {
        assert!(all.contains(&name), "{name} is not in {all:?}");
    }
    let groups: Vec<_> = plan.groups.iter().map(|g| (g.name.as_str(), g.nets.len())).collect();
    // Eight data lines, their mask and both lines of the strobe.
    assert_eq!(groups[..2], [("DDR3 U2 byte 0", 11), ("DDR3 U2 byte 1", 11)]);
    assert_eq!(groups[2].0, "DDR3 commands");
    for class in &plan.classes {
        let (front, back) = (class.lines.first().unwrap(), class.lines.last().unwrap());
        assert_eq!((front.layer, back.layer), (Layer::F_CU, Layer::B_CU));
        for fit in class.lines.iter().filter_map(|l| l.fit.as_ref()) {
            assert!((fit.ohms / class.wanted.ohms - 1.0).abs() < 0.1, "{}: {fit:?}", class.name);
        }
        // Memories need room to their neighbours, twice the height above the plane.
        let room = front.room.map(|r| f64::from(r) / f64::from(ecad_geom::MM));
        let height = front.fit.as_ref().and_then(|f| heights.distance(front.layer, f.over?));
        assert_eq!(room.is_some(), class.name.starts_with("DDR3"), "{}", class.name);
        assert!(room.zip(height).is_none_or(|(r, h)| (r - 2.0 * h).abs() < 1e-5), "{room:?} {height:?}");
    }
}

#[test]
fn a_board_goes_by_what_it_tries_on() {
    let mut board = new(Path::new(""));
    let first = plan(&board, Scope::Open);
    first.try_on(&mut board);
    let rules = Rules::load(&board, &NoShapes);
    assert!(rules.error.is_none(), "{:?}", rules.error);
    let class = first.classes.iter().find(|c| c.name == "DDR3 50 ohm").unwrap();
    assert_eq!(width(&board, &rules, "D3"), class.usual().map(|f| f.width));
    let net = board.nets.iter().position(|n| n == "D3").unwrap();
    let profile = rules.tuning_profile(ecad_board::NetId(net as u32)).unwrap();
    assert_eq!(profile.layers.len(), class.lines.len());
    // What it wrote itself is not taken for what a person chose.
    let again = plan(&board, Scope::Open);
    assert_eq!((names(&again), again.kept.len()), (names(&first), 0));
    assert_eq!(again.groups.len(), first.groups.len());
}

#[test]
fn stores_what_kicad_reads() {
    let folder = std::env::temp_dir().join(format!("ecad-classes-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("new.kicad_pcb");
    let board = new(&path);
    let made = plan(&board, Scope::Open);
    made.store(&path).unwrap();
    let rules = std::fs::read_to_string(path.with_extension("kicad_dru")).unwrap();
    assert!(rules.starts_with("(version 1)") && rules.contains("A.hasNetclass('DDR3 U2 byte 1')"), "{rules}");
    // Storing the same again changes nothing.
    let project = path.with_extension("kicad_pro");
    let text = std::fs::read_to_string(&project).unwrap();
    plan(&board, Scope::Open).store(&path).unwrap();
    assert!(std::fs::read_to_string(&project).unwrap() == text, "the project changed");
    assert!(std::fs::read_to_string(path.with_extension("kicad_dru")).unwrap() == rules, "the rules changed");
    // The same comes of a board that tried it on first.
    std::fs::remove_file(&project).unwrap();
    std::fs::remove_file(path.with_extension("kicad_dru")).unwrap();
    let mut board = board;
    made.try_on(&mut board);
    assert!(!project.exists());
    keep(&mut board, &path).unwrap();
    assert!(board.beside.settings.is_none());
    assert!(std::fs::read_to_string(&project).unwrap() == text, "the project is another one");
    assert!(std::fs::read_to_string(path.with_extension("kicad_dru")).unwrap() == rules, "the rules are others");
    std::fs::remove_dir_all(folder).unwrap();
}
