//! A small board on which nothing is set up.

use ecad_board::{Board, NetId};
use ecad_intent::{AmpsFrom, Bus, Doubt, Duty, Intent, MemoryKind, Source};
use ecad_roles::Roles;
use ecad_rules::{NoShapes, Rules};

fn part(lib: &str, name: &str, value: &str, pads: &[(&str, &str, &str, &str)]) -> String {
    let pads: String = pads.iter().zip(0..).map(|((number, net, function, kind), x)| format!(
        r#"(pad "{number}" smd rect (at {x} 0) (size 0.5 0.5) (layers "F.Cu") (net "{net}") (pinfunction "{function}") (pintype "{kind}"))"#
    )).collect();
    format!(
        r#"(footprint "{lib}" (layer "F.Cu") (at 10 10) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
        (property "Value" "{value}" (at 0 0) (layer "F.Fab")) {pads})"#
    )
}

fn two(lib: &str, name: &str, value: &str, a: &str, b: &str) -> String {
    part(lib, name, value, &[("1", a, "1", "passive"), ("2", b, "2", "passive")])
}

fn board(chip: &str) -> Board {
    let parts = [
        part(
            "Connector_USB:USB_C",
            "J1",
            "USB_C",
            &[
                ("A4", "VBUS", "VBUS", "passive"),
                ("A6", "/D+", "D+", "bidirectional"),
                ("A7", "/D-", "D-", "bidirectional"),
                ("A5", "Net-(J1-CC1)", "CC1", "bidirectional"),
                ("A1", "GND", "GND", "passive"),
            ],
        ),
        two("Resistor_SMD:R_0402", "R1", "27", "/D+", "Net-(U1-USB_DP)"),
        two("Resistor_SMD:R_0402", "R2", "27", "/D-", "Net-(U1-USB_DM)"),
        two("Resistor_SMD:R_0402", "R3", "5k1", "Net-(J1-CC1)", "GND"),
        two("Fuse:Fuse_1206", "F1", "500mA", "VBUS", "+5V"),
        part(
            "Package_DFN:QFN-56",
            "U1",
            chip,
            &[
                ("1", "Net-(U1-USB_DP)", "USB_DP", "bidirectional"),
                ("2", "Net-(U1-USB_DM)", "USB_DM", "bidirectional"),
                ("3", "+3V3", "IOVDD", "power_in"),
                ("4", "GND", "GND", "power_in"),
                ("5", "/FLASH_CLK", "GPIO2", "output"),
                ("6", "/SDA", "GPIO3", "bidirectional"),
                ("7", "Net-(U1-XIN)", "XIN", "input"),
                ("8", "Net-(U1-XOUT)", "XOUT", "output"),
            ],
        ),
        part(
            "Package_SO:SOIC-8",
            "U2",
            "W25Q",
            &[
                ("6", "/FLASH_CLK", "CLK", "input"),
                ("4", "GND", "GND", "power_in"),
                ("8", "+3V3", "VCC", "power_in"),
            ],
        ),
        part(
            "Package_TO_SOT_SMD:SOT-223",
            "U3",
            "AMS1117-3.3",
            &[
                ("1", "GND", "GND", "power_in"),
                ("2", "+3V3", "VO", "power_out"),
                ("3", "+5V", "VI", "power_in"),
            ],
        ),
        two("Crystal:Crystal_SMD", "Y1", "12MHz", "Net-(U1-XIN)", "Net-(U1-XOUT)"),
        two("Resistor_SMD:R_0402", "R4", "4k7", "/SDA", "+3V3"),
        two("Capacitor_SMD:C_0402", "C1", "100n", "+3V3", "GND"),
        two("Capacitor_SMD:C_0402", "C2", "10u", "+5V", "GND"),
    ];
    Board::parse(format!(r#"(kicad_pcb (version 20260206) (generator "x") {})"#, parts.concat()))
        .unwrap()
}

fn read(board: &Board) -> Intent {
    let rules = Rules::load(board, &NoShapes);
    Intent::of(board, &Roles::of(board), &rules)
}

fn id(board: &Board, name: &str) -> NetId {
    NetId(
        board.nets.iter().position(|n| n == name).unwrap_or_else(|| panic!("no net {name}")) as u32
    )
}

#[test]
fn follows_a_pair_through_resistors() {
    let board = board("USB2514");
    let intent = read(&board);
    let (p, n) = (id(&board, "Net-(U1-USB_DP)"), id(&board, "Net-(U1-USB_DM)"));
    assert_eq!(intent.net(p).partner, Some(n));
    assert!(intent.net(p).is_positive && !intent.net(n).is_positive);
    assert_eq!(intent.line(p), intent.line(id(&board, "/D+")));
    assert_eq!(intent.pairs().count(), 2);
    for net in [p, n, id(&board, "/D+"), id(&board, "/D-")] {
        let net = intent.net(net);
        assert_eq!(net.bus, Bus::Usb2);
        let wanted = net.ohms.as_ref().unwrap();
        assert_eq!((wanted.ohms.ohms, &wanted.source), (90.0, &Source::Bus(Bus::Usb2)));
    }
}

#[test]
fn knows_that_some_chips_are_slow() {
    let board = board("RP2040");
    assert_eq!(read(&board).net(id(&board, "/D+")).bus, Bus::UsbFull);
}

#[test]
fn knows_the_rest() {
    let board = board("RP2040");
    let intent = read(&board);
    let bus = |name: &str| intent.net(id(&board, name)).bus;
    assert_eq!(bus("/FLASH_CLK"), Bus::Qspi);
    assert_eq!(bus("/SDA"), Bus::Slow);
    assert_eq!(bus("Net-(U1-XIN)"), Bus::Crystal);
    assert_eq!(bus("Net-(J1-CC1)"), Bus::Slow);
    let supply = |name: &str| {
        let net = intent.net(id(&board, name));
        (net.volts, net.amps.as_ref().map(|a| a.amps))
    };
    assert_eq!(supply("+5V"), (Some(5.0), Some(0.5)));
    // The regulator could give 1 A, but the fuse before it lets less through.
    assert_eq!(supply("+3V3"), (Some(3.3), Some(0.5)));
    assert!(matches!(
        intent.net(id(&board, "+3V3")).amps.as_ref().unwrap().from,
        AmpsFrom::Regulator(_)
    ));
}

#[test]
fn what_a_fuse_lets_through_comes_back_by_the_other_wire() {
    let parts = [
        two("TerminalBlock:TerminalBlock_1x02", "J1", "230 V", "/L", "/N"),
        two("TerminalBlock:TerminalBlock_1x02", "J2", "Lamp", "/LAMP", "/N"),
        two("Fuse:Fuse_Littelfuse", "F1", "5A", "/L", "/FUSED"),
        part(
            "Relay_THT:Relay_SPDT",
            "K1",
            "SRD-05VDC",
            &[("1", "/FUSED", "", "passive"), ("2", "/COIL", "", "passive"), ("3", "/LAMP", "", "passive"), ("5", "+5V", "", "passive")],
        ),
        two("Diode_SMD:D_SOD-123", "D1", "1N4148", "/COIL", "+5V"),
        part("Package_TO_SOT_SMD:SOT-23", "Q1", "AO3400", &[("1", "/GATE", "G", "input"), ("2", "GND", "S", "passive"), ("3", "/COIL", "D", "passive")]),
    ];
    let text = parts.concat();
    let board = Board::parse(format!("(kicad_pcb (version 20260206) (generator \"x\") {text})")).unwrap();
    let intent = read(&board);
    let amps = |name: &str| intent.net(id(&board, name)).amps.as_ref().map(|a| a.amps);
    for wire in ["/L", "/FUSED", "/LAMP", "/N"] {
        assert_eq!(amps(wire), Some(5.0), "{wire}");
    }
    for quiet in ["/COIL", "+5V", "/GATE"] {
        assert_eq!(amps(quiet), None, "{quiet}");
    }
}

/// A DDR3 chip with the pins of `pin`, and a controller that says nothing about its own.
fn memory(value: &str, pin: impl Fn(&str) -> String) -> Board {
    let pins = [
        "D0", "D1", "D2", "D3", "D4", "D5", "D6", "D7", "DQS", "~{DQS}", "CK", "~{CK}", "A0", "A1", "A2", "BA0",
        "~{CS}", "~{RAS}", "~{RESET}", "ODT",
    ];
    let net = |p: &str| format!("/DDR3_{}", p.replace("~{", "").replace('}', "_N"));
    let pads: Vec<[String; 3]> = (pins.iter().enumerate())
        .map(|(i, p)| [(i + 1).to_string(), net(p), pin(&p.replacen('D', "DQ", usize::from(p.len() == 2 && p.starts_with('D'))))])
        .collect();
    let chip = |name, value, says: &dyn Fn(usize) -> String| {
        let functions: Vec<String> = (0..pads.len()).map(says).collect();
        let pads: Vec<_> = pads.iter().zip(&functions).map(|([n, net, _], f)| (&**n, &**net, &**f, "bidirectional")).collect();
        part("Package_BGA:BGA-96", name, value, &pads)
    };
    let parts = [chip("U1", value, &|i| pads[i][2].clone()), chip("U2", "FPGA", &|i| format!("IO_L{i}P"))];
    Board::parse(format!(r#"(kicad_pcb (version 20260206) (generator "x") {})"#, parts.concat())).unwrap()
}

#[test]
fn knows_a_memory_by_letters_that_are_lowered() {
    // KiCad's own symbols call their pins so.
    let lowered = |p: &str| match p.strip_prefix("DQ").filter(|n| n.parse::<u8>().is_ok()) {
        Some(n) => format!("DQ_{{{n}}}"),
        None => p.to_owned(),
    };
    let board = memory("x", lowered);
    let intent = read(&board);
    assert_eq!(intent.memories[0].kind, MemoryKind::Ddr3);
    assert_eq!(intent.memories[0].pins.iter().filter(|p| p.duty == Duty::Data).count(), 8);
    assert!(intent.doubts.is_empty());
    // Seven commands and both lines of the clock; time does not count for the reset.
    assert_eq!(intent.chains.len(), 9);
}

#[test]
fn says_so_where_a_memory_has_pins_without_names() {
    let silent = |_: &str| "IO".to_owned();
    let board = memory("MT41K256M16", silent);
    assert_eq!(read(&board).doubts, [Doubt::Chip(0, MemoryKind::Ddr3)]);
    // With a name that says nothing either, the nets still do.
    let board = memory("x", silent);
    let doubts = read(&board).doubts;
    assert!(matches!(&doubts[..], [Doubt::Nets(_, 20, parts)] if parts == &[0, 1]), "{doubts:?}");
}
