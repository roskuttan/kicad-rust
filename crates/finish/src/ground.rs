//! Copper areas on ground, which give every current a short way back, and on the main supply.

use crate::doubts::CURVES;
use ecad_board::{Board, EditError, Layer};
use ecad_geom::{Pt, format_mm};
use ecad_roles::{NetKind, Roles};
use ecad_shape::closed::board_area;
use ecad_stackup::{Purpose, planned};
use std::cmp::Reverse;

/// Fewer pads than this are joined with tracks alone.
const FEWEST: usize = 3;

/// Covers a board without any copper areas with ground, up to its edge: the front and the back, and
/// the inner layers that are meant for it. Those for supplies get the ones with the most pads. Says
/// whether it did. The areas still have to be filled.
pub fn add_ground(board: &mut Board, roles: &Roles) -> Result<bool, EditError> {
    let Some(ground) = largest(board, roles, NetKind::Ground).next() else { return Ok(false) };
    if board.zones.iter().any(|z| z.keepout.is_none()) {
        return Ok(false);
    }
    let mut supplies = largest(board, roles, NetKind::Supply);
    let planned = planned(board);
    let is_inner = |i: usize| i > 0 && i + 1 < planned.len();
    let areas = planned.iter().enumerate().filter_map(|(i, (layer, purpose))| match purpose {
        Purpose::Tracks if is_inner(i) => None,
        Purpose::Tracks | Purpose::Ground => Some((layer.name(), ground.clone())),
        Purpose::Supply => {
            Some((layer.name(), supplies.next().unwrap_or_else(|| ground.clone())))
        }
    });
    let areas: Vec<_> = areas.collect();
    lay(board, &areas)
}

/// The same for inner layers that are for tracks, which get ground around these once they are laid.
/// Before that it would only be in the way.
pub fn add_ground_inside(board: &mut Board, roles: &Roles) -> Result<bool, EditError> {
    let Some(ground) = largest(board, roles, NetKind::Ground).next() else { return Ok(false) };
    let planned = planned(board);
    let inner = planned.iter().take(planned.len().max(1) - 1).skip(1);
    let is_free = |layer: Layer| !board.zones.iter().any(|z| z.keepout.is_none() && z.layers.contains(layer));
    let areas = inner.filter(|(layer, purpose)| *purpose == Purpose::Tracks && is_free(*layer));
    let areas: Vec<_> = areas.map(|(layer, _)| (layer.name(), ground.clone())).collect();
    lay(board, &areas)
}

/// The nets of a kind that have enough pads, those with the most first. With two grounds, the larger one
/// gets the area.
fn largest(board: &Board, roles: &Roles, kind: NetKind) -> impl Iterator<Item = String> + use<> {
    let nets = roles.nets.iter().zip(&board.nets);
    let nets = nets.filter(|(n, _)| n.kind == kind && n.pads.len() >= FEWEST);
    let mut nets: Vec<_> = nets.map(|(n, name)| (Reverse(n.pads.len()), name.clone())).collect();
    nets.sort();
    nets.into_iter().map(|n| n.1)
}

/// Areas up to the edge of the board, each a layer and a net.
fn lay(board: &mut Board, areas: &[(impl std::fmt::Display, String)]) -> Result<bool, EditError> {
    if areas.is_empty() {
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
            for (layer, net) in areas {
                let node = e.add(&format!(
                    "(zone (net 0) (net_name \"\") (layer \"{layer}\") (hatch edge 0.5) \
                     (connect_pads (clearance 0.25)) (min_thickness 0.25) \
                     (fill yes (thermal_gap 0.3) (thermal_bridge_width 0.3)) (polygon (pts {points})))"
                ))?;
                e.set_net(node, net)?;
            }
        }
        Ok(())
    })?;
    Ok(true)
}
