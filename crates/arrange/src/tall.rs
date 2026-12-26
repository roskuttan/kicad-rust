//! How tall parts may be, on a side of the board or in an area of it, such as under the lid of a case.
//!
//! For a side, a text variable of the project says it in millimetres. For an area it is the name of a rule
//! area on that side, such as "max 5 mm".

use crate::problem::{BACK, FRONT, keep_out_ring};
use crate::wish::Broken;
use ecad_board::{Board, Footprint, Layer, PadKind, Zone};
use ecad_poly::PolySet;
use ecad_shape::closed::{board_area, courtyard};
use ecad_space::Height;
use std::io;
use std::path::Path;

/// The text variables for the front and for the back.
pub const VARIABLES: [&str; 2] = ["MAX_HEIGHT_FRONT", "MAX_HEIGHT_BACK"];
/// Pins of parts on the other side stick out so far once they are cut, in millimetres.
const PINS: f64 = 1.5;

#[derive(Clone, Debug)]
pub struct Limit {
    pub side: usize,
    pub mm: f64,
    /// `None` for all of that side.
    pub area: Option<PolySet>,
}

fn number(text: &str) -> Option<f64> {
    let text = text.trim().to_lowercase();
    text.trim_end_matches("mm").trim().parse::<f64>().ok().filter(|n| (0.0..1000.0).contains(n))
}

/// The number in the name of an area, such as "max 5 mm" or "Max height 3.2".
fn in_name(z: &Zone) -> Option<f64> {
    let name = z.name.trim().to_lowercase();
    let rest = name.strip_prefix("max")?.trim_start_matches(['.', ' ', '_', '-']);
    number(rest.strip_prefix("height").unwrap_or(rest).trim_start_matches(['.', ' ', '_', '-', ':', '=']))
}

/// All limits of a board.
pub fn limits(board: &Board) -> Vec<Limit> {
    let settings = ecad_project::settings_beside(&board.path);
    let of_side = |side: usize| {
        let value = &settings.as_ref()?["text_variables"][VARIABLES[side]];
        Some(Limit { side, mm: number(value.as_str()?)?, area: None })
    };
    let mut out: Vec<Limit> = [FRONT, BACK].into_iter().filter_map(of_side).collect();
    for z in board.zones.iter().filter(|z| z.keepout.is_some()) {
        let (Some(mm), Some(area)) = (in_name(z), keep_out_ring(z)) else { continue };
        for (side, layer) in [(FRONT, Layer::F_CU), (BACK, Layer::B_CU)] {
            if z.layers.contains(layer) {
                out.push(Limit { side, mm, area: Some(area.clone()) });
            }
        }
    }
    out
}

/// Says in the project how tall parts may be on a side, or that they may be as tall as they are.
pub fn limit(page: &Path, side: usize, mm: Option<f64>) -> io::Result<()> {
    ecad_project::change_file(page, |json| {
        if !json["text_variables"].is_object() {
            json["text_variables"] = serde_json::json!({});
        }
        let Some(all) = json["text_variables"].as_object_mut() else { return };
        match mm {
            Some(mm) => _ = all.insert(VARIABLES[side].into(), serde_json::json!(mm.to_string())),
            None => _ = all.remove(VARIABLES[side]),
        }
    })
}

/// How far a part reaches up from its own side, and from the other one.
pub(crate) fn reach(f: &Footprint, height: Height) -> [f64; 2] {
    let has_pins = f.pads.iter().any(|p| p.kind == PadKind::ThroughHole && p.drill.is_some());
    [height.mm, if has_pins { PINS } else { 0.0 }]
}

/// The parts of a finished board that are taller than they may be where they are.
pub fn too_tall(board: &Board) -> Vec<Broken> {
    let limits = limits(board);
    if limits.is_empty() {
        return Vec::new();
    }
    let edge = board_area(board, 5_000);
    let mut out = Vec::new();
    for (f, height) in board.footprints.iter().zip(ecad_space::heights(board)) {
        let own = usize::from(f.side == Layer::B_CU);
        let reach = reach(f, height);
        for (side, mm) in [(own, reach[0]), (1 - own, reach[1])] {
            let room = |side: usize| courtyard(f, [Layer::F_COURTYARD, Layer::B_COURTYARD][side]).area;
            let mut area = room(side);
            if area.is_empty() {
                let around = f.pads.iter().map(|p| p.position);
                let r = ecad_geom::Rect::of(around).grown(ecad_geom::MM / 2);
                area = vec![r.min, ecad_geom::pt(r.max.x, r.min.y), r.max, ecad_geom::pt(r.min.x, r.max.y)].into();
            }
            let is_under = |l: &&Limit| {
                let mut common = area.clone();
                let there = l.area.as_ref().or(edge.is_good.then_some(&edge.area));
                there.is_none_or(|a| {
                    common.intersect(a);
                    common.area().abs() > 1e10
                })
            };
            let lowest = limits.iter().filter(|l| l.side == side && l.mm < mm).filter(is_under);
            let Some(l) = lowest.min_by(|a, b| a.mm.total_cmp(&b.mm)) else { continue };
            let name = f.reference();
            let place = format!("{}{}", ["on the front", "on the back"][side], if l.area.is_some() { " in that area" } else { "" });
            let text = if side == own {
                let about = if height.is_guess { "about " } else { "" };
                let guess = if height.is_guess { ". Nothing says its height, so this is a guess; a field Height settles it" } else { "" };
                format!("{name} is {about}{mm:.1} mm tall, but only {} mm are free {place}{guess}", l.mm)
            } else {
                format!("The pins of {name} stick out about {mm:.1} mm, but only {} mm are free {place}", l.mm)
            };
            out.push(Broken { node: f.node, text });
        }
    }
    out
}

/// What is not as a person wants it: places of parts, and their heights.
pub fn broken(board: &Board) -> Vec<Broken> {
    let mut out = crate::wish::misplaced(board);
    out.extend(too_tall(board));
    out
}
