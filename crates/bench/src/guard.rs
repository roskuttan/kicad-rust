//! Diodes that hold a supply down when it jumps.

use crate::Bench;
use crate::element::End;
use crate::view::View;
use ecad_board::NetId;
use ecad_roles::{Kind, NetKind};

/// What a protection diode does: from `volts` on it lets current through, against `ohms`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Guard {
    pub from: End,
    pub to: End,
    pub volts: f64,
    pub ohms: f64,
}

/// Families for surges, with the power in watts that a short one may have. Behind the name comes the
/// voltage that they are made for: `SMBJ24A`, `SMAJ5.0CA`.
const SURGE: [(&str, f64); 9] = [
    ("SMAJ", 400.0),
    ("SMBJ", 600.0),
    ("SMCJ", 1500.0),
    ("SMDJ", 3000.0),
    ("SMF", 200.0),
    ("SM6T", 600.0),
    ("P6KE", 600.0),
    ("P6SMB", 600.0),
    ("1.5KE", 1500.0),
];
/// The part of the resistance of data sheets' long surge (10/1000 µs) that is left in a short one,
/// as the diode stays cooler.
const SHORT: f64 = 0.45;
/// Small ones for the lines of a 5 V connector, as USBLC6 and its like.
const SMALL: (f64, f64) = (7.0, 1.2);

/// The voltage from which on it lets current through, and its resistance.
fn read(names: &str) -> (f64, f64) {
    let surge = SURGE.iter().find_map(|&(family, watts)| {
        let rest = &names[names.find(family)? + family.len()..];
        let is_number = |c: char| c.is_ascii_digit() || c == '.';
        let end = rest.find(|c| !is_number(c)).unwrap_or(rest.len());
        let made_for: f64 = rest[..end].parse().ok().filter(|v| (3.0..500.0).contains(v))?;
        // These are called by the voltage from which on they conduct.
        let volts = if matches!(family, "SM6T" | "P6KE" | "P6SMB" | "1.5KE") {
            made_for
        } else {
            1.17 * made_for
        };
        let volts = if made_for < 5.5 { 1.15 * volts } else { volts };
        let clamps = 1.38 * volts;
        Some((volts, SHORT * (clamps - volts) / (watts / clamps)))
    });
    surge.unwrap_or(SMALL)
}

impl Bench<'_> {
    /// The protection diodes at supplies.
    pub(crate) fn guards(&self) -> Vec<Guard> {
        let view: View = self.view();
        let mut out = Vec::new();
        let is_fed = |net: NetId| {
            view.roles.kind(net) == NetKind::Supply
                || self.inputs.iter().any(|i| self.rails.of(i.net) == self.rails.of(net))
        };
        for part in 0..self.parts.len() as u32 {
            if view.part_kind(part) != Kind::Protection || view.is_absent(part) {
                continue;
            }
            let to = view.ground(part);
            if to == End::Ground {
                continue;
            }
            let (volts, ohms) = read(&view.names(part));
            let nets =
                view.by_net(part, |r| view.kind(r) != NetKind::Ground && is_fed(view.net(r)));
            out.extend(nets.iter().map(|pads| Guard { from: End::Pad(pads[0]), to, volts, ohms }));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::read;

    /// Against data sheet DS1251 of ST: the voltage at 1 mA, and the resistance in a surge of
    /// 8/20 µs.
    #[test]
    fn reads_what_they_hold() {
        for (name, starts, wanted) in [
            ("SMAJ5.0A", 6.74, 0.036),
            ("SMAJ12CA", 14.0, 0.116),
            ("SMAJ24A", 28.1, 0.446),
            ("SMAJ58A", 67.8, 2.62),
        ] {
            let (volts, ohms) = read(name);
            assert!((volts / starts - 1.0).abs() < 0.01, "{name}: {volts}");
            assert!((ohms - wanted).abs() < 0.08 * wanted + 0.01, "{name}: {ohms}");
        }
        assert_eq!(read("USBLC6-2SC6 SOT-23-6"), super::SMALL);
    }
}
