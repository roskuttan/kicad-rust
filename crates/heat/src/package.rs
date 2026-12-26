//! How warmth gets out of parts, by their packages.
//!
//! The numbers are chosen so that parts on the boards that makers measure on (JESD51-7, EN 140400)
//! get as warm as their data sheets say. Parts in the same package differ by up to a third.

use ecad_board::{Footprint, Layer, PadKind};
use ecad_geom::{MM, Rect};
use std::collections::BTreeMap;

/// Ways out of a part, in degrees for each watt.
#[derive(Clone, PartialEq, Debug)]
pub struct Paths {
    /// Through all leads together.
    pub leads: f64,
    /// Through a large pad under the part or a tab, with the places of these pads.
    pub bed: Option<(f64, Vec<usize>)>,
    /// To the air. Flat parts have none, as the board under them loses warmth as if they weren't
    /// there.
    pub air: Option<f64>,
}

/// Pads that are much larger than the others, as they are made for warmth.
fn bed(f: &Footprint) -> Option<(f64, Vec<usize>)> {
    let mut by_number: BTreeMap<&str, (f64, Vec<usize>)> = BTreeMap::new();
    for (i, p) in f.pads.iter().enumerate() {
        let is_copper = p.layers.iter().any(|l| l.is_copper());
        if p.kind == PadKind::Smd && is_copper && !p.number.is_empty() {
            let size = p.stack.on(f.side).size;
            let own = by_number.entry(&p.number).or_default();
            own.0 += f64::from(size.x) / f64::from(MM) * f64::from(size.y) / f64::from(MM);
            own.1.push(i);
        }
    }
    if by_number.len() < 3 {
        return None;
    }
    let mut sizes: Vec<f64> = by_number.values().map(|p| p.0).collect();
    sizes.sort_by(f64::total_cmp);
    let usual = sizes[(sizes.len() - 1) / 2];
    let largest = by_number.into_values().max_by(|a, b| a.0.total_cmp(&b.0))?;
    (largest.0 >= 3.5 * usual && largest.0 > 0.8).then_some(largest)
}

/// What a kind of package has: a part of its name, and the way through its leads.
const LEADS: [(&str, f64); 45] = [
    // Resistors, from the film to the solder.
    ("R_0201", 130.0),
    ("R_0402", 90.0),
    ("R_0603", 63.0),
    ("R_0805", 38.0),
    ("R_1206", 32.0),
    ("R_1210", 26.0),
    ("R_1812", 24.0),
    ("R_2010", 24.0),
    ("R_2512", 20.0),
    ("MICROMELF", 50.0),
    ("MINIMELF", 46.0),
    ("MELF", 26.0),
    ("LED_0402", 250.0),
    ("LED_0603", 200.0),
    ("LED_0805", 150.0),
    ("LED_1206", 120.0),
    ("WS2812", 60.0),
    ("TO-252", 5.0),
    ("TO-263", 3.0),
    ("SOT-223", 14.0),
    ("SOT-89", 20.0),
    ("SOT-23-8", 100.0),
    ("SOT-23-", 130.0),
    ("SOT-23", 140.0),
    ("SOT-583", 40.0),
    ("SOT-5", 150.0),
    ("SC-70", 150.0),
    ("SC-59", 140.0),
    ("SOT-3", 150.0),
    ("SOT-25", 130.0),
    ("SOT-26", 130.0),
    ("SOD-123", 80.0),
    ("SOD-323", 130.0),
    ("SOD-523", 200.0),
    ("SOD-", 130.0),
    ("SMA", 27.0),
    ("SMB", 22.0),
    ("SMC", 14.0),
    ("MSOP", 100.0),
    ("VSSOP", 100.0),
    ("WROOM", 8.0),
    ("WROVER", 8.0),
    ("MINI-1", 8.0),
    ("CSP", 12.0),
    ("DFN1006", 150.0),
];

/// Parts that stand on the board, with the way through their leads and to the air.
const STANDING: [(&str, f64, f64); 10] = [
    ("TO-220", 30.0, 70.0),
    ("TO-247", 20.0, 45.0),
    ("TO-218", 20.0, 45.0),
    ("TO-3", 20.0, 40.0),
    ("TO-126", 50.0, 110.0),
    ("TO-92", 120.0, 250.0),
    ("DO-41", 70.0, 200.0),
    ("DO-35", 150.0, 400.0),
    ("DO-201", 40.0, 120.0),
    ("R_AXIAL", 100.0, 220.0),
];

/// Parts with pads this far apart, in millimetres, are boards of their own on connectors.
const OWN_BOARD: f64 = 35.0;
/// What still air takes from both sides of such a board, in watts for each square millimetre and
/// degree.
const BOTH_SIDES: f64 = 20e-6;

/// The way to the air of a board that is plugged into this one.
fn plugged(f: &Footprint, name: &str) -> Option<f64> {
    if ["COMPUTEMODULE", "COMPUTE_MODULE", "RASPBERRY"].iter().any(|n| name.contains(n)) {
        return Some(1.0 / (BOTH_SIDES * 55.0 * 40.0));
    }
    let (w, h) = Rect::of(f.pads.iter().map(|p| p.position)).size();
    let [w, h] = [w, h].map(|v| (v as f64 / f64::from(MM)).max(10.0));
    (w.max(h) > OWN_BOARD && f.pads.len() > 20).then(|| 1.0 / (BOTH_SIDES * w * h))
}

/// What still air and the glow take from a case for each square millimetre and degree, in watts.
const CASE: f64 = 12e-6;

/// The way to the air of a potted power module, which loses its warmth over its case. It is about as
/// high as the shorter of its sides, but not lower than 10 mm and not higher than 20 mm.
fn potted(f: &Footprint, lib: &str) -> Option<f64> {
    let is_one = lib.starts_with("CONVERTER") && f.pads.iter().any(|p| p.kind == PadKind::ThroughHole);
    if !is_one {
        return None;
    }
    let front = if f.side == Layer::B_CU { Layer::B_COURTYARD } else { Layer::F_COURTYARD };
    let (w, h) = ecad_shape::closed::courtyard(f, front).area.bounds().size();
    let [w, h] = [w, h].map(|v| v as f64 / f64::from(MM) - 0.5);
    if w < 5.0 || h < 5.0 {
        return None;
    }
    let high = w.min(h).clamp(10.0, 20.0);
    Some(1.0 / (CASE * (w * h + 2.0 * high * (w + h))))
}

impl Paths {
    pub fn of(f: &Footprint) -> Paths {
        let lib = f.lib_id.to_uppercase();
        let name = lib.rsplit(':').next().unwrap_or("");
        let pins = f.pads.iter().filter(|p| !p.number.is_empty()).count();
        let bed = bed(f).map(|(area, pads)| (1.5 + 16.0 / area, pads));
        if let Some(s) = STANDING.iter().find(|s| name.contains(s.0)) {
            let is_flat = bed.is_some();
            return Paths { leads: s.1, bed, air: (!is_flat).then_some(s.2) };
        }
        let has = |names: &[&str]| names.iter().any(|n| name.contains(n));
        let by_name = LEADS.iter().find(|p| name.contains(p.0)).map(|p| p.1);
        // More leads make a wider way.
        let by_pins = |one: f64, least: f64| (one / pins.max(1) as f64).max(least);
        let leads = by_name.unwrap_or_else(|| match () {
            () if has(&["TSSOP", "SSOP"]) => by_pins(900.0, 40.0),
            () if has(&["SOIC", "SOP", "SO-", "SOW"]) => 206.0 / (pins.max(1) as f64).sqrt(),
            () if has(&["QFP"]) => by_pins(1500.0, 17.0),
            () if has(&["BGA"]) => by_pins(1500.0, 4.0),
            () if has(&["QFN", "DFN", "SON", "LGA"]) => by_pins(700.0, 20.0),
            () if has(&["DIP"]) => by_pins(320.0, 15.0),
            () if pins <= 2 => 30.0,
            () => by_pins(400.0, 15.0),
        });
        let is_through = f.pads.iter().any(|p| p.kind == PadKind::ThroughHole);
        if let Some(air) = plugged(f, name) {
            // The pins of connectors are long and thin.
            return Paths { leads: leads.max(20.0), bed: None, air: Some(air) };
        }
        let air = potted(f, &lib).or((is_through && has(&["DIP"])).then_some(150.0));
        Paths { leads, bed, air }
    }
}
