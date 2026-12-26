//! What kind of part a footprint is.

use ecad_board::{Footprint, PadKind};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    Resistor,
    Capacitor,
    Inductor,
    /// A bead or filter in a line.
    Ferrite,
    Diode,
    Led,
    /// Leads surges at a connector to ground.
    Protection,
    Transistor,
    Crystal,
    /// Any other part with a function of its own: controllers, memories, modules.
    Chip,
    /// A chip that makes one supply from another.
    Regulator,
    Connector,
    /// A button or switch that people reach for.
    Switch,
    Fuse,
    Transformer,
    Relay,
    Battery,
    /// Joined or cut with a drop of solder.
    Jumper,
    NetTie,
    /// Any part with only one pin, also a stitching via.
    TestPoint,
    MountingHole,
    Fiducial,
    /// Has no pads: a logo or a text.
    Graphic,
}

impl Kind {
    /// Resistors, capacitors and the like, which go where the parts around them need them.
    pub fn is_passive(self) -> bool {
        use Kind::*;
        matches!(self, Resistor | Capacitor | Inductor | Ferrite | Diode | Protection | Fuse)
    }

    /// Whether it is a chip that needs a supply.
    pub fn is_chip(self) -> bool {
        matches!(self, Kind::Chip | Kind::Regulator)
    }

    /// Whether its place follows from the case around the board rather than from the circuit.
    pub fn is_mechanical(self) -> bool {
        matches!(self, Kind::MountingHole | Kind::Fiducial | Kind::Graphic)
    }
}

fn contains(text: &str, words: &[&str]) -> bool {
    words.iter().any(|w| text.contains(w))
}

/// The letters a reference starts with.
fn prefix(reference: &str) -> &str {
    let end = reference.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(reference.len());
    &reference[..end]
}

const PROTECTION: [&str; 20] = [
    "TVS", "ESD", "RCLAMP", "PUSB3", "TPD", "USBLC", "PRTR", "SP05", "SRV05", "PESD", "SMBJ", "SMAJ",
    "SMF", "SMCJ", "SMDJ", "SM6T", "P6KE", "P6SMB", "1.5KE", "VARISTOR",
];

/// Goes by the footprint's library and name, then by the reference and the value. `has_names`: whether
/// pins have names rather than only numbers.
///
/// Whether a chip is a regulator depends on its nets, which this does not know.
pub(crate) fn kind_of(f: &Footprint, has_names: bool) -> Kind {
    let library = f.lib_id.to_uppercase();
    let (group, name) = library.split_once(':').unwrap_or(("", &library));
    let value = f.value().to_uppercase();
    let reference = f.reference().to_uppercase();
    let letters = prefix(&reference);
    let electric = f.pads.iter().filter(|p| p.kind != PadKind::Mechanical && !p.number.is_empty());
    let mut numbers: Vec<&str> = electric.map(|p| p.number.as_str()).collect();
    numbers.sort_unstable();
    numbers.dedup();
    let pins = numbers.len();

    if f.pads.is_empty() {
        return Kind::Graphic;
    }
    if contains(name, &["FIDUCIAL"]) || matches!(letters, "FID" | "FM" | "FD") {
        return Kind::Fiducial;
    }
    let hole = contains(name, &["MOUNTINGHOLE", "MOUNTING_HOLE", "MOUNTHOLE", "STANDOFF", "HOLE_"]);
    if (hole && pins <= 2) || pins == 0 || (pins == 1 && matches!(letters, "H" | "MH" | "MT" | "MP" | "HOLE")) {
        return Kind::MountingHole;
    }
    if contains(name, &["TESTPOINT", "TEST_POINT"]) || (letters == "TP" && pins == 1) {
        return Kind::TestPoint;
    }
    if contains(name, &["NETTIE", "NET_TIE"]) || (letters == "NT" && pins <= 4) {
        return Kind::NetTie;
    }
    if contains(name, &["SOLDERJUMPER", "SOLDER_JUMPER"]) || (matches!(letters, "JP" | "SJ") && pins <= 4) {
        return Kind::Jumper;
    }
    let guards = pins <= 12 && (contains(&value, &PROTECTION) || contains(name, &["D_TVS", "VARISTOR"]));
    if guards && !matches!(letters, "J" | "P" | "R" | "C") {
        return Kind::Protection;
    }
    let from_group = match group {
        _ if group.starts_with("RESISTOR") => Some(Kind::Resistor),
        _ if group.starts_with("CAPACITOR") => Some(Kind::Capacitor),
        _ if group.starts_with("INDUCTOR") => Some(if letters == "FB" { Kind::Ferrite } else { Kind::Inductor }),
        _ if group.starts_with("LED") => Some(Kind::Led),
        _ if group.starts_with("DIODE") => Some(Kind::Diode),
        _ if group.starts_with("CRYSTAL") => Some(Kind::Crystal),
        _ if group.starts_with("CONNECTOR") || group.starts_with("TERMINALBLOCK") => Some(Kind::Connector),
        _ if group.starts_with("BUTTON") => Some(Kind::Switch),
        _ if group.starts_with("FUSE") => Some(Kind::Fuse),
        _ if group.starts_with("RELAY") => Some(Kind::Relay),
        _ if group.starts_with("TRANSFORMER") => Some(Kind::Transformer),
        _ if group.starts_with("BATTERY") => Some(Kind::Battery),
        _ => None,
    };
    if let Some(kind) = from_group {
        return kind;
    }
    let crystal = contains(name, &["CRYSTAL", "XTAL", "RESONATOR"]) || contains(&value, &["MHZ", "KHZ"]);
    match letters {
        // Oscillators have a supply pin, but want to be as near to their chip as crystals do.
        "Y" | "X" | "XT" | "XTAL" | "Q" | "U" if crystal && (2..=8).contains(&pins) => Kind::Crystal,
        "R" | "RV" | "RN" | "RP" | "RA" | "RT" | "TH" | "NTC" | "POT" | "VR" if pins <= 20 => Kind::Resistor,
        "C" | "CP" | "CA" | "CN" | "CE" | "CV" if pins <= 3 || contains(name, &["CAP", "C_"]) => Kind::Capacitor,
        "L" if pins <= 4 => Kind::Inductor,
        "FB" | "FL" | "FER" | "BLM" | "EMI" => Kind::Ferrite,
        "LED" => Kind::Led,
        "D" | "CR" | "DZ" | "ZD" if contains(name, &["LED"]) || contains(&value, &["LED"]) => Kind::Led,
        "D" if contains(&value, &["RED", "GREEN", "BLUE", "YELLOW", "WHITE", "ORANGE", "AMBER"]) => Kind::Led,
        "D" | "CR" | "DZ" | "ZD" | "TVS" if pins <= 12 => Kind::Diode,
        "Q" | "T" | "TR" | "M" if pins <= 9 && contains(name, &["SOT", "TO", "SC", "DFN", "SON", "FET", "DPAK"]) => {
            Kind::Transistor
        }
        "Q" => Kind::Transistor,
        "T" | "TR" => Kind::Transformer,
        "Y" | "XTAL" => Kind::Crystal,
        "F" | "PTC" => Kind::Fuse,
        "K" | "RL" | "RLY" => Kind::Relay,
        "BT" | "BAT" | "BATT" => Kind::Battery,
        "SW" | "S" | "BTN" | "PB" | "KEY" => Kind::Switch,
        "J" | "P" | "CN" | "CON" | "CONN" | "X" | "USB" | "HDR" | "JST" | "PL" | "TB" | "SK" | "ANT" | "AE" => {
            Kind::Connector
        }
        _ if contains(name, &["CONN", "HEADER", "JST", "USB_", "USB-", "RJ45", "MOLEX", "HIROSE", "COMPUTE-MODULE", "SODIMM"]) => {
            Kind::Connector
        }
        _ if contains(name, &["LED"]) => Kind::Led,
        // Copies in libraries of one's own keep the names that KiCad gives.
        _ if name.starts_with("R_") && pins == 2 => Kind::Resistor,
        _ if name.starts_with("C_") && pins == 2 => Kind::Capacitor,
        _ if pins == 1 => Kind::TestPoint,
        _ if letters.contains("SW") || contains(name, &["SWITCH", "BUTTON", "SW_PUSH", "SW_SP", "SW_DIP"]) => {
            Kind::Switch
        }
        _ if !has_names && pins > 2 => Kind::Connector,
        _ => Kind::Chip,
    }
}
