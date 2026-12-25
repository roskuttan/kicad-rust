//! Finds the track that goes on where another one ends.

use crate::aim::{distance, track_length};
use crate::number;
use ecad_board::{Board, Track};
use ecad_geom::{Nm, Pt, Rect};
use ecad_rules::Item;
use ecad_shape::{Shape, Tree};

/// Ends count as joined up to this distance.
pub(crate) const TOLERANCE: Nm = 10_000;

/// The ends of all tracks of a board, each followed by the other end of the same track.
pub(crate) struct Tracks<'t> {
    all: &'t [Track],
    ids: Vec<u128>,
    ends: Tree,
}

/// Whether a point is at the start and at the end of a track.
pub(crate) fn ends_at(t: &Track, p: Pt) -> (bool, bool) {
    let is_near = |end| distance(end, p) <= TOLERANCE as f64;
    (is_near(t.start), is_near(t.end))
}

pub(crate) fn shape(t: &Track) -> Shape {
    t.arc().map_or_else(|| Shape::track(t.start, t.end, t.width), |arc| Shape::arc(arc, t.width))
}

impl<'t> Tracks<'t> {
    pub fn new(board: &'t Board) -> Tracks<'t> {
        let all = &board.tracks;
        let ends: Vec<Rect> = all.iter().flat_map(|t| [t.start, t.end]).map(|p| Rect::of([p])).collect();
        Tracks { all, ids: all.iter().map(|t| number(board, Item::Track(t))).collect(), ends: Tree::new(&ends) }
    }

    /// The longest track that touches `track` and ends at `end`, and whether it starts there.
    pub fn next(&self, track: &Track, source: &Track, end: Pt) -> Option<(&'t Track, bool)> {
        let mut near = self.ends.find(&Rect::of([end]).grown(TOLERANCE));
        near.iter_mut().for_each(|i| *i /= 2);
        near.dedup();
        let near = near.into_iter().map(|i| (&self.all[i], self.ids[i]));
        let fits = near.filter(|(t, _)| {
            let (at_start, at_end) = ends_at(t, end);
            t.layer == track.layer && t.node != source.node && (at_start || at_end) && shape(track).touches(&shape(t), 0)
        });
        let best = fits.reduce(|best, t| {
            let (old, new) = (track_length(best.0), track_length(t.0));
            if old > new || old == new && best.1 < t.1 { best } else { t }
        });
        best.map(|(t, _)| (t, !ends_at(t, end).1))
    }
}
