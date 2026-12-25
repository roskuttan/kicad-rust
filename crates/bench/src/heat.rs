//! How warm parts get, by their packages.

use crate::view::View;
use ecad_roles::Kind;

/// The power that a resistor may turn into heat, by its size.
pub fn resistor_watts(name: &str) -> Option<f64> {
    const SIZES: [(&str, f64); 14] = [
        ("0201", 0.05),
        ("0402", 0.0625),
        ("0603", 0.1),
        ("0805", 0.125),
        ("1206", 0.25),
        ("1210", 0.5),
        ("1812", 0.75),
        ("2010", 0.5),
        ("2512", 1.0),
        ("DIN0204", 0.25),
        ("DIN0207", 0.25),
        ("DIN0309", 0.5),
        ("DIN0411", 1.0),
        ("AXIAL", 0.25),
    ];
    // `R_0603_1608Metric`: the size in inches comes first.
    let name = name.to_uppercase();
    let found = SIZES.iter().filter_map(|&(size, watts)| Some((name.find(size)?, watts)));
    found.min_by_key(|f| f.0).map(|f| f.1)
}

/// How many degrees a part gets warmer than the air for each watt.
pub fn rise(view: &View, part: u32) -> f64 {
    let lib = view.footprint(part).lib_id.to_uppercase();
    let name = lib.rsplit(':').next().unwrap_or("");
    let kind = view.part_kind(part);
    if kind == Kind::Resistor {
        // They may be used in full up to 70 °C, and get 155 °C warm then.
        return 85.0 / resistor_watts(name).unwrap_or(0.1);
    }
    // The first that fits counts, so the special ones stand before the general ones.
    const PACKAGES: [(&str, f64); 39] = [
        ("TO-220", 62.0),
        ("TO-247", 40.0),
        ("TO-263", 45.0),
        ("D2PAK", 45.0),
        ("TO-252", 60.0),
        ("DPAK", 60.0),
        ("SOT-223", 90.0),
        ("SOT-89", 120.0),
        ("TO-92", 160.0),
        ("TSOT", 170.0),
        ("SOT-23-5", 190.0),
        ("SOT-23-6", 180.0),
        ("SOT-23-8", 160.0),
        ("SOT-25", 190.0),
        ("SOT-583", 110.0),
        ("SOT-563", 200.0),
        ("SOT-23", 300.0),
        ("SC-70", 330.0),
        ("SOT-353", 330.0),
        ("SOT-363", 330.0),
        ("SOT-323", 330.0),
        ("SOD-123", 250.0),
        ("SOD-323", 350.0),
        ("SOD-523", 500.0),
        ("SMA", 110.0),
        ("SMB", 90.0),
        ("SMC", 60.0),
        ("DO-41", 100.0),
        ("DO-201", 60.0),
        ("DO-35", 300.0),
        ("HTSSOP", 45.0),
        ("HSOP", 45.0),
        ("TSSOP", 110.0),
        ("MSOP", 160.0),
        ("SSOP", 110.0),
        ("QFP", 50.0),
        ("DIP", 90.0),
        ("WROOM", 40.0),
        ("WROVER", 40.0),
    ];
    let has_pad = name.contains("1EP") || name.contains("EXPOSED");
    if name.contains("SO") && name.contains("IC") {
        return if has_pad { 45.0 } else { 120.0 };
    }
    if let Some(p) = PACKAGES.iter().find(|p| name.contains(p.0)) {
        return p.1;
    }
    let pins = view.by_number(part).len();
    if name.contains("BGA") {
        return match pins {
            0..=100 => 40.0,
            101..=400 => 22.0,
            _ => 12.0,
        };
    }
    let is_flat = ["QFN", "DFN", "SON", "LGA", "QFNHR"].iter().any(|n| name.contains(n));
    match kind {
        _ if is_flat && pins > 16 => 35.0,
        _ if is_flat => 70.0,
        Kind::Led => 300.0,
        Kind::Chip | Kind::Regulator if pins > 40 => 35.0,
        Kind::Chip | Kind::Regulator => 80.0,
        Kind::Diode | Kind::Transistor => 200.0,
        Kind::Connector => 5.0,
        _ => 80.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_sizes() {
        assert_eq!(resistor_watts("R_0603_1608Metric"), Some(0.1));
        assert_eq!(resistor_watts("R_0402_1005Metric"), Some(0.0625));
        assert_eq!(resistor_watts("R_2512_6332Metric"), Some(1.0));
        assert_eq!(resistor_watts("R_Axial_DIN0207_L6.3mm"), Some(0.25));
        assert_eq!(resistor_watts("Something"), None);
    }
}
