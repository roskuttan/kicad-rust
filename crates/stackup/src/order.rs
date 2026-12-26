//! What each copper layer is for: tracks, ground or a supply.

use crate::builds::Build;
use ecad_board::{Board, Layer};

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

/// What an order of layers has to be good at.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Goal {
    /// How many layers have tracks, the outer two among them.
    pub tracks: usize,
    /// How many whole layers for supplies are worth it.
    pub supplies: usize,
    /// There is a chip that needs at least one of them.
    pub is_hungry: bool,
    /// How much the way back of the signals counts, from 0 to 1.
    pub speed: f64,
}

/// A height above the ground that people aim at for fast signals, in millimetres.
const NEAR: f64 = 0.1;
/// What a layer with tracks costs that has no plane beside it at all.
const ALONE: f64 = 60.0;
/// What it costs if a supply has no layer of its own, and the ground one that it could do without.
const NO_LAYER: f64 = 3.0;
/// The same if a large chip hangs on it.
const HUNGRY: f64 = 30.0;
/// What it costs if tracks lie on top of others that are as near as the ground.
const CROSSTALK: f64 = 25.0;
/// Between these widths a track of 50 ohms is easy to make and does not take much room.
const WIDTHS: [f64; 2] = [0.12, 0.2];

/// The best order for a build and what it costs, or `None` if there are not enough layers.
pub fn best(build: &Build, goal: &Goal) -> Option<(Vec<Purpose>, f64)> {
    let layers = build.layers();
    if layers < 4 {
        return (goal.tracks <= layers).then(|| (vec![Purpose::Tracks; layers], 0.0));
    }
    // All ways to fill the inner layers. Above twelve, the back is the mirror of the front.
    let is_mirrored = layers > 12;
    let open = if is_mirrored { layers / 2 - 1 } else { layers - 2 };
    let kinds = [Purpose::Tracks, Purpose::Ground, Purpose::Supply];
    let mut best: Option<(Vec<Purpose>, f64)> = None;
    let mut order = vec![Purpose::Tracks; layers];
    for mut code in 0..3_usize.pow(open as u32) {
        // Of two orders that mirror each other, the one with its supply further back comes first.
        for i in (1..=open).rev() {
            order[i] = kinds[code % 3];
            code /= 3;
            if is_mirrored {
                order[layers - 1 - i] = order[i];
            }
        }
        let count = |p: Purpose| order.iter().filter(|o| **o == p).count();
        let odd = usize::from(is_mirrored && !goal.tracks.is_multiple_of(2));
        if count(Purpose::Tracks) != goal.tracks + odd || count(Purpose::Ground) == 0 {
            continue;
        }
        let cost = cost(build, &order, goal);
        if best.as_ref().is_none_or(|b| cost < b.1 - 1e-9) {
            best = Some((order.clone(), cost));
        }
    }
    best
}

/// How far an order is from what it should be.
///
/// The loop of a signal and the current that comes back below it radiates in proportion to its
/// height. In a supply layer that current has to go through capacitors to get back to the ground.
/// What is laid down here is how these are weighed against each other; it was chosen so that the
/// layers of finished boards come out.
pub fn cost(build: &Build, order: &[Purpose], goal: &Goal) -> f64 {
    let is_plane = |&i: &usize| order[i] != Purpose::Tracks;
    let nearest = |from: usize| {
        let front = (0..from).rev().find(is_plane);
        [front, (from + 1..order.len()).find(is_plane)]
    };
    let mut cost = 0.0;
    for (i, purpose) in order.iter().enumerate() {
        match purpose {
            Purpose::Tracks => {
                let planes = nearest(i).into_iter().flatten();
                let planes: Vec<(usize, f64)> = planes.map(|p| (p, build.distance(i, p))).collect();
                let Some(near) = planes.iter().map(|p| p.1).min_by(f64::total_cmp) else {
                    cost += ALONE;
                    continue;
                };
                // The current spreads over both planes, the more the nearer they are.
                let all: f64 = planes.iter().map(|p| 1.0 / p.1).sum();
                let supply = planes.iter().filter(|p| order[p.0] == Purpose::Supply);
                let astray = supply.map(|p| 1.0 / p.1).sum::<f64>() / all;
                let height = near / NEAR;
                cost += goal.speed * (height + 2.0 * astray * (1.0 + height));
                let width = width(build, i, near, planes.iter().map(|p| p.1).fold(near, f64::max));
                let [thin, wide] = WIDTHS;
                cost += goal.speed * (10.0 * (thin - width).max(0.0) / thin + (width - wide).clamp(0.0, wide) / wide);
                // Tracks on the next layer, with nothing in between.
                if order.get(i + 1) == Some(&Purpose::Tracks) {
                    let apart = build.distance(i, i + 1) / near;
                    cost += CROSSTALK / (1.0 + apart * apart);
                }
            }
            Purpose::Supply => {
                let grounds = (0..order.len()).filter(|&k| order[k] == Purpose::Ground);
                let near = grounds.map(|g| build.distance(i, g)).fold(f64::INFINITY, f64::min);
                // In the middle of the board it is furthest from everything outside.
                let off = (i as f64 - (order.len() - 1) as f64 / 2.0).abs();
                cost += 0.2 * (near / NEAR).min(10.0) + 0.02 * off;
            }
            Purpose::Ground => {}
        }
    }
    let supplies = order.iter().filter(|p| **p == Purpose::Supply).count();
    cost += NO_LAYER * goal.supplies.abs_diff(supplies) as f64;
    if goal.is_hungry && supplies == 0 {
        cost += HUNGRY;
    }
    // Uneven copper bends the board.
    let pairs = order.iter().zip(order.iter().rev()).take(order.len() / 2);
    cost + pairs.filter(|(a, z)| (**a == Purpose::Tracks) != (**z == Purpose::Tracks)).count() as f64
}

/// About how wide a track of 50 ohms becomes, by the formulas of IPC-2141. Good to a tenth, which is
/// enough to compare builds; [`ecad_signal`] gives the true width.
fn width(build: &Build, layer: usize, near: f64, far: f64) -> f64 {
    let is_outside = layer == 0 || layer + 1 == build.layers();
    let copper = build.copper_of(layer);
    let beside = [layer.checked_sub(1), Some(layer)].into_iter().flatten();
    let plies = beside.filter_map(|i| build.between.get(i)).flatten();
    let nearest = plies.min_by(|a, b| a.height.total_cmp(&b.height));
    let permittivity = nearest.map_or(4.4, |p| p.permittivity);
    let width = if is_outside {
        5.98 * near / (50.0 * (permittivity + 1.41).sqrt() / 87.0).exp()
    } else {
        let sides = 80.0 * (1.0 - near / (4.0 * far.max(near)));
        1.9 * (2.0 * near + copper) / (50.0 * permittivity.sqrt() / sides).exp()
    };
    (width - copper).max(0.0) / 0.8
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

    fn found(layers: usize, tracks: usize, supplies: usize, speed: f64) -> String {
        let goal = Goal { tracks, supplies, speed, is_hungry: false };
        let builds = Build::with(layers, 1.6);
        let best = builds.iter().filter_map(|b| best(b, &goal)).min_by(|a, b| a.1.total_cmp(&b.1));
        let letter = |p: &Purpose| match p {
            Purpose::Tracks => 'T',
            Purpose::Ground => 'G',
            Purpose::Supply => 'S',
        };
        best.unwrap().0.iter().map(letter).collect()
    }

    #[test]
    fn widths_are_about_right() {
        // The calculator of JLCPCB says 0.155 mm for a track of 50 ohms on this one.
        let build = Build::all().into_iter().find(|b| b.name == "JLC04161H-3313").unwrap();
        let ours = width(&build, 0, 0.0994, 0.0994);
        assert!((ours - 0.155).abs() < 0.01, "{ours}");
    }

    #[test]
    fn layers_of_finished_boards_come_out() {
        // A carrier of a computer module, a baseboard for one, and a board with DDR4 and an FPGA.
        assert_eq!(found(6, 3, 1, 1.0), "TGTSGT");
        assert_eq!(found(10, 5, 1, 1.0), "TGTGTSGTGT", "the same from the back");
        assert_eq!(found(12, 6, 2, 1.0), "TGTGTSSTGTGT");
    }
}
