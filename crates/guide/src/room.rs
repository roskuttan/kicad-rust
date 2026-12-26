//! Whether a capacitor or resistor of some value exists in the size that was chosen for it.
//!
//! The numbers are the largest that makers list, or more, so that a part that can be bought is never
//! called too small. Ceramic ones: catalogues of Samsung (August 2024, December 2025) and Murata's
//! news of 2024 and 2025. Cans: the series NRSS of NIC, an ordinary one for 85 °C.

use crate::tip::{Basis, Fix, Level, Tip};
use ecad_roles::value::number;
use ecad_schematic::{Component, Design};

/// More tips of one kind than this say the same thing over and over.
const MOST: usize = 200;

/// Sizes of ceramic capacitors, with the most microfarads there are at all, and at 6.3 V.
const CERAMIC: [(&str, &str, f64, f64); 9] = [
    ("01005", "0402", 1.0, 1.0),
    ("0201", "0603", 10.0, 4.7),
    ("0402", "1005", 47.0, 27.0),
    ("0603", "1608", 100.0, 47.0),
    ("0805", "2012", 100.0, 100.0),
    ("1206", "3216", 220.0, 220.0),
    ("1210", "3225", 330.0, 220.0),
    ("1812", "4532", 470.0, 330.0),
    ("2220", "5750", 1000.0, 470.0),
];
/// Up to here they are easy to buy and to solder.
const LAST_CERAMIC: &str = "1210";

/// Volts of the columns below.
const VOLTS: [f64; 8] = [6.3, 10.0, 16.0, 25.0, 35.0, 50.0, 63.0, 100.0];
/// Cans with legs, by their width, with the usual distance of the legs, and the most microfarads.
const CANS: [(&str, &str, [f64; 8]); 7] = [
    ("5.0", "2.00", [220.0, 220.0, 100.0, 47.0, 47.0, 33.0, 22.0, 4.7]),
    ("6.3", "2.50", [470.0, 470.0, 220.0, 150.0, 100.0, 47.0, 47.0, 10.0]),
    ("8.0", "3.50", [1000.0, 470.0, 470.0, 330.0, 220.0, 100.0, 100.0, 33.0]),
    ("10.0", "5.00", [3300.0, 2200.0, 1000.0, 1000.0, 470.0, 470.0, 330.0, 100.0]),
    ("12.5", "5.00", [6800.0, 4700.0, 3300.0, 2200.0, 1000.0, 1000.0, 470.0, 330.0]),
    ("16.0", "7.50", [15e3, 10e3, 6800.0, 4700.0, 3300.0, 2200.0, 1000.0, 470.0]),
    ("18.0", "7.50", [15e3, 15e3, 10e3, 6800.0, 4700.0, 3300.0, 2200.0, 470.0]),
];
/// Newer series put about this much more into the same can.
const DENSER: f64 = 2.5;
/// Taken for a can when nobody says the voltage: enough for 12 V.
const USUAL_VOLTS: f64 = 16.0;

/// Sizes of resistors, with the watts that ordinary ones take, and special ones.
const RESISTORS: [(&str, &str, f64, f64); 8] = [
    ("0201", "0603", 0.05, 0.1),
    ("0402", "1005", 0.063, 0.25),
    ("0603", "1608", 0.1, 0.4),
    ("0805", "2012", 0.125, 0.66),
    ("1206", "3216", 0.25, 1.0),
    ("1210", "3225", 0.5, 2.0),
    ("2010", "5025", 0.75, 3.0),
    ("2512", "6332", 1.0, 5.0),
];
/// The same for those with legs.
const AXIAL: [(&str, f64, f64); 5] = [
    ("DIN0204", 0.25, 0.6),
    ("DIN0207", 0.25, 1.0),
    ("DIN0309", 0.5, 2.0),
    ("DIN0411", 1.0, 3.0),
    ("DIN0414", 2.0, 4.0),
];

/// That no part of this value is made in this size.
#[derive(Clone, PartialEq, Debug)]
pub struct TooSmall {
    /// What it should hold or take, such as `1000 µF`.
    pub wants: String,
    /// What the size gives, in a sentence.
    pub says: String,
    /// The smallest usual footprint that is large enough, if one like it is.
    pub larger: Option<String>,
}

/// Looks whether something with this value can be had for a footprint. `fields` may tell its voltage
/// or power. Gives `None` if it can, or if nobody knows.
pub fn too_small(value: &str, fields: &[(String, String)], footprint: &str) -> Option<TooSmall> {
    look(value, fields, footprint, false)
}

/// A larger footprint, if a common part of this value needs one. Unlike [`too_small`] it doesn't
/// count on special series.
pub fn common_size(value: &str, fields: &[(String, String)], footprint: &str) -> Option<String> {
    look(value, fields, footprint, true)?.larger
}

fn look(
    value: &str,
    fields: &[(String, String)],
    footprint: &str,
    common: bool,
) -> Option<TooSmall> {
    let (library, name) = footprint.split_once(':').unwrap_or(("", footprint));
    let rated = |unit: char, names: &[&str]| {
        let told = fields.iter().filter(|f| names.iter().any(|n| f.0.eq_ignore_ascii_case(n)));
        rating(value, unit).or_else(|| told.into_iter().find_map(|f| rating(&f.1, unit)))
    };
    let volts = || rated('V', &["Voltage", "Rated Voltage", "Voltage Rating", "Voltage Rated"]);
    if let Some(size) = name.strip_prefix("C_") {
        return ceramic(microfarads(value)?, volts(), size, library);
    }
    if let Some(can) = name.strip_prefix("CP_Radial_D").or(name.strip_prefix("C_Radial_D")) {
        return round_can(microfarads(value)?, volts(), can.split("mm").next()?, library, common);
    }
    if let Some(can) = name.strip_prefix("CP_Elec_") {
        let found = round_can(microfarads(value)?, volts(), can.split('x').next()?, "", common)?;
        return Some(TooSmall { larger: None, ..found });
    }
    let size = name.strip_prefix("R_")?;
    let watts = rated('W', &["Power", "Power Rating", "Rated Power", "Wattage"])?;
    resistor(watts, size, library, common)
}

fn ceramic(wants: f64, volts: Option<f64>, size: &str, library: &str) -> Option<TooSmall> {
    let at = CERAMIC.iter().position(|s| size.starts_with(&format!("{}_{}Metric", s.0, s.1)))?;
    let most = |s: &(&str, &str, f64, f64)| match volts.filter(|v| *v > 6.3) {
        Some(v) => s.3 * 6.3 / v,
        None => s.2,
    };
    let own = most(&CERAMIC[at]);
    if wants <= own * 1.01 {
        return None;
    }
    let under = volts.map_or(String::new(), |v| format!(" for {v} V"));
    let mut says =
        format!("Ceramic capacitors of size {} end at about {}{under}.", CERAMIC[at].0, said(own));
    // One that is easy to get: with some room at a voltage, and else for 6.3 V.
    let is_easy = |s: &&(&str, &str, f64, f64)| match volts.filter(|v| *v > 6.3) {
        Some(_) => 2.0 * wants <= most(s),
        None => wants <= s.3,
    };
    let last = CERAMIC.iter().position(|s| s.0 == LAST_CERAMIC)?;
    let to = CERAMIC.get(at + 1..=last).and_then(|all| all.iter().find(is_easy));
    if to.is_none() {
        says += " Take one in a can, \"Capacitor +\", and mind its + side.";
    }
    let larger = to.filter(|_| library == "Capacitor_SMD").map(|s| {
        let pads = match s.0 {
            _ if !size.contains("HandSolder") => "",
            "0603" => "_Pad1.08x0.95mm_HandSolder",
            "0805" => "_Pad1.18x1.45mm_HandSolder",
            "1206" => "_Pad1.33x1.80mm_HandSolder",
            "1210" => "_Pad1.33x2.70mm_HandSolder",
            _ => "",
        };
        format!("{library}:C_{}_{}Metric{pads}", s.0, s.1)
    });
    Some(TooSmall { wants: said(wants), says, larger })
}

fn round_can(
    wants: f64,
    volts: Option<f64>,
    wide: &str,
    library: &str,
    common: bool,
) -> Option<TooSmall> {
    let own: f64 = wide.parse().ok()?;
    let width = |c: &(&str, &str, [f64; 8])| c.0.parse::<f64>().unwrap_or(0.0);
    // Those between two widths count as the wider one.
    let at = CANS.iter().position(|c| own <= width(c) + 0.01)?;
    let column = |v: f64| VOLTS.iter().position(|have| v <= have + 0.01);
    let least = column(volts.unwrap_or(0.0))?;
    let usual = column(volts.unwrap_or(USUAL_VOLTS))?;
    let most = if common { CANS[at].2[usual] } else { CANS[at].2[least] * DENSER };
    if wants <= most {
        return None;
    }
    let says = format!(
        "Its footprint is for a can {} mm wide. Common ones hold up to {}{}.",
        wide.trim_end_matches(".0"),
        said(CANS[at].2[least]),
        volts.map_or(String::new(), |v| format!(" at {v} V"))
    );
    let to = CANS[at + 1..].iter().find(|c| wants <= c.2[usual]);
    let to = to.filter(|_| library == "Capacitor_THT");
    let larger = to.map(|c| format!("{library}:CP_Radial_D{}mm_P{}mm", c.0, c.1));
    Some(TooSmall { wants: said(wants), says, larger })
}

fn resistor(watts: f64, size: &str, library: &str, common: bool) -> Option<TooSmall> {
    let says = |name: &str, usual: f64, most: f64| {
        format!(
            "Resistors of size {name} take {usual} W, special ones up to {most} W. Above that they burn."
        )
    };
    let wants = format!("{watts} W");
    if let Some(a) = AXIAL.iter().find(|a| size.starts_with(&format!("Axial_{}", a.0))) {
        let found = TooSmall { wants, says: says(a.0, a.1, a.2), larger: None };
        return (watts > a.2 * 1.01).then_some(found);
    }
    let at = RESISTORS.iter().position(|s| size.starts_with(&format!("{}_{}Metric", s.0, s.1)))?;
    let (name, _, usual, most) = RESISTORS[at];
    if watts <= if common { usual } else { most } * 1.01 {
        return None;
    }
    let to = RESISTORS[at + 1..].iter().find(|s| watts <= s.2 * 1.01);
    let to = to.filter(|_| library == "Resistor_SMD" && !size.contains("HandSolder"));
    let larger = to.map(|s| format!("{library}:R_{}_{}Metric", s.0, s.1));
    Some(TooSmall { wants, says: says(name, usual, most), larger })
}

/// `4u7`, `100nF`, `22uF/25V`. A bare number says nothing, as old drawings mean microfarads.
fn microfarads(value: &str) -> Option<f64> {
    let letter = value.chars().find(|c| c.is_alphabetic())?;
    if !"pPnNuUµμm".contains(letter) {
        return None;
    }
    number(value).map(|v| v * 1e6).filter(|v| *v > 0.0)
}

/// Volts or watts in a text: `22uF/25V`, `6V3`, `10R 1/4W`, `100mW`.
fn rating(text: &str, unit: char) -> Option<f64> {
    let text = text.to_uppercase();
    let is_part = |c: char| c.is_ascii_digit() || c == '.' || c == '/';
    let mut from = 0;
    while let Some(at) = text[from..].find(unit).map(|i| from + i) {
        from = at + unit.len_utf8();
        let after: String = text[from..].chars().take_while(char::is_ascii_digit).collect();
        if text[from + after.len()..].starts_with(char::is_alphabetic)
            && !text[from..].starts_with("DC")
        {
            continue;
        }
        let before = text[..at].trim_end();
        let (before, scale) = match before.strip_suffix('M') {
            Some(b) if unit == 'W' => (b.trim_end(), 1e-3),
            _ => (before, 1.0),
        };
        let words = before.trim_end_matches(is_part);
        let mut own = &before[words.len()..];
        if let Some(rest) = own.strip_prefix('/') {
            own = rest;
        } else if words.ends_with(char::is_alphabetic) {
            // `4K7V` is no voltage.
            continue;
        }
        let found = match own.rsplit_once('/') {
            // A part of a watt, or a slash between two things.
            Some((a, b)) => match (a.parse::<f64>(), b.parse::<f64>()) {
                (Ok(a), Ok(b)) if a <= 3.0 && b > a && unit == 'W' => Some(a / b),
                (_, Ok(b)) => Some(b),
                _ => None,
            },
            None => match after.as_str() {
                "" => own.parse().ok(),
                more => format!("{own}.{more}").parse().ok(),
            },
        };
        if let Some(v) = found.filter(|v| *v > 0.0) {
            return Some(v * scale);
        }
    }
    None
}

fn said(microfarads: f64) -> String {
    let short = |v: f64| {
        let text = if v < 10.0 { format!("{v:.1}") } else { format!("{v:.0}") };
        text.strip_suffix(".0").map(str::to_owned).unwrap_or(text)
    };
    match microfarads {
        v if v < 0.1 => format!("{} nF", short(v * 1e3)),
        v => format!("{} µF", short(v)),
    }
}

pub(crate) fn tips(design: &Design, components: &[Component]) -> Vec<Tip> {
    let tip = |c: &Component| {
        let found = too_small(&c.value, &c.fields, &c.footprint)?;
        let sheet = design.parts[c.part].sheet;
        let page = design.sheets[sheet].page;
        let on_page = c.parts.iter().map(|&p| &design.parts[p]);
        let on_page = on_page.filter(|p| design.sheets[p.sheet].page == page);
        let nodes: Vec<_> = on_page.map(|p| design.symbol(p).node).collect();
        let title = format!("{} is too small for {}", c.reference, found.wants);
        let mut tip = Tip::new("too-small", Level::Advice, title)
            .says(found.says)
            .basis(Basis::RuleOfThumb)
            .lesson("footprint")
            .about(nodes.iter().copied())
            .on_sheet(sheet);
        if let Some(to) = found.larger {
            let label = format!("Take {}", short_name(&to));
            tip = tip.fix(Fix::page(&label, page, move |e| {
                nodes.iter().try_for_each(|n| e.set_field(*n, "Footprint", &to).map(drop))
            }));
        }
        Some(tip)
    };
    components.iter().filter(|c| !c.dnp).filter_map(tip).take(MOST).collect()
}

/// The size alone: `0805`, or `10 mm`.
fn short_name(footprint: &str) -> String {
    let name = footprint.rsplit(':').next().unwrap_or(footprint);
    match name.strip_prefix("CP_Radial_D").and_then(|n| n.split("mm").next()) {
        Some(wide) => format!("{} mm", wide.trim_end_matches(".0")),
        None => name.split('_').nth(1).unwrap_or(name).to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(value: &str, footprint: &str) -> Option<TooSmall> {
        too_small(value, &[], footprint)
    }

    fn larger(value: &str, footprint: &str) -> Option<String> {
        of(value, footprint).expect(value).larger
    }

    const C0805: &str = "Capacitor_SMD:C_0805_2012Metric";
    const R0805: &str = "Resistor_SMD:R_0805_2012Metric";
    const CAN: &str = "Capacitor_THT:CP_Radial_D5.0mm_P2.50mm";

    #[test]
    fn what_can_be_bought_is_fine() {
        let c = |size: &str| format!("Capacitor_SMD:C_{size}Metric");
        for (value, size) in [
            ("100n", "0402_1005"),
            ("47uF", "0402_1005"),
            ("100uF 2.5V", "0603_1608"),
            ("22uF/6.3V", "0402_1005"),
            ("4.7uF 25V", "0402_1005"),
            ("10u 25V", "0603_1608"),
            ("4u7 50V", "0603_1608"),
            ("22uF 25V", "0805_2012"),
            ("10uF 50V", "0805_2012"),
            ("1uF 100V", "0805_2012"),
            ("220u", "1206_3216"),
            ("10uF 100V", "1210_3225"),
        ] {
            assert_eq!(of(value, &c(size)), None, "{value} {size}");
        }
        for value in ["330u 6.3V", "220uF 10V", "100u 25V", "470u", "10"] {
            assert_eq!(of(value, CAN), None, "{value}");
        }
        for value in ["10k", "0R1 0.5W", "10R 1/4W", "4k7 100mW", "1W"] {
            assert!(of(value, R0805).is_none() || value == "1W", "{value}");
        }
        // Nobody knows what these are.
        for value in ["0.1", "DNP", "C", "10", "1000"] {
            assert_eq!(of(value, C0805), None, "{value}");
        }
        assert_eq!(of("1000u", "Mine:Special"), None);
    }

    #[test]
    fn what_nobody_makes_gets_a_size_that_fits() {
        assert_eq!(larger("100u", "Capacitor_SMD:C_0402_1005Metric").unwrap(), C0805);
        assert_eq!(larger("10uF/25V", "Capacitor_SMD:C_0402_1005Metric").unwrap(), C0805);
        let by_hand = "Capacitor_SMD:C_0603_1608Metric_Pad1.08x0.95mm_HandSolder";
        let to = larger("22u 25V", by_hand).unwrap();
        assert_eq!(to, "Capacitor_SMD:C_1206_3216Metric_Pad1.33x1.80mm_HandSolder");
        // No ceramic one holds that.
        let found = of("1000uF", C0805).unwrap();
        assert_eq!((found.wants.as_str(), &found.larger), ("1000 µF", &None));
        assert!(found.says.contains("Capacitor +"), "{}", found.says);

        assert_eq!(larger("1000u", CAN).unwrap(), "Capacitor_THT:CP_Radial_D10.0mm_P5.00mm");
        assert_eq!(larger("470uF 35V", CAN).unwrap(), "Capacitor_THT:CP_Radial_D10.0mm_P5.00mm");
        assert_eq!(larger("1W", R0805).unwrap(), "Resistor_SMD:R_2512_6332Metric");
        assert_eq!(larger("10R 5W", R0805), None);
        let told = [("Voltage".to_owned(), "50V".to_owned())];
        assert!(too_small("47u", &told, C0805).is_some());
        // One in a library of its own is only told.
        assert_eq!(larger("1000u", "Mine:C_0603_1608Metric"), None);
    }

    #[test]
    fn a_common_part_wants_more_room_than_a_special_one() {
        let of = |value: &str, footprint: &str| common_size(value, &[], footprint);
        assert_eq!(of("470u", CAN).unwrap(), "Capacitor_THT:CP_Radial_D8.0mm_P3.50mm");
        assert_eq!(of("100u", CAN), None);
        assert_eq!(of("10R 1/4W", R0805).unwrap(), "Resistor_SMD:R_1206_3216Metric");
        assert_eq!(of("10k", R0805), None);
        assert_eq!(of("100n", C0805), None);
        assert_eq!(of("220u", C0805).unwrap(), "Capacitor_SMD:C_1206_3216Metric");
    }

    #[test]
    fn reads_volts_and_watts() {
        for (text, unit, v) in [
            ("22uF/25V", 'V', 25.0),
            ("10u 6V3", 'V', 6.3),
            ("100nF 16VDC", 'V', 16.0),
            ("CC0402_100NF_16V_10%", 'V', 16.0),
            ("10R 1/4W", 'W', 0.25),
            ("10R/2W", 'W', 2.0),
            ("4k7 100mW", 'W', 0.1),
            ("0.1R 0.5 W", 'W', 0.5),
        ] {
            assert_eq!(rating(text, unit), Some(v), "{text}");
        }
        assert_eq!(rating("AVX", 'V'), None);
        assert_eq!(rating("BZV55", 'V'), None);
        assert_eq!(rating("3k3", 'W'), None);
    }
}
