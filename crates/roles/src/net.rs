//! What kind of net a name stands for.

use ecad_sexpr::markup::{level, unescape};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum NetKind {
    /// Pads without a net, or alone on theirs.
    None,
    Ground,
    /// Brings power to parts. The return is a ground.
    Supply,
    Signal,
}

impl NetKind {
    /// What a name alone tells, or `None` if it could be anything.
    pub fn of_name(name: &str) -> Option<NetKind> {
        if is_ground(name) {
            Some(NetKind::Ground)
        } else {
            is_supply(name).then_some(NetKind::Supply)
        }
    }
}

/// The name without the sheets it is on, in capitals. Names that KiCad made up from a pin, such as
/// `Net-(U1-FB)`, say nothing.
fn own_name(name: &str) -> Option<String> {
    let name = unescape(&level(name));
    let made_up = ["Net-(", "unconnected-(", "/Net-("].iter().any(|p| name.starts_with(p));
    (!made_up).then(|| name.rsplit('/').next().unwrap_or("").to_uppercase())
}

/// Words that make the name of a supply one of a signal about it.
const ABOUT: [&str; 31] = [
    "EN", "ENA", "ENABLE", "DET", "DETECT", "SENSE", "SNS", "PG", "PGOOD", "GOOD", "FAULT", "FLT", "OC",
    "OK", "ON", "OFF", "LED", "CTRL", "CTL", "MON", "MEAS", "ADC", "FB", "SEL", "ALERT", "PHASE", "LX",
    "BOOT", "BST", "SCL", "SDA",
];

const SUPPLIES: [&str; 28] = [
    "VCC", "VDD", "VBUS", "VBAT", "VIN", "VOUT", "VSYS", "VEE", "VPP", "VDDA", "VDDIO", "VCCIO", "VCORE",
    "AVDD", "DVDD", "AVCC", "DVCC", "VMOT", "VREG", "VLDO", "PWR", "POWER", "VAA", "VS", "VM", "VUSB", "VDDQ",
    "VTT",
];

fn words(name: &str) -> impl Iterator<Item = &str> {
    name.split(|c: char| !c.is_ascii_alphanumeric() && c != '+' && c != '.').filter(|w| !w.is_empty())
}

/// `+3V3`, `5V`, `1.8V`, `-12V`, `3V3A`.
fn is_voltage(word: &str) -> bool {
    let word = word.trim_start_matches(['+', '-']);
    let digits = word.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
    if digits.len() == word.len() {
        return false;
    }
    let Some(rest) = digits.strip_prefix('V') else { return false };
    let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    rest.len() <= 3 && rest.chars().all(|c| c.is_ascii_alphabetic())
}

fn is_supply_word(word: &str) -> bool {
    let bare = word.trim_start_matches('+').trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    is_voltage(word) || SUPPLIES.contains(&word) || SUPPLIES.contains(&bare)
}

/// Besides everything with `GND`.
const GROUNDS: [&str; 9] = ["VSS", "VSSA", "0V", "EARTH", "CHASSIS", "GROUND", "SHIELD", "SHLD", "SH"];

pub(crate) fn is_ground(name: &str) -> bool {
    // The ground of a simulator. On a sheet it could be bit 0 of something.
    if name == "0" {
        return true;
    }
    let Some(name) = own_name(name) else { return false };
    words(&name).any(|w| w.contains("GND") || GROUNDS.contains(&w))
        && !words(&name).any(|w| ABOUT.contains(&w))
}

pub(crate) fn is_supply(name: &str) -> bool {
    let Some(name) = own_name(name) else { return false };
    if words(&name).any(|w| ABOUT.contains(&w)) {
        return false;
    }
    // `+BATT` or `-15V`: only supplies start with a sign, but pairs of signals end with one.
    let signed = name.starts_with('+') && name.len() > 1;
    signed || words(&name).any(is_supply_word)
}

/// Whether the name says that the net is a signal, whatever is on it.
pub(crate) fn is_about_supply(name: &str) -> bool {
    own_name(name).is_some_and(|n| words(&n).any(|w| ABOUT.contains(&w)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_supplies_from_signals() {
        for name in ["+3V3", "+5V_PI", "VBUS", "/Power/VCC", "3V3", "+1.8V", "VDD_IO", "HDMI_+5V", "+BATT", "VCC5", "-12V", "M2_3V3", "/RP2040/DVDD", "V_{DD}", "DDR_VTT"] {
            assert!(is_supply(name) && !is_ground(name), "{name}");
        }
        for name in ["0", "GND", "/AGND", "PGND_1", "GNDA", "VSS"] {
            assert!(is_ground(name) && !is_supply(name), "{name}");
        }
        for name in ["USB_D+", "VBUS_EN", "+5V_DET", "/SDA", "Net-(U1-VCC)", "V", "PWR_LED", "D-", "VBUS_SENSE", "CC1", "3D"] {
            assert!(!is_supply(name) && !is_ground(name), "{name}");
        }
    }
}
