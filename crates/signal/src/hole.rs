//! A plated hole through the planes of a board, as a line for fast signals.
//!
//! Its capacitance comes from the electric field around it, worked out in rings from its wall
//! outwards: with its pads on each layer, the openings in the planes, and each insulation as it is.
//! The books give a rule for it (Johnson and Graham, High-Speed Digital Design, 7.2), which is from
//! the time of wide pads on every layer and gives twice too much for many holes of today.
//!
//! Its inductance comes from where the current goes back: through the ground holes near it, each
//! taking as much as costs the least, or through the hole of the other line of a pair.

use crate::field::EPSILON_0;
use crate::stack::Stack;
use std::f64::consts::PI;

/// The hole on one copper layer. Diameters in millimetres.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct AtLayer {
    /// Of its pad, if it has one there.
    pub ring: Option<f64>,
    /// Of the opening in the plane, if there is a plane.
    pub opening: Option<f64>,
}

/// Divisions of each step from one edge to the next.
const PIECES: usize = 6;
/// How far around a hole the field is looked at, from the widest opening on, in millimetres.
const AROUND: f64 = 1.5;
/// How much air is looked at over and under the board.
const AIR: f64 = 1.0;

/// As [`capacitance`], with the field looked at as finely as asked for, to see that it is fine enough.
pub fn capacitance_in(stack: &Stack, wall: f64, first: usize, layers: &[AtLayer], pieces: usize) -> Vec<f64> {
    let of = |pieces| solve(stack, wall, first, layers, pieces);
    let Some((coarse, fine)) = of(pieces).zip(of(2 * pieces)) else {
        return vec![0.0; layers.len().saturating_sub(1)];
    };
    // What is wrong gets four times smaller with steps half as wide, so the rest of it is known.
    coarse.iter().zip(fine).map(|(c, f)| f + (f - c) / 3.0).collect()
}

/// The capacitance of a hole in picofarads, for each piece from one copper layer to the next one. `wall` is
/// the outer diameter of its copper. `layers` has each copper layer from `first` on.
pub fn capacitance(stack: &Stack, wall: f64, first: usize, layers: &[AtLayer]) -> Vec<f64> {
    capacitance_in(stack, wall, first, layers, PIECES)
}

/// Points from `a` to `b`, close together at both ends, where the field changes the most.
fn spread(a: f64, b: f64, pieces: usize, out: &mut Vec<f64>) {
    for i in 1..=pieces {
        out.push(a + (b - a) * (1.0 - (PI * i as f64 / pieces as f64).cos()) / 2.0);
    }
}

fn solve(stack: &Stack, wall: f64, first: usize, layers: &[AtLayer], pieces: usize) -> Option<Vec<f64>> {
    let last = first + layers.len().checked_sub(2)? + 1;
    if last >= stack.copper.len() {
        return None;
    }
    let inner = wall / 2.0;
    // Openings always leave some room around the pad.
    let ring = |l: &AtLayer| l.ring.map(|r| r / 2.0).filter(|&r| r > inner + 1e-4);
    let opening = |l: &AtLayer| l.opening.map(|o| (o / 2.0).max(ring(l).unwrap_or(inner) + 0.01));
    let mut edges = vec![inner];
    edges.extend(layers.iter().flat_map(|l| [ring(l), opening(l)]).flatten());
    edges.sort_by(f64::total_cmp);
    edges.push(edges.last()? + AROUND);
    edges.dedup_by(|b, a| *b - *a < 1e-3);
    // Under a wide pad the field is as even as the plane is near, so steps follow that.
    let gaps = stack.between[first..last].iter().map(|g| g.height());
    let near = gaps.fold(AROUND, f64::min).max(0.05);
    let mut r = vec![inner];
    for e in edges.windows(2) {
        let times = ((e[1] - e[0]) / (2.0 * near)).clamp(1.0, 4.0);
        spread(e[0], e[1], (pieces as f64 * times).ceil() as usize, &mut r);
    }

    // From the front down: heights, and what fills each step. Copper of the board that the hole does not
    // go to is left out.
    let mut z = vec![0.0];
    let mut fill = Vec::new();
    let mut faces = Vec::new();
    let mut step = |height: f64, permittivity: f64, pieces: usize| {
        let at = *z.last().expect("starts with one");
        spread(at, at + height, pieces, &mut z);
        fill.extend(std::iter::repeat_n(permittivity, pieces));
        z.len() - 1
    };
    step(AIR, 1.0, pieces);
    for i in first..=last {
        let beside = if i == 0 || i + 1 == stack.copper.len() { 1.0 } else { stack.beside(i) };
        let top = faces.last().map_or(pieces, |f: &(usize, usize)| f.1);
        // After the insulation before it.
        let top = if i == first {
            top
        } else {
            let sheets = &stack.between[i - 1].sheets;
            sheets.iter().fold(top, |_, s| step(s.height, s.permittivity, pieces))
        };
        faces.push((top, step(stack.copper[i].thickness, beside, 2)));
    }
    step(AIR, 1.0, pieces);

    // Voltages that are given: 1 on the hole, 0 on the planes.
    let (columns, rows) = (r.len(), z.len());
    let (top, bottom) = (faces.first()?.0, faces.last()?.1);
    let mut given: Vec<Option<f64>> = vec![None; columns * rows];
    for row in top..=bottom {
        given[row * columns] = Some(1.0);
    }
    for (l, &(from, to)) in layers.iter().zip(&faces) {
        for row in from..=to {
            for (c, &at) in r.iter().enumerate() {
                if ring(l).is_some_and(|ring| at <= ring + 1e-9) {
                    given[row * columns + c] = Some(1.0);
                } else if opening(l).is_some_and(|o| at >= o - 1e-9) {
                    given[row * columns + c] = Some(0.0);
                }
            }
        }
    }

    // How strongly each point is tied to the next one outwards and downwards.
    let outwards = |row: usize, c: usize| {
        let above = if row > 0 { fill[row - 1] * (z[row] - z[row - 1]) } else { 0.0 };
        let below = if row + 1 < rows { fill[row] * (z[row + 1] - z[row]) } else { 0.0 };
        PI * (r[c] + r[c + 1]) / 2.0 * (above + below) / (r[c + 1] - r[c])
    };
    let downwards = |row: usize, c: usize| {
        let from = if c > 0 { (r[c - 1] + r[c]) / 2.0 } else { r[c] };
        let to = if c + 1 < columns { (r[c] + r[c + 1]) / 2.0 } else { r[c] };
        PI * (to * to - from * from) * fill[row] / (z[row + 1] - z[row])
    };
    let ties = |row: usize, c: usize| {
        let up = (row > 0).then(|| (row - 1, c, downwards(row - 1, c)));
        let down = (row + 1 < rows).then(|| (row + 1, c, downwards(row, c)));
        let inwards = (c > 0).then(|| (row, c - 1, outwards(row, c - 1)));
        let out = (c + 1 < columns).then(|| (row, c + 1, outwards(row, c)));
        [up, down, inwards, out].into_iter().flatten()
    };
    let volts = voltages(columns, rows, &given, &ties);

    // The charge on the hole, by the layers it lies between.
    let mut out = vec![0.0; layers.len() - 1];
    let middles: Vec<f64> = faces.iter().map(|f| (z[f.0] + z[f.1]) / 2.0).collect();
    for row in top..=bottom {
        for c in 0..columns {
            if given[row * columns + c] != Some(1.0) {
                continue;
            }
            for (other_row, other, tie) in ties(row, c) {
                let across = 1.0 - volts[other_row * columns + other];
                if across == 0.0 {
                    continue;
                }
                let at = (z[row] + z[other_row]) / 2.0;
                let between = middles.partition_point(|&m| m <= at);
                out[between.clamp(1, layers.len() - 1) - 1] += tie * across;
            }
        }
    }
    // Permittivity in farads per metre, lengths in millimetres, and picofarads wanted.
    Some(out.into_iter().map(|c| c * EPSILON_0 * 1e-3 * 1e12).collect())
}

/// Solves for all voltages that are not given. Each point is only tied to those `columns` places away at
/// most, so the triangle is a narrow band.
fn voltages<I: Iterator<Item = (usize, usize, f64)>>(
    columns: usize,
    rows: usize,
    given: &[Option<f64>],
    ties: &impl Fn(usize, usize) -> I,
) -> Vec<f64> {
    let count = columns * rows;
    let wide = columns + 1;
    // Row by row, what lies left of the diagonal, with the diagonal at the end.
    let mut band = vec![0.0; count * wide];
    let mut right = vec![0.0; count];
    for row in 0..rows {
        for c in 0..columns {
            let here = row * columns + c;
            if let Some(volts) = given[here] {
                band[here * wide + columns] = 1.0;
                right[here] = volts;
                continue;
            }
            for (other_row, other, tie) in ties(row, c) {
                let there = other_row * columns + other;
                band[here * wide + columns] += tie;
                match given[there] {
                    Some(volts) => right[here] += tie * volts,
                    None if there < here => band[here * wide + columns - (here - there)] -= tie,
                    None => {}
                }
            }
        }
    }
    for i in 0..count {
        let start = i.saturating_sub(columns);
        let (before, own) = band.split_at_mut(i * wide);
        for j in start..i {
            let other = &before[j * wide..(j + 1) * wide];
            let from = start.max(j.saturating_sub(columns));
            let mine = &own[from + columns - i..j + columns - i];
            let its = &other[from + columns - j..columns];
            let sum: f64 = mine.iter().zip(its).map(|(a, b)| a * b).sum();
            own[j + columns - i] = (own[j + columns - i] - sum) / other[columns];
        }
        let squares: f64 = own[start + columns - i..columns].iter().map(|v| v * v).sum();
        own[columns] = (own[columns] - squares).max(1e-300).sqrt();
        let sum: f64 = (start..i).map(|j| own[j + columns - i] * right[j]).sum();
        right[i] = (right[i] - sum) / own[columns];
    }
    for i in (0..count).rev() {
        right[i] /= band[i * wide + columns];
        let value = right[i];
        for j in i.saturating_sub(columns)..i {
            right[j] -= band[i * wide + j + columns - i] * value;
        }
    }
    right
}

/// The inductance of a hole in nanohenries for each millimetre. `wall` is the outer diameter of its copper.
/// `back` has the ground holes near it, by how far they are to the side in x and y, with the
/// diameters of their walls. `partner` is where the other line of a pair goes through.
///
/// For a pair this is the part of one line for a signal between the two.
pub fn inductance(wall: f64, back: &[([f64; 2], f64)], partner: Option<[f64; 2]>) -> f64 {
    const EACH: f64 = 0.2;
    let own = wall / 2.0;
    let mut wires = vec![([0.0, 0.0], own)];
    wires.extend(partner.map(|p| (p, own)));
    let signals = wires.len();
    wires.extend(back.iter().map(|b| (b.0, b.1 / 2.0)));
    // The flux around one for one ampere in another. Currents that go against each other crowd on the sides
    // that face each other, as if they were nearer. This is exact for two holes alone.
    let flux = |i: usize, j: usize| {
        let apart = (wires[i].0[0] - wires[j].0[0]).hypot(wires[i].0[1] - wires[j].0[1]);
        let wide = wires[i].1 + wires[j].1;
        let nearer = (apart + (apart * apart - wide * wide).max(0.0).sqrt()) / 2.0;
        -(if i == j { wires[i].1 } else { nearer.max(wide / 2.0) }).ln()
    };
    let amps = [1.0, -1.0];
    let given = |i: usize| (0..signals).map(|j| amps[j] * flux(i, j)).sum::<f64>();
    let grounds = back.len();
    if grounds == 0 {
        return if partner.is_some() { EACH * (given(0) - given(1)) / 2.0 } else { 0.0 };
    }
    // All ground holes are joined at both ends, so there is as much flux around each. The last unknown is
    // that flux, and the last line says that all current comes back.
    let size = grounds + 1;
    let mut rows: Vec<Vec<f64>> = (0..grounds)
        .map(|i| {
            let mut row: Vec<f64> = (0..grounds).map(|j| flux(signals + i, signals + j)).collect();
            row.extend([-1.0, -given(signals + i)]);
            row
        })
        .collect();
    let mut sum = vec![1.0; grounds];
    sum.extend([0.0, if signals == 1 { -1.0 } else { 0.0 }]);
    rows.push(sum);
    for k in 0..size {
        let best = (k..size).max_by(|&a, &b| rows[a][k].abs().total_cmp(&rows[b][k].abs())).unwrap_or(k);
        rows.swap(k, best);
        let pivot = rows[k].clone();
        if pivot[k].abs() < 1e-12 {
            continue;
        }
        for (i, row) in rows.iter_mut().enumerate().filter(|r| r.0 != k) {
            let by = row[k] / pivot[k];
            debug_assert!(i < size);
            row.iter_mut().zip(&pivot).for_each(|(v, p)| *v -= by * p);
        }
    }
    let solved: Vec<f64> = (0..size).map(|k| rows[k][size] / rows[k][k]).collect();
    let around = |i: usize| given(i) + (0..grounds).map(|j| solved[j] * flux(i, signals + j)).sum::<f64>();
    match signals {
        1 => EACH * (around(0) - solved[grounds]),
        _ => EACH * (around(0) - around(1)) / 2.0,
    }
}
