//! Smaller packages for resistors and capacitors, where they do the same.

use crate::facts::watts;
use ecad_board::Board;
use ecad_library::Libraries;
use ecad_roles::Roles;
use ecad_schematic::{Audience, Component, Design, Nets};
use std::collections::HashMap;

/// A part that got a smaller package.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Swap {
    pub reference: String,
    pub from: String,
    pub to: String,
}

/// Packages from small to large, as they are called in inches and in millimetres. Machines of the
/// cheap offers place nothing smaller than the first.
const SIZES: [(&str, &str); 5] =
    [("0402", "1005"), ("0603", "1608"), ("0805", "2012"), ("1206", "3216"), ("1210", "3225")];
/// What a resistor in the smallest package may take, in watts. It is made for twice that.
const LEAST_WATTS: f64 = 0.03;
/// The most farads that are common in the first packages, for 10 V and more.
const FARADS: [f64; 2] = [1.01e-7, 1.01e-6];
/// Words that ask for something special, for which the package matters.
const SPECIAL: [&str; 8] = ["V", "W", "C0G", "COG", "NP0", "SHUNT", "FUSE", "SAFETY"];

/// The heat of each part, to know which resistors may get smaller.
pub(crate) struct Heat(HashMap<String, f64>);

impl Heat {
    pub(crate) fn of(board: &Board, roles: &Roles) -> Heat {
        Heat(watts(board, roles).unwrap_or_default().into_iter().collect())
    }
}

/// Whether [`shrink`] would change anything.
pub(crate) fn can_shrink(design: &Design, libraries: &Libraries, heat: &Heat) -> bool {
    let components = design.components(&Nets::new(design), Audience::Board);
    components.iter().any(|c| smaller(c, heat).is_some_and(|to| libraries.footprint(&to).is_ok()))
}

/// Gives resistors and capacitors the smallest package that is common for their value and their heat.
pub(crate) fn shrink(components: &mut [Component], libraries: &Libraries, heat: &Heat) -> Vec<Swap> {
    let mut out = Vec::new();
    for c in components {
        let Some(to) = smaller(c, heat).filter(|to| libraries.footprint(to).is_ok()) else { continue };
        let from = std::mem::replace(&mut c.footprint, to.clone());
        c.fields.iter_mut().filter(|f| f.0 == "Footprint").for_each(|f| f.1.clone_from(&to));
        out.push(Swap { reference: c.reference.clone(), from, to });
    }
    out
}

fn smaller(c: &Component, heat: &Heat) -> Option<String> {
    let (library, name) = c.footprint.split_once(':')?;
    let is_special = |text: &str| {
        let words = text.split(|c: char| !(c.is_alphanumeric() || c == '.' || c == '/'));
        words.map(str::to_uppercase).any(|w| {
            let number = w.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '/');
            SPECIAL.contains(&number) || SPECIAL.contains(&w.as_str())
        })
    };
    let told = c.fields.iter().filter(|f| ["Voltage", "Power", "Rating", "Tolerance", "Dielectric"].contains(&f.0.as_str()));
    if is_special(&c.value) || told.into_iter().any(|f| is_special(&f.1)) {
        return None;
    }
    let least = match name.split_once('_')?.0 {
        "R" => usize::from(*heat.0.get(&c.reference)? > LEAST_WATTS) * SIZES.len(),
        "C" => {
            let farads = farads(&c.value)?;
            FARADS.iter().position(|&most| farads <= most)?
        }
        _ => return None,
    };
    let is = |s: &(&str, &str)| name.contains(&format!("_{}_{}Metric", s.0, s.1));
    let now = SIZES.iter().position(is)?;
    let to = SIZES.get(least).filter(|_| least < now)?;
    let kind = name.split('_').next()?;
    Some(format!("{library}:{kind}_{}_{}Metric", to.0, to.1))
}

/// `100n`, `4u7`, `0.1uF`, `22pF`.
fn farads(value: &str) -> Option<f64> {
    let value = value.split([' ', '/', ',']).next()?.trim_end_matches(['F', 'f']);
    let at = value.find(|c: char| !(c.is_ascii_digit() || c == '.'))?;
    let mut rest = value[at..].chars();
    let factor = match rest.next()? {
        'p' => 1e-12,
        'n' => 1e-9,
        'u' | 'µ' | 'μ' => 1e-6,
        'm' => 1e-3,
        _ => return None,
    };
    let after = rest.as_str();
    let number = if after.is_empty() { value[..at].to_owned() } else { format!("{}.{after}", &value[..at]) };
    Some(number.parse::<f64>().ok()? * factor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_farads() {
        for (text, value) in [("100n", 1e-7), ("4u7", 4.7e-6), ("0.1uF", 1e-7), ("22pF", 2.2e-11), ("10µF", 1e-5)] {
            assert!((farads(text).unwrap() / value - 1.0).abs() < 1e-9, "{text}");
        }
        assert!(farads("DNP").is_none() && farads("10k").is_none());
    }
}
