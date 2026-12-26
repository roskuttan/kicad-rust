//! Tunes one connection at a time, where a person points.

use crate::plan::{Aim, Planner, router};
use crate::{Ask, Found, Known, Want, wants};
use ecad_board::{Board, NetId};
use ecad_geom::{Nm, Pt};
use ecad_poly::Segment;
use ecad_route::{Mode, Place, Pointer, Router, SavedShape, Tuning};
use ecad_sexpr::NodeId;
use ecad_shape::Places;
use std::collections::{HashMap, HashSet};

/// How long connections should be.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Goal {
    /// As the rules of the board say, and pairs as their signals need it.
    #[default]
    Rules,
    /// All that one points at get this length.
    Length(Nm),
    /// They get as long as this net is.
    Like(NetId),
}

/// More pads than this has no net whose length matters.
const MOST_PADS: usize = 32;

/// The connection at a place, and what would make it as long as it should be.
#[derive(Clone, PartialEq, Debug)]
pub struct Seen {
    /// The connection, and then the other line of its pair, with the length that each gets.
    pub lines: Vec<(Want, i64)>,
    /// Whether anything says how long they should be.
    pub has_goal: bool,
    /// None if there is nothing to do, or nothing that can be done.
    pub found: Option<Found>,
}

/// Holds what is needed to try shapes on a board, without a change to it.
pub struct Bench<'a> {
    board: &'a Board,
    known: &'a Known,
    router: Router<'a>,
    goal: Goal,
    tuning: Tuning,
    ruled: Planner<'a>,
    /// All nets that could be tuned, with their lengths, once someone asks.
    all: Option<Vec<Want>>,
    /// For a goal that a person has set.
    chosen: Option<Planner<'a>>,
    shapes: Vec<SavedShape>,
    /// The shape that a track belongs to.
    by_track: HashMap<usize, usize>,
}

impl<'a> Bench<'a> {
    /// The nets of the board have to be settled.
    pub fn new(board: &'a Board, known: &'a Known, places: &'a Places<'a>) -> Bench<'a> {
        let (router, ruled) = rayon::join(
            || router(board, known, places),
            || {
                let wants = wants::find(board, known, &Ask::Rules);
                Planner::new(board, known, wants, Tuning::default(), 1)
            },
        );
        let shapes = SavedShape::all(board);
        let by_track = shapes.iter().enumerate();
        let by_track = by_track.flat_map(|(i, s)| s.tracks.iter().map(move |&t| (t, i))).collect();
        Bench {
            board,
            known,
            router,
            goal: Goal::Rules,
            tuning: Tuning::default(),
            ruled,
            all: None,
            chosen: None,
            shapes,
            by_track,
        }
    }

    /// Everything that the rules say something about.
    pub fn wants(&self) -> &[Want] {
        &self.ruled.wants
    }

    pub fn router(&self) -> &Router<'a> {
        &self.router
    }

    pub fn set_goal(&mut self, goal: Goal) {
        if self.goal != goal {
            (self.goal, self.chosen) = (goal, None);
        }
    }

    pub fn set_tuning(&mut self, tuning: Tuning) {
        self.tuning = tuning;
    }

    /// Whether other tracks may be pushed aside where there is no room.
    pub fn set_pushing(&mut self, on: bool) {
        self.router.settings.mode = if on { Mode::Shove } else { Mode::WalkAround };
    }

    /// What is below the pointer.
    pub fn at(&self, pointer: &Pointer) -> Option<Place> {
        let place = self.router.place(self.router.spot(pointer).item?)?;
        matches!(place, Place::Track(_) | Place::Via(_) | Place::Pad(..)).then_some(place)
    }

    /// The track of the same net that is nearest to the pointer, however far away it is. Those on
    /// layers that can be seen come first.
    pub fn nearest(&self, net: NetId, pointer: &Pointer) -> Option<Place> {
        let own = (0..).zip(&self.board.tracks).filter(|(_, t)| t.net == net);
        let far = own.map(|(i, t)| {
            let side = Segment { a: t.start, b: t.end };
            (!pointer.shown.contains(t.layer), side.distance_to(pointer.at), i)
        });
        far.min_by_key(|f| (f.0, f.1, f.2)).map(|f| Place::Track(f.2))
    }

    /// The part of a track between two places beside it.
    pub fn stretch(&self, place: Place, between: [Pt; 2]) -> Option<[Pt; 2]> {
        let Place::Track(i) = place else { return None };
        let t = &self.board.tracks[i as usize];
        let side = Segment { a: t.start, b: t.end };
        Some(between.map(|p| side.nearest(p)))
    }

    /// The shape that a track belongs to.
    pub fn shape_at(&self, place: Place) -> Option<&SavedShape> {
        let Place::Track(i) = place else { return None };
        Some(&self.shapes[*self.by_track.get(&(i as usize))?])
    }

    /// The shapes that a connection has already.
    pub fn shapes_on<'s>(&'s self, want: &'s Want) -> impl Iterator<Item = &'s SavedShape> {
        let own: HashSet<NodeId> = want.items.iter().copied().collect();
        let is_own = move |t: &usize| own.contains(&self.board.tracks[*t].node);
        self.shapes.iter().filter(move |s| s.tracks.iter().any(&is_own))
    }

    /// How long a net is.
    pub fn length_of(&mut self, net: NetId) -> Option<i64> {
        self.all().iter().find(|w| w.nets == [net]).map(|w| w.length)
    }

    fn all(&mut self) -> &[Want] {
        let (board, known) = (self.board, self.known);
        self.all.get_or_insert_with(|| {
            let mut pads = vec![0; board.nets.len()];
            for pad in board.footprints.iter().flat_map(|f| &f.pads) {
                pads[pad.net.0 as usize] += 1;
            }
            let has_area: HashSet<NetId> = board.zones.iter().map(|z| z.net).collect();
            let nets = (1..board.nets.len()).filter(|&n| pads[n] <= MOST_PADS);
            let nets = nets.map(|n| NetId(n as u32)).filter(|n| !has_area.contains(n)).collect();
            wants::find(board, known, &Ask::Nets { nets, to: None })
        })
    }

    /// Looks for shapes for the connection at a place, near the place or where there is room.
    /// None if nothing there could be tuned.
    pub fn look(&mut self, place: Place, aim: &Aim) -> Option<Seen> {
        let (node, net) = match place {
            Place::Track(i) => {
                let t = &self.board.tracks[i as usize];
                (t.node, t.net)
            }
            Place::Via(i) => {
                let v = &self.board.vias[i as usize];
                (v.node, v.net)
            }
            Place::Pad(f, i) => {
                let p = &self.board.footprints[f as usize].pads[i as usize];
                (p.node, p.net)
            }
            _ => return None,
        };
        let to = match self.goal {
            Goal::Rules => None,
            Goal::Length(to) => Some(i64::from(to)),
            Goal::Like(net) => self.length_of(net),
        };
        if let (Some(to), None) = (to, &self.chosen) {
            let mut all = self.all().to_vec();
            all.iter_mut().for_each(|w| w.set(to));
            self.chosen = Some(Planner::new(self.board, self.known, all, self.tuning.clone(), 1));
        }
        let planner = if to.is_some() { self.chosen.as_mut()? } else { &mut self.ruled };
        let mut own: Vec<usize> = Vec::new();
        own.extend((0..planner.wants.len()).filter(|&w| planner.wants[w].items.contains(&node)));
        let Some(&first) = own.first() else {
            // Nothing says how long it should be. How long it is is still worth to know.
            let want = self.all().iter().find(|w| w.nets == [net])?.clone();
            let length = want.length;
            return Some(Seen { lines: vec![(want, length)], has_goal: false, found: None });
        };
        let unit = own.iter().find_map(|&w| planner.unit_of(w));
        (planner.aim, planner.tuning) = (Some(*aim), self.tuning.clone());
        let (want, partner) = unit.unwrap_or((first, planner.wants[first].partner));
        let plan = unit.map(|u| planner.one(&mut self.router, u));
        self.router.start_over();
        let line = |w: usize| {
            let want = planner.wants[w].clone();
            let length = plan.as_ref().map_or(want.length, |p| p.lengths[w]);
            (want, length)
        };
        Some(Seen {
            lines: std::iter::once(want).chain(partner).map(line).collect(),
            has_goal: true,
            found: plan.as_ref().and_then(|p| p.found(&planner.wants)),
        })
    }
}
