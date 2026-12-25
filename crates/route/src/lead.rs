//! Leads a track all the way to a place. By itself a track takes one corner on its way, and what
//! is in the way has to be small enough to walk around. A user leads it past the rest with the
//! mouse. Here a search on a fine grid does that.

use crate::chain::Chain;
use crate::dir::Dir;
use crate::item::{Kinds, Thing};
use crate::lay::Lay;
use crate::line::Line;
use crate::maze::{Fineness, Maze, Port};
use crate::neck::Legs;
use crate::optimize::{Effort, Optimizer};
use crate::pick::Spot;
use crate::place::Placer;
use crate::router::{Action, Router};
use crate::settings::Mode;
use crate::world::{ItemId, Search, World};
use ecad_geom::{Nm, Pt};

/// The grid is not finer than this part of the width.
const FINE: Nm = 4;
/// How many places a side of it may have, and how far it goes around the ends. The user waits
/// for it once, not with each move. If there is no way on the first grid, a finer and larger one
/// may show it.
const GRIDS: [(Nm, Nm); 2] = [(600, 0), (1800, 10_000_000)];

impl Router<'_> {
    /// Leads the track to a place and keeps it there, as [`Router::fix`] does. If it is to end with
    /// a via, that comes to this place. False if there is no way there on this layer. Then
    /// everything is as it was, and shows how far the track gets.
    pub fn lead_to(&mut self, to: Spot, finish: bool) -> bool {
        self.last = to;
        let Action::Route(p) = &mut self.action else { return false };
        let ends = |p: &dyn Lay| p.all_ends().into_iter().map(|e| e.0).collect::<Vec<_>>();
        let before = ends(&**p);
        if p.lead(&mut self.world, to.at, to.item) {
            // If it goes on after that, it does so from another place.
            let is_kept = |now: &Self| match &now.action {
                Action::Route(p) => ends(&**p) != before,
                _ => false,
            };
            if self.fix(to, finish) || is_kept(self) {
                return true;
            }
        }
        self.go_to(to);
        false
    }
}

impl Placer {
    /// Leads it to a place, starting where it was fixed last. If there is no way, it goes nowhere.
    pub fn find_way(&mut self, world: &mut World, to: Pt, target: Option<ItemId>) -> bool {
        self.rest(world);
        let (rest, since) = (self.clone(), world.next_node());
        self.go_to(world, to, target);
        if self.ends().1 == to {
            return true;
        }
        let all: &[Kinds] = match self.settings.mode {
            // What can't be pushed far enough is something to go around.
            Mode::Shove => &[Kinds::SOLID, Kinds::ANY],
            _ => &[Kinds::ANY],
        };
        for grid in GRIDS {
            for &kinds in all {
                world.kill_since(since);
                *self = rest.clone();
                let way = self.way_to(world, to, kinds, grid);
                if way.is_some_and(|way| self.goes_along(world, &way, to, target)) {
                    return true;
                }
            }
        }
        world.kill_since(since);
        *self = rest;
        false
    }

    /// Lays a track with the corners of this one, and fixes it up to the last one. False if it
    /// does not get all the way.
    pub fn goes_along(
        &mut self,
        world: &mut World,
        way: &Chain,
        to: Pt,
        target: Option<ItemId>,
    ) -> bool {
        let with_via = self.is_placing_via();
        self.set_via(world, false);
        let corners = way.points().get(1..way.len() - 1).unwrap_or_default();
        let arrives = corners.iter().all(|&corner| {
            self.go_to(world, corner, None);
            self.ends().1 == corner && {
                self.fix(world, None, false);
                self.ends().0 == corner
            }
        });
        self.set_via(world, with_via);
        arrives && {
            self.go_to(world, to, target);
            self.ends().1 == to
        }
    }

    /// The shortest way to a place around things of these kinds, from where the track is.
    fn way_to(
        &self,
        world: &World,
        to: Pt,
        kinds: Kinds,
        (most, margin): (Nm, Nm),
    ) -> Option<Chain> {
        let (node, from) = (self.current(), self.ends().0);
        let line = Line { via: None, ..self.trace() };
        let search = Search { limit: None, ..Search::any(kinds) };
        let places = [from, to].into_iter();
        let margin = margin.max(8 * line.width);
        let fineness = Fineness { finest: line.width / FINE, most, margin, run: line.width / 2 };
        let maze = Maze::new(world, node, search, &line, places, fineness);
        let port = |at| Port { at, dir: Dir::NONE, cost: 0 };
        let path = maze.find(&[port(from)], &[port(to)], to)?;
        path.end?;
        let mut way = line.along(path.chain);
        let effort = Effort { merge: true, ..Effort::default() };
        let counts = |_: ItemId, t: &Thing| t.kind().any_of(kinds);
        let mut optimizer = Optimizer::new(world, node, effort);
        optimizer.filter = Some(&counts);
        optimizer.run(&mut way);
        Some(way.chain)
    }
}
