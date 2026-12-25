//! Follows one signal through a whole design and draws it on a page of its own: its source on
//! the left, the parts in its way in a row, and everything else it reaches below each other. A
//! large design spreads such a signal over many sheets, where nobody can see it at once.
//!
//! The page is a normal schematic. So it can be drawn, printed, opened in KiCad and checked like
//! any other. As every branch has a row of its own, wires never cross.

mod draw;
mod find;

pub use find::{Branch, End, Gap, Net, Pin, Series, Shunt, Signal, find};

use ecad_schematic::{Design, Nets};

/// A signal on a page of its own.
#[derive(Clone, Debug)]
pub struct Trace {
    /// It has one sheet.
    pub design: Design,
    /// For each symbol on that sheet, the part in `Design::parts` of the real design.
    pub parts: Vec<usize>,
    /// What is on it. A pair of signals gives two.
    pub signals: Vec<Signal>,
}

/// Follows the net at `net` in [`Nets::all`], and the other half of its pair if it has one. `None`
/// for supplies and grounds, which go nearly everywhere, and for buses.
pub fn trace(design: &Design, nets: &Nets, net: usize) -> Option<Trace> {
    let first = find(design, nets, net)?;
    let seen: Vec<usize> = first.nets.iter().map(|n| n.net).collect();
    let partner = first.nets.iter().find_map(|n| find::partner(nets, n.net));
    let second = partner.filter(|p| !seen.contains(p)).and_then(|p| find(design, nets, p));
    let mut signals = vec![first];
    signals.extend(second);
    let (design, parts) = draw::draw(design, nets, &signals);
    Some(Trace { design, parts, signals })
}
