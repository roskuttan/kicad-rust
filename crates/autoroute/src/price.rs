//! What each square costs to tracks and vias, worked out once for all searches that look ahead.

use crate::grid::{Maps, Rough, SQUARE};
use crate::search::{Costs, SMALL_VIA};
use rayon::prelude::*;

/// How tracks of some nets see squares: the maps of their full and their least width, and how much
/// worse a thin track is.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Kind {
    wide: u16,
    neck: u16,
    narrow: f32,
}

/// What a step across a square costs, and one down, compared with an empty one.
pub type Steps = [f32; 2];

#[derive(Default)]
pub struct Prices {
    /// For each net, its kind of tracks.
    kind_of: Vec<u16>,
    kinds: Vec<Kind>,
    /// For each kind, all squares.
    steps: Vec<Vec<Steps>>,
    /// For each class, its kind of vias, and for each kind the maps of the usual and the small one.
    via_kind_of: Vec<u16>,
    via_kinds: Vec<[u16; 2]>,
    /// The whole costs of vias.
    vias: Vec<Vec<f32>>,
    /// One more than the least history in each square, layer by layer, and for vias.
    history: Vec<f32>,
    via_history: Vec<f32>,
    /// What each net in the way costs, and a via.
    conflict: f32,
    via: f32,
}

impl Prices {
    pub fn new(maps: &Maps) -> Prices {
        fn number<T: PartialEq>(list: &mut Vec<T>, item: T) -> u16 {
            let known = list.iter().position(|k| *k == item);
            known.unwrap_or_else(|| {
                list.push(item);
                list.len() - 1
            }) as u16
        }
        let mut out = Prices::default();
        out.kind_of = maps.of_net.iter().zip(&maps.narrow).map(|(&(wide, neck), &narrow)| number(&mut out.kinds, Kind { wide, neck, narrow })).collect();
        out.via_kind_of = maps.via_of.iter().map(|&maps| number(&mut out.via_kinds, maps)).collect();
        out
    }

    pub fn steps_of(&self, net: u32) -> &[Steps] {
        &self.steps[self.kind_of[net as usize] as usize]
    }

    pub fn vias_of(&self, class: usize) -> &[f32] {
        &self.vias[self.via_kind_of[class] as usize]
    }

    /// Brings all up to date with the maps and the costs.
    pub fn update(&mut self, maps: &mut Maps, costs: &Costs) {
        let changed = maps.refresh();
        let maps = &*maps;
        let grid = &maps.grid;
        let (sheet, tracks) = (grid.square_rows * grid.square_columns, maps.tracks.len());
        let all = sheet * grid.layers;
        if changed.all || (self.conflict, self.via) != (costs.conflict, costs.via) {
            (self.conflict, self.via) = (costs.conflict, costs.via);
            self.history = (0..all).into_par_iter().map(|i| 1.0 + maps.least_history(i / sheet, i % sheet)).collect();
            self.via_history = (0..sheet).into_par_iter().map(|i| 1.0 + maps.least_history(grid.layers, i)).collect();
            self.steps = self.kinds.iter().map(|k| (0..all).into_par_iter().map(|i| self.step(maps, k, i)).collect()).collect();
            self.vias = self.via_kinds.iter().map(|k| (0..sheet).into_par_iter().map(|i| self.via(maps, *k, i)).collect()).collect();
            return;
        }
        let mut learned: Vec<usize> = changed.history.iter().map(|&i| maps.square_of_history(i as usize)).collect();
        learned.sort_unstable();
        learned.dedup();
        let (learned, by_vias) = learned.split_at(learned.partition_point(|&i| i < all));
        for &i in learned {
            self.history[i] = 1.0 + maps.least_history(i / sheet, i % sheet);
        }
        for &i in by_vias {
            self.via_history[i - all] = 1.0 + maps.least_history(grid.layers, i - all);
        }
        let (mut steps, mut vias) = (std::mem::take(&mut self.steps), std::mem::take(&mut self.vias));
        let this = &*self;
        steps.par_iter_mut().zip(&this.kinds).for_each(|(steps, k)| {
            let own = changed.squares.iter().map(|&i| (i as usize / all, i as usize % all)).filter(|(map, _)| *map == k.wide as usize || *map == k.neck as usize);
            own.map(|s| s.1).chain(learned.iter().copied()).for_each(|i| steps[i] = this.step(maps, k, i));
        });
        vias.par_iter_mut().zip(&this.via_kinds).for_each(|(vias, k)| {
            let own = changed.squares.iter().filter_map(|&i| (i as usize).checked_sub(tracks * all)).filter(|i| k.contains(&((i / sheet) as u16)));
            own.map(|i| i % sheet).chain(by_vias.iter().map(|i| i - all)).for_each(|i| vias[i] = this.via(maps, *k, i));
        });
        (self.steps, self.vias) = (steps, vias);
    }

    fn step(&self, maps: &Maps, k: &Kind, i: usize) -> Steps {
        self.step_with(maps.tracks[k.wide as usize].rough[i], maps.tracks[k.neck as usize].rough[i], k.narrow, i)
    }

    /// The price for a net that sees something else in the way in a square of tracks.
    pub fn step_with(&self, wide: Rough, neck: Rough, narrow: f32, i: usize) -> Steps {
        /// Of nets in part of a square, if nets must not cross each other.
        const PARTLY: f32 = 20.0;
        let must_not = self.conflict == f32::INFINITY;
        let each = if must_not { PARTLY } else { self.conflict } / SQUARE as f32;
        let cost = |r: Rough, times: f32| {
            if r == Rough::SHUT || r.least > 0 && must_not {
                return [f32::INFINITY; 2];
            }
            [times * (1.0 + each * r.across as f32), times * (1.0 + each * r.down as f32)]
        };
        let (wide, neck) = (cost(wide, 1.0), cost(neck, narrow));
        [wide[0].min(neck[0]) * self.history[i], wide[1].min(neck[1]) * self.history[i]]
    }

    fn via(&self, maps: &Maps, kind: [u16; 2], i: usize) -> f32 {
        self.via_with(kind.map(|m| maps.vias[m as usize].rough[i]), i)
    }

    /// The same in a square of vias.
    pub fn via_with(&self, [usual, small]: [Rough; 2], i: usize) -> f32 {
        let cost = |r: Rough| {
            if r == Rough::SHUT || r.least > 0 && self.conflict == f32::INFINITY {
                return f32::INFINITY;
            }
            1.0 + if r.least == 0 { 0.0 } else { self.conflict * r.least as f32 }
        };
        let f = cost(usual).min(SMALL_VIA * cost(small));
        if f == f32::INFINITY {
            return f;
        }
        (self.via + (f - 1.0) * self.via.max(4.0)) * self.via_history[i]
    }
}
