//! Which layers are better kept free of tracks, because their planes carry currents back.

use crate::task::Task;
use ecad_board::NetId;
use ecad_geom::Vec2;
use ecad_roles::{NetKind, Roles};

/// How much worse a step on a layer inside the board is, if that is a plane.
const PLANE: f32 = 4.0;
/// So much of the board has to be covered for that.
const MOST: f64 = 0.5;

/// How much worse a step on each layer is.
pub fn prices(task: &Task, roles: &Roles) -> Vec<f32> {
    let count = task.layers.len();
    let [ground, other] = [true, false].map(|is_ground| covered(task, |net| (roles.kind(net) == NetKind::Ground) == is_ground));
    let mut prices = vec![1.0; count];
    for l in planes(task, &ground, &other) {
        prices[l] = PLANE;
    }
    prices
}

/// The part of the board that some nets fill on each layer.
fn covered(task: &Task, counts: impl Fn(NetId) -> bool) -> Vec<f64> {
    const ACROSS: usize = 40;
    let planes: Vec<_> = task.planes.iter().filter(|p| counts(NetId(p.net))).collect();
    let (corner, size) = (task.bounds.min.vec(), task.bounds.size());
    let at = |i: usize, size: f64| (i as f64 + 0.5) / ACROSS as f64 * size;
    let places = (0..ACROSS * ACROSS).map(|i| corner + Vec2::new(at(i % ACROSS, size.0 as f64), at(i / ACROSS, size.1 as f64)));
    let places: Vec<Vec2> = places.filter(|&p| task.area.contains(p)).collect();
    let is_there = |l: usize, at: Vec2| planes.iter().any(|p| p.layers >> l & 1 == 1 && p.outline.contains(at));
    let share = |l: usize| places.iter().filter(|&&p| is_there(l, p)).count() as f64 / places.len().max(1) as f64;
    (0..task.layers.len()).map(share).collect()
}

/// The layers inside the board that are planes.
fn planes(task: &Task, ground: &[f64], other: &[f64]) -> Vec<usize> {
    let last = ground.len() - 1;
    let inside: Vec<usize> = (1..last).collect();
    let mut is_plane: Vec<bool> = (0..=last).map(|l| task.plane_layers >> l & 1 == 1).collect();
    for &l in &inside {
        is_plane[l] |= other[l] >= MOST;
    }
    let is_filled = |l: usize| ground[l] + other[l] >= MOST;
    if inside.iter().any(|&l| !is_filled(l) && !is_plane[l]) {
        // Only some are filled, so that is what they are for.
        inside.iter().filter(|&&l| is_filled(l)).for_each(|&l| is_plane[l] = true);
    }
    // Where all have ground, some of them are for tracks. Each of those should lie next to a plane.
    let has_plane = |is_plane: &[bool], l: usize| is_plane[l.saturating_sub(1)..=(l + 1).min(last)].contains(&true);
    let (mut top, mut bottom) = (0, last);
    while top < bottom && last > 1 {
        for (l, next) in [(top, top + 1), (bottom, bottom - 1)] {
            if !has_plane(&is_plane, l) && is_filled(next) && inside.contains(&next) {
                is_plane[next] = true;
            }
        }
        (top, bottom) = (top + 1, bottom - 1);
    }
    inside.into_iter().filter(|&l| is_plane[l]).collect()
}
