//! Leads a track all the way to a place. By itself a track takes one corner on its way, and what
//! is in the way has to be small enough to walk around. A user leads it past the rest with the
//! mouse. Here a search on a fine grid does that.

use crate::chain::Chain;
use crate::dir::Dir;
use crate::item::{Kinds, Thing};
use crate::line::Line;
use crate::maze::{Fineness, Maze, Port};
use crate::optimize::{Effort, Optimizer};
use crate::pick::Spot;
use crate::router::{Action, Router};
use crate::settings::Mode;
use crate::world::{ItemId, Search};
use ecad_geom::Nm;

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
        if self.arrives(to, finish) {
            return true;
        }
        // Pairs go around corners by themselves.
        if self.nets().len() != 1 {
            return false;
        }
        let via = self.next_layer.filter(|_| self.is_placing_via());
        let all: &[Kinds] = match self.settings.mode {
            // What can't be pushed far enough is something to go around.
            Mode::Shove => &[Kinds::SOLID, Kinds::ANY],
            _ => &[Kinds::ANY],
        };
        for grid in GRIDS {
            for &kinds in all {
                self.set_via(false);
                let way = self.way_to(to, kinds, grid);
                if way.is_some_and(|way| self.goes_along(&way, to, via, finish)) {
                    return true;
                }
            }
        }
        self.end_with(via);
        self.go_to(to);
        false
    }

    /// Lays a track with the corners of this one. If it does not get all the way, it lays nothing.
    fn goes_along(&mut self, way: &Chain, to: Spot, via: Option<i16>, finish: bool) -> bool {
        let corners = way.points().get(1..way.len() - 1).unwrap_or_default();
        // It forgets how it has tried to get there without help.
        self.go_to(way.first().into());
        let count = corners.iter().take_while(|&&c| self.arrives(c.into(), false)).count();
        if count == corners.len() {
            self.end_with(via);
            if self.arrives(to, finish) {
                return true;
            }
            self.set_via(false);
        }
        for _ in 0..count {
            self.undo();
        }
        false
    }

    /// Goes straight to a place and keeps the track there, if it gets there.
    fn arrives(&mut self, to: Spot, finish: bool) -> bool {
        let has_way = self.go_to(to);
        let ends = |router: &Self| router.all_ends().into_iter().map(|e| e.0).collect::<Vec<_>>();
        let is_there = self.nets().len() == 2 || self.ends().is_some_and(|e| e.1 == to.at);
        if !has_way || !is_there || !self.is_ok() {
            return false;
        }
        let before = ends(self);
        // If it goes on after that, it does so from another place.
        self.fix(to, finish) || ends(self) != before
    }

    fn end_with(&mut self, via: Option<i16>) {
        if via.is_some() {
            self.set_via(true);
            self.next_layer = via;
        }
    }

    /// The shortest way to a place around things of these kinds, from where the track is.
    fn way_to(&self, to: Spot, kinds: Kinds, (most, margin): (Nm, Nm)) -> Option<Chain> {
        let Action::Route(p) = &self.action else { return None };
        let (node, from) = (p.current(), p.ends().0);
        let line = Line { via: None, ..p.lines().into_iter().next()? };
        let search = Search { limit: None, ..Search::any(kinds) };
        let places = [from, to.at].into_iter();
        let fineness = Fineness { finest: line.width / FINE, most, margin, run: line.width / 2 };
        let maze = Maze::new(&self.world, node, search, &line, places, fineness);
        let port = |at| Port { at, dir: Dir::NONE, cost: 0 };
        let path = maze.find(&[port(from)], &[port(to.at)], to.at)?;
        path.end?;
        let mut way = line.along(path.chain);
        let effort = Effort { merge: true, ..Effort::default() };
        let counts = |_: ItemId, t: &Thing| t.kind().any_of(kinds);
        let mut optimizer = Optimizer::new(&self.world, node, effort);
        optimizer.filter = Some(&counts);
        optimizer.run(&mut way);
        Some(way.chain)
    }
}
