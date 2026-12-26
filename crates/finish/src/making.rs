//! What makes a board dear, at the maker that most people begin with.
//!
//! Read at JLCPCB on 26 December 2026 (jlcpcb.com: "PCB Assembly Price", "PCB Assembly Capabilities"
//! and "In what cases will there be charged extra"). Prices change, so these only tell cheap boards from
//! dear ones.

use crate::facts::Facts;
use ecad_geom::{MM, Nm};

/// Setting up the machines and the stencils, for parts on one side and on both, in dollars.
const SETUP: [f64; 2] = [8.18 + 1.53, 51.12 + 16.42];
/// Boards up to this size have a special price.
const SPECIAL: f64 = 102.0;
/// Smaller holes cost extra.
const HOLE: Nm = 300_000;
/// The maker gives no single number for these. They only put the boards in an order.
const LAYERS: f64 = 10.0;
const HOLES: f64 = 10.0;
const LARGE: f64 = 15.0;
const AREA: f64 = 0.002;

/// About how dear a board is compared with others, as a number that means nothing by itself.
pub(crate) fn dearness(f: &Facts) -> f64 {
    let is = |yes: bool, cost: f64| if yes { cost } else { 0.0 };
    SETUP[usize::from(f.on_back > 0)]
        + LAYERS * (f.layers.saturating_sub(2) as f64)
        + is(f.hole.is_some_and(|h| h < HOLE), HOLES)
        + is(f.size[0].max(f.size[1]) > SPECIAL, LARGE)
        + AREA * f.area
}

/// What costs extra about a board, in words.
pub(crate) fn extras(f: &Facts) -> Vec<String> {
    let mut out = Vec::new();
    if f.on_back > 0 {
        let more = SETUP[1] - SETUP[0];
        out.push(format!("parts on both sides: about {more:.0} dollars more to set up an order"));
    }
    if f.layers > 2 {
        out.push(format!("{} copper layers instead of 2", f.layers));
    }
    if let Some(hole) = f.hole.filter(|&h| h < HOLE) {
        out.push(format!("holes of {} mm, smaller than 0.3 mm", f64::from(hole) / f64::from(MM)));
    }
    if f.size[0].max(f.size[1]) > SPECIAL {
        out.push(format!("longer than {SPECIAL:.0} mm, so without the special price for small boards"));
    }
    out
}
