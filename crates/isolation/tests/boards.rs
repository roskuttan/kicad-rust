//! Small boards with and without the mains.

use ecad_board::{Board, Layer, NetId, PadKind};
use ecad_geom::pt;
use ecad_isolation::{Carries, Kind, Reasons, circuits, free_areas, gaps, keep, lacks, make_room};
use ecad_roles::Roles;
use std::fmt::Write;

/// A part whose pads are written as `number net x y`, or `number net x y name`, in millimetres.
fn part(lib: &str, name: &str, value: &str, at: (i32, i32), pads: &str) -> String {
    let mut out = format!(
        r#"(footprint "{lib}" (layer "F.Cu") (at {} {}) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
        (property "Value" "{value}" (at 0 0) (layer "F.Fab"))"#,
        at.0, at.1
    );
    for pad in pads.split(',') {
        let all: Vec<&str> = pad.split_whitespace().collect();
        let [number, net, x, y] = all[..4] else { unreachable!() };
        let function = all.get(4).unwrap_or(&"");
        let _ = write!(
            out,
            r#"(pad "{number}" smd rect (at {x} {y}) (size 1 1) (layers "F.Cu") (net "{net}") (pinfunction "{function}") (pintype "passive"))"#
        );
    }
    out + ")"
}

fn board(items: &[String]) -> Board {
    let text = format!(
        r#"(kicad_pcb (version 20260206) (generator "test") (layers (0 "F.Cu" signal) (2 "B.Cu" signal)) {})"#,
        items.concat()
    );
    Board::parse(text).unwrap()
}

fn supply(x: i32) -> Vec<String> {
    vec![
        part("TerminalBlock:TerminalBlock_1x02", "J1", "Screw", (0, 0), "1 /L 0 0, 2 /N 0 8"),
        part("Fuse:Fuse_5x20", "F1", "500mA", (10, 0), "1 /L 0 0, 2 /LIVE 20 0"),
        part("Converter_ACDC:HLK-PM01", "PS1", "HLK-PM01", (40, 0), "1 /LIVE 0 0 AC/L, 2 /N 0 8 AC/N, 3 GND 30 8 -Vout, 4 +5V 30 0 +Vout"),
        part("Resistor_SMD:R_0603", "R1", "1k", (x, 0), "1 +5V 0 0, 2 GND 3 0"),
    ]
}

fn track(net: &str, a: (f64, f64), b: (f64, f64)) -> String {
    format!(r#"(segment (start {} {}) (end {} {}) (width 1) (layer "F.Cu") (net "{net}"))"#, a.0, a.1, b.0, b.1)
}

/// What the net of this name carries.
fn carries(b: &Board, net: &str) -> Carries {
    let at = b.nets.iter().position(|n| n.as_str() == net).unwrap();
    circuits(b, &Roles::of(b)).of(NetId(at as u32)).unwrap().carries
}

const MAINS: Carries = Carries::Mains { volts: 250.0, is_sure: true };
const MAYBE: Carries = Carries::Mains { volts: 250.0, is_sure: false };

fn texts(b: &Board) -> Vec<String> {
    lacks(b, &Roles::of(b)).into_iter().map(|l| l.text).collect()
}

#[test]
fn the_mains_end_at_their_supply() {
    let b = board(&supply(90));
    for (net, wanted) in [("/L", MAINS), ("/N", MAINS), ("/LIVE", MAINS), ("GND", Carries::Low), ("+5V", Carries::Low)] {
        assert_eq!(carries(&b, net), wanted, "{net}");
    }
    let kinds: Vec<Kind> = gaps(&b, &circuits(&b, &Roles::of(&b))).gaps.iter().map(|g| g.need.kind).collect();
    assert_eq!(kinds, [Kind::Unknown, Kind::Lines, Kind::Basic, Kind::Reinforced]);
    assert_eq!(texts(&b), [""; 0]);
}

/// 5 mm for 230 V, whatever comes too close.
#[test]
fn a_track_too_close_to_the_mains_is_told() {
    let near = |y: f64| {
        let mut all = supply(90);
        all.push(track("GND", (70.0, 8.0), (70.0, y)));
        all.push(track("GND", (70.0, y), (40.0, y)));
        texts(&board(&all))
    };
    assert_eq!(near(14.1), [""; 0]);
    let [text] = &near(13.0)[..] else { panic!("{:?}", near(13.0)) };
    assert!(text.starts_with("Only 4 mm along the surface between") && text.contains("/N (mains)"), "{text}");
    assert!(text.contains("It takes 5 mm (reinforced") && text.ends_with(ecad_isolation::ASK), "{text}");
}

#[test]
fn a_joined_isolation_is_told() {
    let mut all = supply(90);
    all.push(part("Resistor_SMD:R_0603", "R2", "0", (90, 20), "1 /N 0 0, 2 GND 3 0"));
    let b = board(&all);
    assert_eq!(carries(&b, "+5V"), MAINS);
    let all = texts(&b);
    assert!(all.iter().any(|t| t.starts_with("The two sides of the power supply PS1 are joined elsewhere")), "{all:?}");
}

/// A relay with contacts that only go to a plug: what they switch, nobody says.
fn relay(contact: &str, plug: i32) -> Board {
    let contacts = format!("1 {contact} 0 0, 2 /OUT 0 5");
    board(&[
        part("Connector:PinHeader_1x02", "J1", "Power", (0, 0), "1 +5V 0 0, 2 GND 0 3"),
        part("Relay_THT:Relay_SPDT", "K1", "5V", (20, 0), &format!("1 +5V 0 0 A1, 2 GND 0 12 A2, 3 {contact} 20 0 11, 4 /OUT 20 12 14")),
        part("TerminalBlock:TerminalBlock_1x02", "J2", "Screw", (plug, 0), &contacts),
    ])
}

#[test]
fn contacts_of_a_relay_may_switch_the_mains() {
    let b = relay("/COM", 60);
    assert_eq!((carries(&b, "/COM"), carries(&b, "/OUT"), carries(&b, "+5V")), (MAYBE, MAYBE, Carries::Low));
    assert_eq!(texts(&b), [""; 0]);
    // The plug is right beside the one of the coil.
    let close = texts(&relay("/COM", 3));
    assert!(close[0].contains("(may be the mains)"), "{close:?}");
    // With a low voltage on it, it is only isolated.
    assert_eq!(carries(&relay("+24V", 60), "/OUT"), Carries::Low);
}

/// A project can say how much it is.
#[test]
fn a_told_voltage_counts() {
    let told = |key: &str, volts: &str| {
        let mut b = relay("/COM", 3);
        b.project.variables.push((key.to_owned(), volts.to_owned()));
        texts(&b)
    };
    assert!(told(ecad_isolation::MAINS_VOLTS, "24 V")[0].contains("isolated circuits"));
    assert!(told(ecad_isolation::MAINS_VOLTS, "400")[0].contains("It takes 8 mm"));
    let mut b = relay("+24V", 3);
    assert!(texts(&b)[0].contains("It takes 2.5 mm"), "{:?}", texts(&b));
    b.project.variables.push((ecad_isolation::ISOLATION_VOLTS.to_owned(), "24".to_owned()));
    assert_eq!(texts(&b), [""; 0]);
}

/// Half of a fast pair, and an amplifier with a line input.
#[test]
fn names_that_only_look_like_the_mains() {
    let b = board(&[
        part("Connector:Socket_1x04", "J1", "PCIE", (0, 0), "1 /TX_AC_P 0 0, 2 /TX_AC_N 0 2, 3 /LINE_OUT 0 4, 4 GND 0 6"),
        part("Resistor_SMD:R_0603", "R1", "1k", (5, 0), "1 /LINE_OUT 0 0, 2 GND 2 0"),
    ]);
    assert!(circuits(&b, &Roles::of(&b)).mains().is_none());
    assert_eq!(texts(&b), [""; 0]);
}

/// A relay on a mains board, whose contact is in the middle of the two ends of its coil.
fn lamp(between: f64) -> Board {
    let pad = |number: &str, net: &str, x: f64, y: f64| {
        format!(r#"(pad "{number}" thru_hole circle (at {x} {y}) (size 2.6 2.6) (drill 1.3) (layers "*.Cu" "*.Mask") (net "{net}") (pintype "passive"))"#)
    };
    let relay = [pad("1", "/LIVE", 0.0, 0.0), pad("2", "/COIL", 2.0, between), pad("5", "+5V", 2.0, -between), pad("3", "/LAMP", 14.0, between)];
    let relay = format!(
        r#"(footprint "Relay_THT:Relay_SPDT_SANYOU_SRD_Series_Form_C" (layer "F.Cu") (at 40 40 30) (property "Reference" "K1" (at 0 0) (layer "F.SilkS"))
        (property "Value" "SRD-05VDC-SL-C" (at 0 0) (layer "F.Fab")) {})"#,
        relay.concat()
    );
    let plug = |name: &str, at: (i32, i32), a: &str, b: &str| {
        let pads = [pad("1", a, 0.0, 0.0), pad("2", b, 0.0, 5.08)].concat();
        format!(
            r#"(footprint "TerminalBlock:TerminalBlock_1x02" (layer "F.Cu") (at {} {}) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
            (property "Value" "Screw" (at 0 0) (layer "F.Fab")) {pads})"#, at.0, at.1
        )
    };
    board(&[
        relay,
        r#"(gr_rect (start -20 -20) (end 110 70) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))"#.to_owned(),
        plug("J1", (0, 0), "/AC_L", "/AC_N"),
        plug("J2", (0, 20), "/LAMP", "/AC_N"),
        part("Fuse:Fuse_5x20", "F1", "5A", (20, 0), "1 /AC_L 0 0, 2 /LIVE 10 0"),
        part("Resistor_SMD:R_0603", "R1", "1k", (80, 0), "1 /COIL 0 0, 2 +5V 2 0"),
    ])
}

/// Slots where the way through the air is long enough, and pads that are a little smaller.
#[test]
fn pins_too_close_for_the_mains_get_room() {
    let mut b = lamp(6.0);
    assert!(texts(&b).iter().any(|t| t.starts_with("The pads of K1 itself are only 3.7")), "{:?}", texts(&b));
    let known = circuits(&b, &Roles::of(&b));
    // A fuse, a relay: both are the same wire.
    assert_eq!(known.wires.len(), 2);
    let rooms: Vec<String> = make_room(&mut b, &known).unwrap().into_iter().map(|r| r.text).collect();
    assert_eq!(rooms.len(), 3, "{rooms:?}");
    assert!(rooms[0].starts_with("Slots of ") && rooms[1].starts_with("The pads of J1 are 0.05 mm smaller"), "{rooms:?}");
    let slots = || b.footprints[0].pads.iter().filter(|p| p.kind == PadKind::Mechanical);
    assert_eq!(slots().count(), 2);
    assert!(slots().all(|p| p.drill.unwrap().size.y >= ecad_isolation::SLOT));
    assert_eq!(texts(&b), [""; 0]);
    // Nothing is left to do.
    assert_eq!(make_room(&mut b, &known).unwrap(), []);
}

/// Less than the 3 mm that it takes through the air: no slot helps.
#[test]
fn pins_that_no_slot_helps_are_told() {
    let mut b = lamp(5.0);
    let known = circuits(&b, &Roles::of(&b));
    make_room(&mut b, &known).unwrap();
    assert!(b.footprints[0].pads.iter().all(|p| p.kind != PadKind::Mechanical));
    assert!(texts(&b).iter().any(|t| t.contains("K1 itself")));
}

/// A switch with two poles opens both wires, which stay two.
#[test]
fn a_switch_with_two_poles_does_not_join_the_wires() {
    let b = board(&[
        part("TerminalBlock:TerminalBlock_1x02", "J1", "Screw", (0, 0), "1 /AC_L 0 0, 2 /AC_N 0 8"),
        part("Button_Switch_THT:SW_DPST", "SW1", "DPST", (20, 0), "1 /AC_L 0 0, 2 /L2 10 0, 3 /AC_N 0 10, 4 /N2 10 10"),
        part("TerminalBlock:TerminalBlock_1x02", "J2", "Screw", (50, 0), "1 /L2 0 0, 2 /N2 0 8"),
    ]);
    let known = circuits(&b, &Roles::of(&b));
    let id = |n: &str| NetId(b.nets.iter().position(|x| x.as_str() == n).unwrap() as u32);
    for (a, c) in [("/AC_L", "/AC_N"), ("/L2", "/N2"), ("/L2", "/AC_N")] {
        assert_eq!(known.need(id(a), id(c)).map(|n| n.kind), Some(Kind::Lines), "{a} {c}");
    }
}

#[test]
fn a_missing_fuse_and_varistor_are_told() {
    let mut all = supply(90);
    all[1] = part("Resistor_SMD:R_0603", "R9", "0", (10, 0), "1 /L 0 0, 2 /LIVE 20 0");
    let b = board(&all);
    assert!(texts(&b)[0].starts_with("No fuse opens the mains between J1"), "{:?}", texts(&b));
    assert!(ecad_isolation::hints(&b, &Roles::of(&b))[0].contains("before PS1"));
    all.push(part("Varistor:RV_Disc_D12mm", "RV1", "S10K275", (30, 20), "1 /LIVE 0 0, 2 /N 8 0"));
    let b = board(&all);
    assert_eq!(ecad_isolation::hints(&b, &Roles::of(&b)), [""; 0]);
}

/// No ground under the part that isolates, nor beside the mains on the other side of the board.
#[test]
fn copper_areas_stay_away_on_all_layers() {
    let mut all = supply(90);
    all.push(track("/LIVE", (30.0, 0.0), (40.0, 0.0)));
    all.push(r#"(gr_rect (start -10 -20) (end 110 40) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))"#.to_owned());
    all.push(
        r#"(zone (net "GND") (layer "B.Cu") (hatch edge 0.5) (connect_pads (clearance 0.25)) (min_thickness 0.25)
        (fill yes (thermal_gap 0.3) (thermal_bridge_width 0.3)) (polygon (pts (xy -10 -20) (xy 110 -20) (xy 110 40) (xy -10 40))))"#.to_owned(),
    );
    let mut b = board(&all);
    free_areas(&mut b).unwrap();
    free_areas(&mut b).unwrap();
    let names: Vec<&str> = b.zones.iter().filter(|z| z.keepout.is_some()).map(|z| z.name.as_str()).collect();
    assert_eq!(names.iter().filter(|n| **n == "isolation of PS1").count(), 1, "{names:?}");
    assert!(names.contains(&"isolation around the mains"));
    let is_free = |x: f64, y: f64| {
        let at = pt((x * 1e6) as i32, (y * 1e6) as i32);
        let around = b.zones.iter().filter(|z| z.keepout.is_some_and(|k| k.copper) && z.layers.contains(Layer::B_CU));
        around.flat_map(|z| &z.outline).any(|c| ecad_poly::ring_contains(c.points(), at))
    };
    assert!(is_free(35.0, 4.9) && is_free(55.0, 4.0) && !is_free(35.0, 15.0) && !is_free(90.0, 4.0));
}

/// What a board tries on ends up in the files next to it, along with what others wrote there.
#[test]
fn gaps_are_kept_beside_the_board() {
    let folder = std::env::temp_dir().join(format!("ecad-isolation-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("a.kicad_dru");
    std::fs::write(&file, "(version 1)\n(rule \"mine\" (constraint clearance (min 0.3mm)))\n").unwrap();
    let mut b = lamp(6.0);
    b.path = folder.join("a.kicad_pcb");
    let known = circuits(&b, &Roles::of(&b));
    let made = gaps(&b, &known);
    made.try_on(&mut b);
    let rules = ecad_rules::Rules::load(&b, &ecad_rules::NoShapes);
    assert!(rules.worst(ecad_rules::Kind::Clearance).unwrap() >= 5_000_000);
    keep(&b, &b.path).unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"mine\"") && text.contains("isolation mains to others at K1"), "{text}");
    let settings = std::fs::read_to_string(folder.join("a.kicad_pro")).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(settings.contains("isolation mains wire 1") && settings.contains("/LIVE"));
}

#[test]
fn reasons_name_the_gap_and_never_say_that_all_is_well() {
    let b = lamp(6.0);
    let why = Reasons::new(&b, &Roles::of(&b));
    let k1 = why.of_part(&b, 0);
    assert!(k1[0].says.contains("It keeps") && k1[0].says.contains("5 mm"), "{k1:?}");
    let id = |n: &str| NetId(b.nets.iter().position(|x| x.as_str() == n).unwrap() as u32);
    let live = why.of_copper(&b, id("/LIVE"), b.footprints[3].node);
    assert!(live[0].says.starts_with("It carries the mains, taken as 250 V, so it keeps 5 mm to all that people can touch"), "{live:?}");
    assert!(k1.iter().chain(&live).all(|r| !r.says.contains("safe")));
}

/// With four layers there are only 0.2 mm between the outer ones and their neighbours.
#[test]
fn thin_insulation_between_layers_is_told() {
    let four = |net: &str, layer: &str| {
        let mut all = supply(90);
        all.push(track("/LIVE", (30.0, 0.0), (40.0, 0.0)));
        all.push(track(net, (35.0, -3.0), (35.0, 3.0)).replace("F.Cu", layer));
        let text = board(&all).doc.write(Default::default());
        let text = text.replacen("(2 \"B.Cu\" signal)", "(4 \"In1.Cu\" signal) (6 \"In2.Cu\" signal) (2 \"B.Cu\" signal)", 1);
        let text = text.replacen("(2 \"B.Cu\" signal)\n", "(4 \"In1.Cu\" signal)\n(6 \"In2.Cu\" signal)\n(2 \"B.Cu\" signal)\n", usize::from(!text.contains("In1.Cu\" signal")));
        texts(&Board::parse(text).unwrap())
    };
    let near = four("+5V", "In1.Cu");
    assert!(near.iter().any(|t| t.contains("mm of insulation between /LIVE (mains) on F.Cu and +5V on In1.Cu")), "{near:?}");
    assert_eq!(four("+5V", "B.Cu"), [""; 0]);
    assert_eq!(four("/LIVE", "In1.Cu"), [""; 0]);
}
