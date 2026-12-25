//! What an engineer knows about pins from their names alone: which part belongs there and why.

use crate::around::{Far, alike, plain};
use crate::view::{Chip, Kind, Pin};
use ecad_schematic::PinKind;

#[derive(Clone, PartialEq, Debug)]
pub struct Rule {
    pub kind: Kind,
    pub far: Far,
    /// The usual value, if there is one.
    pub value: Option<f64>,
    /// How often this holds, roughly, before anything was counted.
    pub holds: f64,
    pub why: &'static str,
    /// The right value depends on this chip, so its datasheet has to say it.
    pub ask: bool,
}

fn rule(kind: Kind, far: Far, value: f64, holds: f64, why: &'static str) -> Rule {
    Rule { kind, far, value: (value > 0.0).then_some(value), holds, why, ask: false }
}

fn asks(kind: Kind, far: Far, value: f64, holds: f64, why: &'static str) -> Rule {
    Rule { ask: true, ..rule(kind, far, value, holds, why) }
}

/// The name in its shortest form, without the marks for "active low" and without a bus in front.
pub(crate) fn short(name: &str) -> String {
    let p = plain(name);
    let p = p.strip_suffix("_N").or_else(|| p.strip_suffix("_B")).unwrap_or(&p);
    p.trim_matches(|c| matches!(c, '/' | '#' | '!' | '*')).to_owned()
}

const RESETS: [&str; 16] = [
    "RESET", "RST", "NRST", "NRESET", "RESETN", "RESETB", "RSTN", "MCLR", "RUN", "CHIP_PU", "POR",
    "SRST", "NRES", "RES", "PRESET", "RSTIN",
];
pub(crate) const FEEDBACKS: [&str; 6] = ["FB", "ADJ", "VFB", "VADJ", "FEEDBACK", "ADJUST"];
pub(crate) const SWITCHES: [&str; 10] =
    ["SW", "LX", "PH", "PHASE", "SWN", "LX1", "SW1", "L", "L1", "VSW"];
const BOOTSTRAPS: [&str; 9] =
    ["BOOT", "BST", "CBOOT", "VBST", "CB", "BS", "BOOST", "BOOT1", "BTST"];
pub(crate) const OUTPUTS: [&str; 9] =
    ["VOUT", "OUT", "VO", "+VOUT", "+VO", "OUTPUT", "VOUT1", "OUT1", "V_{OUT}"];

/// Pins that belong together, first and second.
const PAIRS: [(&str, &str); 9] = [
    ("C1+", "C1-"),
    ("C2+", "C2-"),
    ("CAP+", "CAP-"),
    ("CP", "CN"),
    ("CPH", "CPL"),
    ("CP1", "CP2"),
    ("C+", "C-"),
    ("CANH", "CANL"),
    ("VB", "VS"),
];

/// For a pin that a crystal can be on: what its name has in common with the other one, and
/// whether it is the second of the two.
fn clock(chip: &str, name: &str) -> Option<(String, bool)> {
    let name = name.to_uppercase();
    if ["STM32", "GD32", "AT32", "CH32", "APM32"].iter().any(|f| chip.starts_with(f)) {
        for port in ["PC14", "PC15", "PH0", "PH1"] {
            if name.split(|c: char| !c.is_ascii_alphanumeric()).any(|t| t == port) {
                return Some((port[..2].to_owned(), port.ends_with(['5', '1'])));
            }
        }
    }
    // The smaller packages of this family have the main crystal on two pins of a port. The
    // larger ones have pins of their own for it.
    let is_small =
        |c: &str| c.starts_with("STM32F10") && c[8..].starts_with(|c| "0123".contains(c));
    if is_small(chip) && chip[9..].starts_with(['T', 'C', 'R']) && ["PD0", "PD1"].contains(&&*name)
    {
        return Some(("PD".to_owned(), name == "PD1"));
    }
    let is_clock = |t: &&str| {
        ["XTAL", "XTL", "XTA", "XTB", "XOSC", "OSC", "XIN", "XOUT", "XC1", "XC2"]
            .iter()
            .any(|c| t.contains(c))
            || ["XI", "XO", "XL1", "XL2", "X1", "X2", "XI32", "XO32"].contains(t)
    };
    let token = name.split(['/', '(', ')', ' ', '-', '{', '}']).find(is_clock)?;
    for (first, second) in [("IN", "OUT"), ("I", "O"), ("P", "N"), ("1", "2"), ("A", "B")] {
        // The mark is at the end, or in front of a number: `XIN32`.
        let place = |mark: &str| {
            let end = token.trim_end_matches("32");
            let end = if end.ends_with(mark) { end } else { token };
            end.strip_suffix(mark).map(|stem| format!("{stem}~{}", &token[end.len()..]))
        };
        if let Some(stem) = place(second) {
            return Some((stem, true));
        }
        if let Some(stem) = place(first) {
            return Some((stem, false));
        }
    }
    None
}

/// The other pin of a crystal.
pub fn clock_mate(chip: &Chip, pin: &Pin) -> Option<usize> {
    let own = clock(&chip.name, &pin.name)?;
    chip.pins
        .iter()
        .position(|p| clock(&chip.name, &p.name).is_some_and(|c| c.0 == own.0 && c.1 != own.1))
}

pub fn rules(chip: &Chip, pin: &Pin) -> Vec<Rule> {
    use Far::{Ground, Signal, Supply};
    use Kind::{Capacitor, Crystal, Diode, Inductor, Resistor};
    let name = short(&pin.name);
    let n = name.as_str();
    let has = |names: &[&str]| chip.pins.iter().find(|p| names.contains(&short(&p.name).as_str()));
    let to = |p: &Pin| Far::Pin(alike(&plain(&p.name)));
    let connector = is_connector(chip);
    let mut out = Vec::new();

    if RESETS.contains(&n) && !connector && pin.kind != PinKind::Output {
        out.push(rule(
            Resistor,
            Supply,
            1e4,
            0.6,
            "keeps the chip out of reset while nothing pulls this pin down",
        ));
        out.push(rule(
            Capacitor,
            Ground,
            1e-7,
            0.4,
            "holds reset for a moment at power-up and swallows spikes",
        ));
    }
    if ["EN", "CE", "SHDN", "ENABLE", "NSHDN", "ON/OFF", "EN/UVLO", "STBY", "CHIP_EN"].contains(&n)
    {
        out.push(rule(
            Resistor,
            Supply,
            1e5,
            0.4,
            "switches the chip on by itself; an open enable pin is undefined",
        ));
        out.push(rule(
            Resistor,
            Ground,
            1e5,
            0.2,
            "keeps the chip off until something switches it on",
        ));
    }
    let switch = has(&SWITCHES);
    if BOOTSTRAPS.contains(&n)
        && let Some(s) = switch.filter(|s| s.number != pin.number)
    {
        out.push(rule(Capacitor, to(s), 1e-7, 0.9, "feeds the driver of the upper switch"));
    }
    if ["BOOT0", "BOOT", "BOOT1"].contains(&n) && switch.is_none() {
        out.push(rule(
            Resistor,
            Ground,
            1e4,
            0.7,
            "makes the chip start its own program and not the loader",
        ));
    }
    if ["SDA", "SCL", "SMBDAT", "SMBCLK", "SMBDATA", "I2C_SDA", "I2C_SCL"]
        .contains(&alike(n).trim_end_matches('#'))
    {
        let holds = if connector { 0.3 } else { 0.6 };
        out.push(rule(
            Resistor,
            Supply,
            4.7e3,
            holds,
            "I2C parts only pull down, so each line needs one pull-up",
        ));
    }
    let tells = [
        "INT", "IRQ", "ALERT", "PG", "PGOOD", "FAULT", "NFAULT", "NINT", "POK", "PWRGD", "FLT",
        "INTA", "INTB",
    ];
    let open = matches!(pin.kind, PinKind::OpenCollector);
    if open || (tells.contains(&n) && !connector) {
        let holds = if open { 0.6 } else { 0.4 };
        out.push(rule(
            Resistor,
            Supply,
            1e4,
            holds,
            "this output only pulls down, so something has to pull it up",
        ));
    }
    if ["CC1", "CC2", "CC"].contains(&n) && connector {
        out.push(rule(
            Resistor,
            Ground,
            5.1e3,
            0.85,
            "tells a USB-C source to switch its 5 V on; each CC pin needs its own",
        ));
    }
    for (a, b) in PAIRS {
        let other = if n == a { b } else { a };
        let Some(other) = has(&[other]).filter(|_| n == a || n == b) else { continue };
        if a == "CANH" {
            out.push(rule(
                Resistor,
                to(other),
                120.0,
                0.5,
                "ends the bus, only on the two outermost boards",
            ));
        } else {
            out.push(asks(
                Capacitor,
                to(other),
                1e-7,
                0.85,
                "carries charge from one pin to the other",
            ));
        }
    }
    if let Some(other) = clock_mate(chip, pin) {
        let other = &chip.pins[other];
        // 32 is in the names of pins for the slow clock that keeps the time.
        let slow =
            n.contains("32") || n.contains("RTC") || n.contains("TOSC") || n.starts_with("PC1");
        let (hertz, farads) = if slow { (32768.0, 1e-11) } else { (0.0, 1.8e-11) };
        let why = if slow {
            "the clock that keeps the time"
        } else {
            "the main clock; the datasheet names the frequency"
        };
        let holds = if connector { 0.05 } else { 0.7 };
        out.push(Rule { ask: !slow, ..rule(Crystal, to(other), hertz, holds, why) });
        out.push(asks(
            Capacitor,
            Ground,
            farads,
            holds,
            "loads the crystal: twice its load capacitance less the few pF of the tracks",
        ));
    }
    if ["A", "B"].contains(&n)
        && has(&["DE"]).is_some()
        && let Some(o) = has(&[if n == "A" { "B" } else { "A" }])
    {
        out.push(rule(
            Resistor,
            to(o),
            120.0,
            0.6,
            "ends the bus, only on the two outermost boards",
        ));
    }
    if ["VREF", "REF", "AREF", "VREF+", "VREFP", "REFP", "REFIN", "REFOUT", "VREFA", "VREFIN"]
        .contains(&n)
    {
        out.push(rule(Capacitor, Ground, 1e-7, 0.6, "keeps the reference quiet"));
    }
    if [
        "VCAP", "VCAP1", "VCAP2", "CAP", "VCORE", "VDDCORE", "VREGOUT", "REGOUT", "DCAP",
        "REGCAPA", "REGCAPD", "VREG", "3V3OUT", "V3", "UCAP", "VDD1V8", "INTVCC", "VCC_INT",
        "DECOUPL", "VUSB",
    ]
    .contains(&n)
    {
        out.push(asks(
            Capacitor,
            Ground,
            1e-6,
            0.85,
            "the regulator inside the chip needs it to be stable",
        ));
    }
    if ["BYP", "BYPASS", "NR", "BP", "NR/SS", "NOISE"].contains(&n) {
        out.push(asks(
            Capacitor,
            Ground,
            1e-8,
            0.75,
            "takes noise out of the reference inside the chip",
        ));
    }
    if ["SS", "CSS", "SS/TR", "SOFTSTART", "TR/SS"].contains(&n)
        && (switch.is_some() || has(&FEEDBACKS).is_some())
    {
        out.push(asks(Capacitor, Ground, 1e-8, 0.75, "sets how slowly the output comes up"));
    }
    if ["COMP", "VC", "ITH"].contains(&n) && (switch.is_some() || has(&FEEDBACKS).is_some()) {
        out.push(asks(Capacitor, Ground, 1e-10, 0.4, "keeps the control loop from swinging"));
        out.push(asks(Resistor, Signal, 1e4, 0.6, "keeps the control loop from swinging"));
    }
    if FEEDBACKS.contains(&n) {
        out.push(asks(
            Resistor,
            Ground,
            1e4,
            0.75,
            "the lower half of the divider that sets the output voltage",
        ));
        out.push(asks(
            Resistor,
            Supply,
            0.0,
            0.7,
            "the upper half of the divider that sets the output voltage",
        ));
        if let Some(o) = has(&OUTPUTS) {
            out.push(asks(
                Resistor,
                to(o),
                0.0,
                0.5,
                "the upper half of the divider that sets the output voltage",
            ));
        }
    }
    if SWITCHES[..9].contains(&n)
        && (has(&BOOTSTRAPS).is_some() || has(&FEEDBACKS).is_some() || has(&OUTPUTS).is_some())
    {
        out.push(asks(
            Inductor,
            Supply,
            0.0,
            0.7,
            "the coil of the converter; its size follows from voltages, current and frequency",
        ));
        out.push(asks(
            Inductor,
            Signal,
            0.0,
            0.2,
            "the coil of the converter; its size follows from voltages, current and frequency",
        ));
        out.push(rule(
            Diode,
            Ground,
            0.0,
            0.2,
            "carries the coil's current while the switch is off, if the chip has no lower switch",
        ));
    }
    if [
        "RSET", "ISET", "REXT", "RBIAS", "IREF", "PROG", "ILIM", "RT", "ROSC", "RREF", "R_EXT",
        "ILIMIT", "RT/CLK", "RCLAMP", "RBIAS1", "ISENS", "SET", "R-EXT", "RESREF", "USB_REXT",
        "EXRES", "RSN",
    ]
    .contains(&n)
    {
        out.push(asks(
            Resistor,
            Ground,
            0.0,
            0.8,
            "sets a current, limit or frequency; the datasheet has the formula",
        ));
    }
    if ["CS", "SS", "NCS", "CSN", "CS0", "SCS", "NSS"].contains(&n)
        && !connector
        && switch.is_none()
        && has(&FEEDBACKS).is_none()
    {
        out.push(rule(
            Resistor,
            Supply,
            1e4,
            0.25,
            "keeps the chip off the bus until the controller has started",
        ));
    }
    if ["WP", "HOLD", "IO2", "IO3", "WP/IO2", "HOLD/IO3", "HOLD/RESET", "HOLD/RST"].contains(&n)
        && has(&["CS", "~{CS}"]).is_some()
        && chip.pins.len() < 12
    {
        out.push(rule(
            Resistor,
            Supply,
            1e4,
            0.4,
            "an open hold or write-protect pin can stop the memory",
        ));
    }
    if ["CMD", "DAT0", "DAT1", "DAT2", "DAT3/CD", "DAT3", "CD/DAT3"].contains(&n) && connector {
        out.push(rule(
            Resistor,
            Supply,
            4.7e4,
            0.4,
            "the lines of an SD card must not float while no card is in",
        ));
    }
    if ["CV", "CONT", "CTRL"].contains(&n) && has(&["THR", "THRES", "TR", "TRIG"]).is_some() {
        out.push(rule(
            Capacitor,
            Ground,
            1e-8,
            0.75,
            "keeps noise on the supply from shifting the timer's thresholds",
        ));
    }
    if ["TCT", "RCT", "CT", "TXCT", "RXCT"].contains(&n)
        && has(&["TD+", "TX+", "TXP", "RD+", "TD1+"]).is_some()
    {
        out.push(rule(
            Capacitor,
            Ground,
            1e-7,
            0.8,
            "gives noise on the network cable a way to ground",
        ));
    }
    let usb = [
        "D+", "D-", "DP", "DM", "USB_DP", "USB_DM", "USB_D+", "USB_D-", "USBDP", "USBDM", "UD+",
        "UD-",
    ];
    if usb.contains(&n) && !connector {
        out.push(asks(
            Resistor,
            Signal,
            27.0,
            0.25,
            "matches the driver to the cable; many chips have it inside",
        ));
    }
    if ["HO", "LO", "HG", "LG", "HIN_G", "GATE", "DRV", "UGATE", "LGATE"].contains(&n) {
        out.push(asks(
            Resistor,
            Signal,
            10.0,
            0.4,
            "slows the edge of the gate so that it does not ring",
        ));
    }
    if ["HB", "BOOT"].contains(&n)
        && let Some(o) = has(&["HS", "VS"])
    {
        out.push(rule(Capacitor, to(o), 1e-7, 0.85, "feeds the driver of the upper switch"));
    }
    if ["SHIELD", "SH", "SHLD", "S1"].contains(&n) && connector {
        out.push(rule(Resistor, Ground, 1e6, 0.2, "drains charge from the shield"));
        out.push(rule(
            Capacitor,
            Ground,
            1e-8,
            0.2,
            "lets fast noise pass from the shield to ground",
        ));
    }
    if ["-", "-IN", "IN-", "INV"].contains(&alike(n).trim_matches('#')) && chip.pins.len() <= 14 {
        let output = chip.pins.iter().find(|p| p.kind == PinKind::Output);
        if let Some(o) = output {
            out.push(asks(Resistor, to(o), 1e4, 0.5, "feeds the output back, which sets the gain"));
            out.push(asks(Resistor, Signal, 1e4, 0.4, "sets the gain together with the feedback"));
        }
    }
    out
}

pub fn is_connector(chip: &Chip) -> bool {
    ["J", "P", "CN", "USB", "CON", "X"].iter().any(|l| {
        chip.reference
            .strip_prefix(l)
            .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit() || c == '?'))
    })
}

/// Whether the chip makes a supply out of another one.
pub fn is_regulator(chip: &Chip) -> bool {
    let has = |names: &[&str]| chip.pins.iter().any(|p| names.contains(&short(&p.name).as_str()));
    has(&["VIN", "IN", "VI", "PVIN", "VIN1", "INPUT"])
        && (has(&OUTPUTS) || has(&FEEDBACKS) || has(&SWITCHES[..9]))
}
