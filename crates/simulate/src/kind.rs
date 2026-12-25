//! The kinds of models a part can have, named as in the fields `Sim.Device` and `Sim.Type`.

use crate::parameter::{Table, table};
use std::sync::LazyLock;

/// What kinds have in common in how they are written to a netlist.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Family {
    /// A part whose kind is not known.
    Unknown,
    /// A plain resistor, capacitor or inductor.
    Value,
    /// A part or source with a formula for its value.
    Formula,
    Potentiometer,
    /// Two inductors that are coupled.
    Coupling,
    Line,
    Switch,
    Source,
    /// Transistors and diodes.
    Device,
    Subcircuit,
    /// One of ngspice's code models, such as gates.
    CodeModel,
    Ibis,
    /// Text for the netlist, written by a person.
    Text,
}

#[derive(Debug)]
pub struct Kind {
    /// As in `Sim.Device`.
    pub device: &'static str,
    /// As in `Sim.Type`.
    pub subtype: &'static str,
    pub title: &'static str,
    pub family: Family,
    /// What the names of such elements start with in a netlist.
    pub letter: &'static str,
    /// The type on a `.model` line.
    pub model: &'static str,
    pub level: &'static str,
    pub version: &'static str,
    /// The function of a source over time.
    pub function: &'static str,
    /// Its section in the tables of parameters.
    section: &'static str,
}

/// The kinds of devices with their full names, in the order in which to offer them.
pub const DEVICES: [(&str, &str); 24] = [
    ("R", "Resistor"),
    ("C", "Capacitor"),
    ("L", "Inductor"),
    ("K", "Coupled inductors"),
    ("TLINE", "Transmission line"),
    ("SW", "Switch"),
    ("D", "Diode"),
    ("NPN", "NPN transistor"),
    ("PNP", "PNP transistor"),
    ("NJFET", "N-channel JFET"),
    ("PJFET", "P-channel JFET"),
    ("NMOS", "N-channel MOSFET"),
    ("PMOS", "P-channel MOSFET"),
    ("NMES", "N-channel MESFET"),
    ("PMES", "P-channel MESFET"),
    ("V", "Voltage source"),
    ("I", "Current source"),
    ("E", "Voltage source controlled by a voltage"),
    ("F", "Current source controlled by a current"),
    ("G", "Current source controlled by a voltage"),
    ("H", "Voltage source controlled by a current"),
    ("SUBCKT", "Subcircuit"),
    ("XSPICE", "Code model"),
    ("SPICE", "SPICE text"),
];

const BLANK: Kind = Kind {
    device: "",
    subtype: "",
    title: "",
    family: Family::Unknown,
    letter: "",
    model: "",
    level: "",
    version: "",
    function: "",
    section: "NONE",
};

static KINDS: LazyLock<Vec<Kind>> = LazyLock::new(all);

/// All kinds. The first one is for parts whose kind is not known.
pub fn kinds() -> &'static [Kind] {
    &KINDS
}

fn all() -> Vec<Kind> {
    let mut all = vec![BLANK];
    let mut add = |kind: Kind| all.push(kind);
    for (letter, section) in [("R", "R="), ("C", "C="), ("L", "L=")] {
        let kind = Kind { device: letter, letter, ..BLANK };
        add(Kind { title: "Ideal", family: Family::Value, section: letter, ..kind });
        add(Kind { subtype: "=", title: "Formula", family: Family::Formula, section, ..kind });
    }
    let (family, title) = (Family::Potentiometer, "Potentiometer");
    add(Kind { device: "R", subtype: "POT", title, family, letter: "A", section: "POT", ..BLANK });
    let (family, title) = (Family::Coupling, "Coupled inductors");
    add(Kind { device: "K", title, family, letter: "K", section: "K", ..BLANK });
    let line = Kind { device: "TLINE", family: Family::Line, letter: "O", model: "LTRA", ..BLANK };
    add(Kind { title: "Characteristic impedance", section: "Z0", ..line });
    add(Kind { subtype: "RLGC", title: "RLGC", section: "RLGC", ..line });
    let switch = Kind { device: "SW", family: Family::Switch, ..BLANK };
    let title = "Controlled by a voltage";
    add(Kind { subtype: "V", title, letter: "S", model: "SW", section: "SW V", ..switch });
    let title = "Controlled by a current";
    add(Kind { subtype: "I", title, letter: "W", model: "CSW", section: "SW I", ..switch });

    let device = Kind { family: Family::Device, ..BLANK };
    add(Kind { device: "D", title: "Diode", letter: "D", model: "D", section: "DIODE", ..device });
    // Subtype, title, section, level and version.
    type Row = (&'static str, &'static str, &'static str, &'static str, &'static str);
    let mut pairs =
        |devices: [&'static str; 2], letter, models: [&'static str; 2], rows: &[Row]| {
            for &(subtype, title, section, level, version) in rows {
                for (name, model) in devices.into_iter().zip(models) {
                    let kind = Kind { subtype, title, section, level, version, ..device };
                    add(Kind { device: name, letter, model, ..kind });
                }
            }
        };
    let rows = [
        ("VBIC", "VBIC", "VBIC", "4", ""),
        ("GUMMELPOON", "Gummel-Poon", "BJT", "1", ""),
        ("HICUML2", "HICUM level 2", "HICUM2", "8", ""),
    ];
    pairs(["NPN", "PNP"], "Q", ["NPN", "PNP"], &rows);
    let rows = [
        ("SHICHMANHODGES", "Shichman-Hodges", "JFET", "1", ""),
        ("PARKERSKELLERN", "Parker-Skellern", "JFET2", "2", ""),
    ];
    pairs(["NJFET", "PJFET"], "J", ["NJF", "PJF"], &rows);
    let rows = [
        ("STATZ", "Statz", "MES", "1", ""),
        ("YTTERDAL", "Ytterdal", "MESA", "2", ""),
        ("HFET1", "HFET1", "HFET1", "5", ""),
        ("HFET2", "HFET2", "HFET2", "6", ""),
    ];
    pairs(["NMES", "PMES"], "Z", ["NMF", "PMF"], &rows);
    let rows = [("VDMOS", "Power MOSFET (VDMOS)", "VDMOS", "", "")];
    pairs(["NMOS", "PMOS"], "M", ["VDMOS NCHAN", "VDMOS PCHAN"], &rows);
    let rows = [
        ("MOS1", "Classical quadratic (MOS1)", "MOS1", "1", ""),
        ("MOS2", "Grove-Frohman (MOS2)", "MOS2", "2", ""),
        ("MOS3", "MOS3", "MOS3", "3", ""),
        ("BSIM1", "BSIM1", "BSIM1", "4", ""),
        ("BSIM2", "BSIM2", "BSIM2", "5", ""),
        ("MOS6", "MOS6", "MOS6", "6", ""),
        ("BSIM3", "BSIM3", "BSIM3", "8", ""),
        ("MOS9", "MOS9", "MOS9", "9", ""),
        ("B4SOI", "BSIM4 SOI (B4SOI)", "B4SOI", "10", ""),
        ("BSIM4", "BSIM4", "BSIM4", "14", ""),
        ("B3SOIFD", "B3SOIFD (BSIM3 FD-SOI)", "B3SOIFD", "55", ""),
        ("B3SOIDD", "B3SOIDD (BSIM3 SOI)", "B3SOIDD", "56", ""),
        ("B3SOIPD", "B3SOIPD (BSIM3 PD-SOI)", "B3SOIPD", "57", ""),
        ("HISIM2", "HiSIM2", "HISIM2", "68", ""),
        ("HISIMHV1", "HiSIM_HV1", "HISIMHV1", "73", "1.2.4"),
        ("HISIMHV2", "HiSIM_HV2", "HISIMHV2", "73", "2.2.0"),
    ];
    pairs(["NMOS", "PMOS"], "M", ["NMOS", "PMOS"], &rows);

    let source = Kind { family: Family::Source, ..BLANK };
    for (device, section) in [("V", "V="), ("I", "I=")] {
        for (subtype, title, function) in [
            ("DC", "DC", "DC"),
            ("SIN", "Sine", "SIN"),
            ("PULSE", "Pulse", "PULSE"),
            ("EXP", "Exponential", "EXP"),
            ("AM", "Amplitude modulation", "AM"),
            ("SFFM", "Frequency modulation", "SFFM"),
            ("PWL", "Piecewise linear", "PWL"),
            ("WHITENOISE", "White noise", "TRNOISE"),
            ("PINKNOISE", "Pink noise (1/f)", "TRNOISE"),
            ("BURSTNOISE", "Burst noise", "TRNOISE"),
            ("RANDUNIFORM", "Random, uniform", "TRRANDOM"),
            ("RANDGAUSSIAN", "Random, Gaussian", "TRRANDOM"),
            ("RANDEXP", "Random, exponential", "TRRANDOM"),
            ("RANDPOISSON", "Random, Poisson", "TRRANDOM"),
        ] {
            let kind = Kind { device, letter: device, section: subtype, ..source };
            add(Kind { subtype, title, function, ..kind });
        }
        let formula = Kind { family: Family::Formula, letter: "B", section, ..BLANK };
        add(Kind { device, subtype: "=", title: "Formula", ..formula });
    }
    for (letter, title) in [
        ("E", "Controlled by a voltage"),
        ("G", "Controlled by a voltage"),
        ("H", "Controlled by a current"),
        ("F", "Controlled by a current"),
    ] {
        add(Kind { device: letter, title, letter, section: letter, ..source });
    }

    let (family, title) = (Family::Subcircuit, "Subcircuit");
    add(Kind { device: "SUBCKT", title, family, letter: "X", ..BLANK });
    let (family, title) = (Family::CodeModel, "Code model");
    add(Kind { device: "XSPICE", title, family, letter: "A", ..BLANK });
    for (subtype, title) in [
        ("DEVICE", "Device"),
        ("DCDRIVER", "DC driver"),
        ("RECTDRIVER", "Rectangular wave driver"),
        ("PRBSDRIVER", "Random bits driver"),
    ] {
        let family = Family::Ibis;
        add(Kind { device: "IBIS", subtype, title, family, letter: "X", ..BLANK });
    }
    let (family, title) = (Family::Text, "SPICE text");
    add(Kind { device: "SPICE", title, family, section: "SPICE", ..BLANK });
    all
}

impl Kind {
    /// Finds the kind that `Sim.Device` and `Sim.Type` name.
    pub fn of_fields(device: &str, subtype: &str) -> Option<&'static Kind> {
        let named = |k: &&Kind| k.device == device && k.subtype == subtype;
        kinds().iter().find(named).filter(|_| !device.is_empty())
    }

    /// Finds the kind of a `.model` line. Unknown ones are SPICE text.
    pub(crate) fn of_model(model: &str, level: &str, version: &str) -> &'static Kind {
        let upper = model.to_ascii_uppercase();
        let name = match upper.strip_prefix("VDMOS") {
            Some(more) if more.contains("PCHAN") => "VDMOS PCHAN",
            Some(_) => "VDMOS NCHAN",
            None => &upper,
        };
        let level = level.split('.').next().unwrap_or("");
        let fits = |k: &&Kind| {
            k.model == name && (k.level == level || level.is_empty() && k.has_usual_level())
        };
        let mut all = kinds().iter().filter(|k| !k.model.is_empty()).filter(fits);
        let first = all.clone().next();
        all.find(|k| k.version == version).or(first).unwrap_or_else(Kind::text)
    }

    /// The kind of parts that are SPICE text.
    pub(crate) fn text() -> &'static Kind {
        Kind::of_fields("SPICE", "").unwrap_or(&BLANK)
    }

    pub(crate) fn subcircuit() -> &'static Kind {
        Kind::of_fields("SUBCKT", "").unwrap_or(&BLANK)
    }

    /// Whether SPICE takes this level if none is given.
    pub(crate) fn has_usual_level(&self) -> bool {
        matches!(self.level, "" | "1")
    }

    /// Whether the field `Value` can stand for the first parameter.
    pub(crate) fn has_main_value(&self) -> bool {
        matches!(self.family, Family::Value | Family::Potentiometer)
    }

    /// Its pins and parameters.
    pub fn table(&self) -> Table {
        table(self.section, self.device)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_a_table() {
        for kind in kinds() {
            let table = kind.table();
            let bare = [Family::Unknown, Family::Subcircuit, Family::CodeModel, Family::Ibis];
            assert_eq!(table.parameters.is_empty(), bare.contains(&kind.family), "{kind:?}");
        }
        assert_eq!(kinds().len(), 1 + 6 + 2 + 2 + 2 + 1 + 6 + 4 + 8 + 34 + 30 + 4 + 7);
    }

    #[test]
    fn finds_kinds() {
        let subtype = |model, level, version| Kind::of_model(model, level, version).subtype;
        assert_eq!(subtype("nmos", "", ""), "MOS1");
        assert_eq!(subtype("NMOS", "14.0", "4.8"), "BSIM4");
        assert_eq!(subtype("pmos", "73", "2.2.0"), "HISIMHV2");
        assert_eq!(Kind::of_model("vdmos pchan", "", "").device, "PMOS");
        assert_eq!(Kind::of_model("d_inverter", "", "").family, Family::Text);
        assert!(Kind::of_fields("NPN", "").is_none());
    }
}
