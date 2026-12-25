//! Straightens a pair after it went around something, without pulling its lines apart.

use crate::chain::Chain;
use crate::dir::{CornerMode, Dir};
use crate::pair::{N, P, Pair, coupled_length};
use crate::seg::Line as _;
use crate::world::{NodeId, World};
use ecad_poly::length;

/// Whether both lines are free, and far enough from each other.
fn are_free(world: &World, node: NodeId, pair: &Pair, chains: &[Chain; 2]) -> bool {
    let [p, n] = [P, N].map(|i| pair.line(i).along(chains[i].clone()));
    !world.lines_meet(&p, &n) && !world.is_blocked(node, &p) && !world.is_blocked(node, &n)
}

fn in_order(i: usize, own: Chain, other: Chain) -> [Chain; 2] {
    if i == P { [own, other] } else { [other, own] }
}

/// Finds a way for the other line next to a new part of this one.
fn follow(
    world: &World,
    node: NodeId,
    pair: &Pair,
    i: usize,
    own: &Chain,
    part: &Chain,
) -> Option<(Chain, i64)> {
    let other = &pair.chains[1 - i];
    let (first, dims) = (part.side(0), &pair.dims);
    let dir = Dir::along(&first);
    let mut best: Option<(Chain, i64)> = None;
    for (from, side) in other.iter().enumerate() {
        let gap = length(side.project(first.a) - first.a) - dims.width;
        if !side.is_nearly_parallel_to(&first) || !dims.is_coupled(gap as i64) {
            continue;
        }
        for to in (1..other.len() - 1).filter(|to| to.abs_diff(from) > 1) {
            let way =
                dir.trace(side.a, other.points()[to], dir.is_diagonal(), CornerMode::Mitered45);
            let coupled = coupled_length(own, &way, dims).unwrap_or(0);
            if coupled <= best.as_ref().map_or(-1, |b| b.1) {
                continue;
            }
            let mut new = other.clone();
            if from < to {
                new.replace(from, to, &way);
            } else {
                new.replace(to, from, &way.reversed());
            }
            if are_free(world, node, pair, &in_order(i, own.clone(), new.clone())) {
                best = Some((new, coupled));
            }
        }
    }
    best
}

/// Replaces `step` sides of one line by a shorter way if the other one can follow.
fn shorten(world: &World, node: NodeId, pair: &mut Pair, i: usize, step: usize) -> bool {
    let [own, other] = [&pair.chains[i], &pair.chains[1 - i]];
    let before = coupled_length(own, other, &pair.dims).unwrap_or(0);
    let least = before - before / 10;
    for start in 1..own.sides().saturating_sub(step + 1) {
        let (a, b) = (own.side(start), own.side(start + step));
        let dir = Dir::along(&a);
        if !dir.is_obtuse(Dir::along(&b)) {
            continue;
        }
        let part = Dir::NONE.trace(a.a, b.b, dir.is_diagonal(), CornerMode::Mitered45);
        let mut new = own.clone();
        new.replace(start, start + step, &part);
        let chains = match follow(world, node, pair, i, &new, &part) {
            Some((followed, _)) => {
                let coupled = coupled_length(&new, &followed, &pair.dims).unwrap_or(0);
                (coupled >= least).then(|| in_order(i, new, followed))
            }
            None => {
                let coupled = coupled_length(&new, other, &pair.dims).unwrap_or(0);
                let chains = in_order(i, new, other.clone());
                (coupled >= least && are_free(world, node, pair, &chains)).then_some(chains)
            }
        };
        if let Some(mut chains) = chains {
            chains.iter_mut().for_each(Chain::tidy);
            pair.chains = chains;
            return true;
        }
    }
    false
}

pub fn tidy(world: &World, node: NodeId, pair: &mut Pair) {
    let longest = |chain: &Chain| chain.sides() as isize - 2;
    let mut steps = pair.chains.each_ref().map(longest);
    loop {
        for (step, chain) in steps.iter_mut().zip(&pair.chains) {
            *step = longest(chain).min(*step);
        }
        if steps.iter().all(|&s| s < 1) {
            break;
        }
        let mut any = false;
        for i in [P, N] {
            if steps[i] > 1 {
                any |= shorten(world, node, pair, i, steps[i] as usize);
            }
        }
        if !any {
            steps.iter_mut().for_each(|s| *s -= 1);
        }
    }
}
