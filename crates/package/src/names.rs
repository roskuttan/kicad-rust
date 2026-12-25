//! What a pin does and where it belongs, by its name.

use crate::pins::{Kind, Side};
use std::collections::HashMap;
use std::sync::LazyLock;

/// Learned from the parts of KiCad's libraries by `examples/learn.rs`: name, kind and side.
static LEARNED: LazyLock<HashMap<&str, (Kind, Option<Side>)>> = LazyLock::new(|| {
    let line = |l: &'static str| {
        let mut words = l.split(' ');
        let (name, kind, side) = (words.next()?, words.next()?, words.next()?);
        let side = match side {
            "L" => Some(Side::Left),
            "R" => Some(Side::Right),
            "T" => Some(Side::Top),
            "B" => Some(Side::Bottom),
            _ => None,
        };
        Some((name, (Kind::of_file(kind)?, side)))
    };
    include_str!("../data/pin-names.txt").lines().filter_map(line).collect()
});

/// The name without signs for "active when low", in capitals, with `#` for every number:
/// `~{CS1}` becomes `CS#`.
pub fn plain_pin_name(name: &str) -> String {
    let name = name.replace("~{", "").replace('}', "");
    let name = name.trim_start_matches('/').trim_end_matches(['#', '*']);
    let mut chars = name.chars();
    let is_low = chars.next() == Some('n') && chars.next().is_some_and(|c| c.is_ascii_uppercase());
    let name = if is_low { &name[1..] } else { name };
    let mut out = String::new();
    for c in name.chars() {
        if !c.is_ascii_digit() {
            out.extend(c.to_uppercase());
        } else if !out.ends_with('#') {
            out.push('#');
        }
    }
    out
}

/// A name the way KiCad writes it, with a line over what is active when low.
pub(crate) fn with_line_over(name: &str) -> String {
    let is_name = |n: &str| {
        n.len() > 1 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !n.contains("~{")
    };
    let after = |sign: &str| name.strip_prefix(sign).filter(|n| is_name(n));
    let low = after("/").or_else(|| after("!")).or_else(|| after("~")).or_else(|| {
        let n = after("n")?;
        n.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_').then_some(n)
    });
    let low = low.or_else(|| name.strip_suffix(['#', '*']).filter(|n| is_name(n)));
    low.map_or(name.to_owned(), |n| format!("~{{{n}}}"))
}

fn is_ground(plain: &str) -> bool {
    let first = plain.split(['_', '/', '(', ' ']).next().unwrap_or(plain);
    first.contains("GND")
        || ["VSS", "VEE", "EP", "EPAD", "PAD", "V-", "GROUND", "EXPOSED", "POWERPAD", "THERMAL"]
            .contains(&first)
        || first.starts_with("VSS")
}

/// The kind and, where there is a usual one, the side.
pub(crate) fn guess(name: &str) -> Option<(Kind, Option<Side>)> {
    let plain = plain_pin_name(name);
    if ["NC", "N/C", "N.C.", "DNC", "NC#", "NO CONNECT", "DNU"].contains(&plain.as_str()) {
        return Some((Kind::NoConnect, None));
    }
    if let Some(known) = LEARNED.get(plain.as_str()) {
        return Some(*known);
    }
    if is_ground(&plain) {
        return Some((Kind::PowerIn, Some(Side::Bottom)));
    }
    let starts = |all: &[&str]| all.iter().any(|s| plain.starts_with(s));
    if starts(&["VCC", "VDD", "AVDD", "DVDD", "AVCC", "DVCC", "VBAT", "VIN", "VSUP", "PVIN"])
        || plain == "V+"
    {
        return Some((Kind::PowerIn, Some(Side::Top)));
    }
    // The part before or after `_` often says it: `SPI1_MISO`, `EN_BUCK`.
    let mut parts = plain.split('_').filter(|p| p.len() > 1);
    let mut by_part = || parts.find_map(|p| LEARNED.get(p).copied());
    if plain.contains('_') {
        return by_part();
    }
    None
}

/// The side for a pin about which only the kind is known.
pub(crate) fn side_of(name: &str, kind: Kind) -> Option<Side> {
    match kind {
        Kind::PowerIn if is_ground(&plain_pin_name(name)) => Some(Side::Bottom),
        Kind::PowerIn => Some(Side::Top),
        Kind::Input => Some(Side::Left),
        Kind::Output | Kind::PowerOut | Kind::OpenCollector | Kind::OpenEmitter => {
            Some(Side::Right)
        }
        _ => None,
    }
}
