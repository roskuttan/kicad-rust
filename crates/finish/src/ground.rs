//! Copper areas on ground, which give every current a short way back.

use crate::doubts::CURVES;
use ecad_board::{Board, EditError, Layer};
use ecad_geom::{Pt, format_mm};
use ecad_roles::{NetKind, Roles};
use ecad_shape::closed::board_area;
use std::cmp::Reverse;

/// Fewer pads than this are joined with tracks alone.
const FEWEST: usize = 3;

/// Covers the front and the back with ground, up to the edge of the board, on a board without any
/// copper areas. Says whether it did. They still have to be filled.
pub fn add_ground(board: &mut Board, roles: &Roles) -> Result<bool, EditError> {
    let nets = roles.nets.iter().zip(&board.nets);
    let grounds = nets.filter(|(n, _)| n.kind == NetKind::Ground && n.pads.len() >= FEWEST);
    // With two grounds, the larger one gets the area.
    let main = grounds.min_by_key(|(n, name)| (Reverse(n.pads.len()), name.as_str()));
    let Some(net) = main.map(|(_, name)| name.clone()) else { return Ok(false) };
    if board.zones.iter().any(|z| z.keepout.is_none()) {
        return Ok(false);
    }
    let area = board_area(board, CURVES).area;
    let corner = |p: &Pt| format!("(xy {} {})", format_mm(p.x), format_mm(p.y));
    let outline = |p: &ecad_poly::Polygon| p.outline.iter().map(corner).collect::<String>();
    let outlines: Vec<String> = area.polygons.iter().map(outline).collect();
    if outlines.is_empty() {
        return Ok(false);
    }
    board.edit("Add ground", |e| {
        for points in &outlines {
            for layer in [Layer::F_CU, Layer::B_CU] {
                let node = e.add(&format!(
                    "(zone (net 0) (net_name \"\") (layer \"{}\") (hatch edge 0.5) \
                     (connect_pads (clearance 0.25)) (min_thickness 0.25) \
                     (fill yes (thermal_gap 0.3) (thermal_bridge_width 0.3)) (polygon (pts {points})))",
                    layer.name()
                ))?;
                e.set_net(node, &net)?;
            }
        }
        Ok(())
    })?;
    Ok(true)
}
