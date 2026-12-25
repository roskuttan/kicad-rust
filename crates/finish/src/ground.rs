//! Copper areas on ground, which give every current a short way back, and on the main supply.

use crate::doubts::CURVES;
use ecad_board::{Board, EditError, Layer};
use ecad_geom::{Pt, format_mm};
use ecad_roles::{NetKind, Roles};
use ecad_shape::closed::board_area;
use std::cmp::Reverse;

/// Fewer pads than this are joined with tracks alone.
const FEWEST: usize = 3;

/// What a whole copper layer is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Purpose {
    /// Tracks, with ground around them.
    Tracks,
    Ground,
    Supply,
}

/// What each copper layer of a board is for, from the front to the back. Every layer with tracks has
/// ground on a layer beside it.
pub fn purposes(layers: usize) -> Vec<Purpose> {
    let purpose = |i: usize| match layers / 2 {
        _ if i == 0 || i + 1 >= layers || layers < 4 => Purpose::Tracks,
        middle if i == middle => Purpose::Supply,
        middle if i < middle && i % 2 == 1 => Purpose::Ground,
        middle if i > middle && (layers - i).is_multiple_of(2) => Purpose::Ground,
        _ => Purpose::Tracks,
    };
    (0..layers).map(purpose).collect()
}

/// The copper layers of a board from the front to the back, and what each is for. If the names or
/// kinds of its layers say so, those count.
pub fn planned(board: &Board) -> Vec<(Layer, Purpose)> {
    let mut copper: Vec<_> = board.layers.iter().filter(|l| l.layer.is_copper()).collect();
    copper.sort_by_key(|l| l.layer.copper_depth());
    let inner = 1..copper.len().max(1) - 1;
    let usual = purposes(copper.len());
    let said = |i: usize| {
        let layer = copper.get(i).filter(|_| inner.contains(&i))?;
        let name = layer.user_name.as_deref().unwrap_or_default().to_uppercase();
        let is = |words: &[&str]| words.iter().any(|w| name.contains(w));
        match layer.kind == "power" {
            _ if is(&["GND", "GROUND", "VSS"]) => Some(Purpose::Ground),
            _ if is(&["PWR", "POWER", "VCC", "VDD", "SUPPLY"]) => Some(Purpose::Supply),
            true if usual[i] == Purpose::Supply => Some(Purpose::Supply),
            true => Some(Purpose::Ground),
            false => None,
        }
    };
    let says = inner.clone().any(|i| said(i).is_some());
    let purpose = |i: usize| if says { said(i).unwrap_or(Purpose::Tracks) } else { usual[i] };
    copper.iter().enumerate().map(|(i, l)| (l.layer, purpose(i))).collect()
}

/// Covers a board without any copper areas with ground, up to its edge: the front and the back, and
/// the inner layers that are meant for it. Those for supplies get the ones with the most pads. Says
/// whether it did. The areas still have to be filled.
pub fn add_ground(board: &mut Board, roles: &Roles) -> Result<bool, EditError> {
    // With two grounds, the larger one gets the area.
    let largest = |kind: NetKind| {
        let nets = roles.nets.iter().zip(&board.nets);
        let nets = nets.filter(|(n, _)| n.kind == kind && n.pads.len() >= FEWEST);
        let mut nets: Vec<_> = nets.map(|(n, name)| (Reverse(n.pads.len()), name.clone())).collect();
        nets.sort();
        nets.into_iter().map(|n| n.1)
    };
    let Some(ground) = largest(NetKind::Ground).next() else { return Ok(false) };
    if board.zones.iter().any(|z| z.keepout.is_none()) {
        return Ok(false);
    }
    let mut supplies = largest(NetKind::Supply);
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
    let area = board_area(board, CURVES).area;
    let corner = |p: &Pt| format!("(xy {} {})", format_mm(p.x), format_mm(p.y));
    let outline = |p: &ecad_poly::Polygon| p.outline.iter().map(corner).collect::<String>();
    let outlines: Vec<String> = area.polygons.iter().map(outline).collect();
    if outlines.is_empty() {
        return Ok(false);
    }
    board.edit("Add ground", |e| {
        for points in &outlines {
            for (layer, net) in &areas {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_have_ground_beside_them() {
        use Purpose::*;
        assert_eq!(purposes(2), [Tracks, Tracks]);
        assert_eq!(purposes(4), [Tracks, Ground, Supply, Tracks]);
        assert_eq!(purposes(6), [Tracks, Ground, Tracks, Supply, Ground, Tracks]);
        for layers in (6..=32).step_by(2) {
            let all = purposes(layers);
            for (i, _) in all.iter().enumerate().filter(|(_, p)| **p == Tracks) {
                let beside = [i.checked_sub(1), Some(i + 1)].into_iter().flatten();
                assert!(beside.filter_map(|k| all.get(k)).any(|p| *p == Ground), "{layers}: {all:?}");
            }
        }
    }
}
