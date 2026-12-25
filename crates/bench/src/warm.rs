//! How warm the whole board gets, and what that changes.

use crate::copper::{Copper, Losses};
use crate::{Bench, State, Work};
use ecad_board::NetId;
use ecad_heat::{Air, Body, Flow, Source, Spot, Warmth};

const ROUNDS: usize = 3;
/// Parts with less power than this, in watts, don't get warm.
const LEAST: f64 = 1e-5;

impl Bench<'_> {
    pub fn air(&self) -> Air {
        let flow = if self.wind > 0.0 { Flow::Wind(self.wind) } else { Flow::Still };
        Air { celsius: self.around, flow }
    }

    /// Finds out how warm the board and its parts get in a state.
    pub fn warm(&self, body: &Body, state: &mut State, losses: Option<&Losses>) -> Warmth {
        self.warm_from(body, state, losses, None)
    }

    fn warm_from(
        &self,
        body: &Body,
        state: &mut State,
        losses: Option<&Losses>,
        before: Option<&Warmth>,
    ) -> Warmth {
        let parts = (0..state.watts.len() as u32).filter(|&p| state.watts[p as usize] > LEAST);
        let view = self.view();
        let sources: Vec<Source> =
            parts.map(|p| Source::new(p, view.footprint(p), state.watts[p as usize])).collect();
        let spots = losses.into_iter().flat_map(|l| &l.spots).flat_map(|s| &s.1);
        let spots: Vec<Spot> = spots.copied().collect();
        let warmth = body.warmth_from(self.air(), &sources, &spots, before);
        let celsius = |p: u32| {
            let f = view.footprint(p);
            let below = || warmth.at(body, f.transform.translate, f.side);
            warmth.parts.get(&p).copied().or_else(below).unwrap_or(self.around)
        };
        state.celsius = (0..state.watts.len() as u32).map(celsius).collect();
        warmth
    }

    /// Powers the board up like [`Bench::run_in_copper`], with copper that is as warm as the board
    /// gets by it.
    pub fn run_warm(
        &self,
        copper: &mut Copper,
        body: &Body,
        work: Work,
    ) -> Result<(State, Losses, Warmth), String> {
        let mut round = 0;
        let mut before: Option<Warmth> = None;
        loop {
            let (mut state, losses) = self.run_in_copper(copper, work)?;
            let warmth = self.warm_from(body, &mut state, Some(&losses), before.as_ref());
            let mean = |(net, spots): &(NetId, Vec<Spot>)| {
                let all: f64 = spots.iter().map(|s| s.watts).sum();
                let celsius =
                    spots.iter().map(|s| s.watts * warmth.at(body, s.at, s.layer).unwrap_or(0.0));
                (all > 0.0).then(|| (*net, celsius.sum::<f64>() / all))
            };
            round += 1;
            if !copper.learn(losses.spots.iter().filter_map(mean)) || round == ROUNDS {
                return Ok((state, losses, warmth));
            }
            before = Some(warmth);
        }
    }
}
