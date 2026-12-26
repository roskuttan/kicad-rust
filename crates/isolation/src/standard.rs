//! How far apart circuits have to be, by the tables of IEC 60664-1 (insulation coordination for equipment
//! within low-voltage supply systems), which IEC 62368-1 and others build on.
//!
//! Read on 26 December 2026 in the "Regulatory Guide to Isolation Circuits" of Broadcom, chapter 4
//! (docs.broadcom.com/doc/regguidechapter4), tables 4.5.1 to 4.5.4, which repeat those of the standard.
//! Taken are pollution degree 2 (inside of homes and offices), material group III (what FR-4 is without
//! proof of more), equipment that is plugged in (overvoltage category II), and up to 2000 m above the sea.

use ecad_geom::{MM, Nm};

/// Impulse in volts, then the clearance in millimetres for basic and for reinforced insulation.
const CLEARANCE: [(f64, f64, f64); 6] =
    [(800.0, 0.2, 0.5), (1500.0, 0.5, 1.5), (2500.0, 1.5, 3.0), (4000.0, 3.0, 5.5), (6000.0, 5.5, 8.0), (8000.0, 8.0, 14.0)];
/// Working voltage, then the creepage distance in millimetres for basic insulation. Reinforced is twice that.
const CREEPAGE: [(f64, f64); 11] = [
    (100.0, 1.4), (125.0, 1.5), (160.0, 1.6), (200.0, 2.0), (250.0, 2.5), (320.0, 3.2),
    (400.0, 4.0), (500.0, 5.0), (630.0, 6.3), (800.0, 8.0), (1000.0, 10.0),
];
/// What is plugged into 230/400 V has to stand this, in volts.
const IMPULSE: f64 = 2500.0;
/// A groove narrower than this counts as if it were not there, in pollution degree 2 (IEC 60664-1, 6.8,
/// as repeated by Weidmüller, "Measurement of clearance and creepage distances").
pub const SLOT: Nm = MM;
/// Where the numbers come from, for people.
pub const SOURCE: &str = "IEC 60664-1";

/// What stands between two circuits.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Kind {
    /// Between circuits that a part isolates, while nobody told against which voltage.
    Unknown,
    /// The same, with the voltage that the project tells.
    Told,
    /// Between the wires of the mains themselves.
    Lines,
    /// One layer of protection, as towards protective earth.
    Basic,
    /// As good as two layers, towards what people can touch.
    Reinforced,
}

/// The distances for a voltage.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Need {
    pub kind: Kind,
    /// On average, as the mains are told.
    pub volts: f64,
    /// Through the air.
    pub clearance: Nm,
    /// Along the surface.
    pub creepage: Nm,
}

impl Need {
    pub fn new(kind: Kind, volts: f64) -> Need {
        let is_double = kind == Kind::Reinforced;
        let row = CLEARANCE.iter().find(|r| r.0 >= IMPULSE).unwrap_or(&CLEARANCE[2]);
        let clearance = if is_double { row.2 } else { row.1 };
        // Above the table the last row goes on in a straight line.
        let creepage = CREEPAGE.iter().find(|r| r.0 >= volts).map_or(volts / 100.0, |r| r.1);
        let creepage = if is_double { 2.0 * creepage } else { creepage };
        let nm = |mm: f64| (mm * f64::from(MM)).round() as Nm;
        Need { kind, volts, clearance: nm(clearance), creepage: nm(creepage.max(clearance)) }
    }

    /// The reason in a few words.
    pub fn why(&self) -> String {
        let volts = self.volts;
        match self.kind {
            Kind::Reinforced => format!("reinforced insulation between {volts} V and what people can touch, {SOURCE}"),
            Kind::Basic => format!("basic insulation between {volts} V and protective earth, {SOURCE}"),
            Kind::Lines => format!("{volts} V between the wires of the mains, {SOURCE}"),
            Kind::Unknown => format!("isolated circuits, taken as {volts} V, as nobody told the voltage between them; \
                 if it is less, say so with the text variable ISOLATION_VOLTS of the project; {SOURCE}"),
            Kind::Told => format!("isolated circuits with {volts} V between them, {SOURCE}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distances_are_those_of_the_table() {
        let of = |kind, volts| {
            let n = Need::new(kind, volts);
            (n.clearance, n.creepage)
        };
        assert_eq!(of(Kind::Reinforced, 250.0), (3_000_000, 5_000_000));
        assert_eq!(of(Kind::Basic, 250.0), (1_500_000, 2_500_000));
        assert_eq!(of(Kind::Reinforced, 400.0), (3_000_000, 8_000_000));
        assert_eq!(of(Kind::Reinforced, 125.0), (3_000_000, 3_000_000));
    }
}
