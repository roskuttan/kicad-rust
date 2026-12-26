//! The wish that keeps a part where it is now, for people who put it there by hand.

use crate::edge::{direction, facing};
use crate::problem::{BACK, FRONT, pad_box};
use crate::region::Region;
use crate::wish::{Spot, Wish, is_at};
use ecad_board::{Board, Footprint, Layer};
use ecad_geom::{Angle, MM, Pt, Rect, pt};
use ecad_roles::Kind;
use ecad_shape::closed::board_area;

/// So near to its place at the edge, in millimetres, a socket counts as standing there.
const TOUCHES: f64 = 0.05;

/// A board with an edge, from which places are measured.
pub struct Here(Region);

/// As a file has it, without the crumbs of arithmetic.
fn tidy(mm: f64) -> f64 {
    let v = (mm * 1000.0).round() / 1000.0;
    if v == 0.0 { 0.0 } else { v }
}

impl Here {
    /// `None` as long as the board has no closed edge.
    pub fn of(board: &Board) -> Option<Here> {
        let closed = board_area(board, 5_000);
        (closed.is_good && !closed.area.is_empty()).then(|| Here(Region::new(&closed.area, &[])))
    }

    /// The wish for where a part is now. A socket at the edge stays at the edge, also on a board of
    /// another size.
    pub fn wish(&self, f: &Footprint) -> Wish {
        let from = self.0.bounds.min;
        let mm = |v: i32| tidy(f64::from(v) / f64::from(MM));
        let at = f.transform.translate - from;
        let spot = self.at_edge(f).map(|(quarter, pins)| {
            let along = if quarter & 1 == 0 { pins.y - from.y } else { pins.x - from.x };
            Spot::Edge(quarter, Some(mm(along)))
        });
        Wish {
            // A socket that looks over its edge can only be turned one way.
            turned: spot.is_none().then(|| tidy(f.transform.rotate.0.rem_euclid(360.0))),
            spot: Some(spot.unwrap_or(Spot::At(mm(at.x), mm(at.y)))),
            side: Some(if f.side == Layer::B_CU { BACK } else { FRONT }),
        }
    }

    /// The edge that a socket looks over, and the middle of its pins.
    fn at_edge(&self, f: &Footprint) -> Option<(u8, Pt)> {
        // Only where its footprint shows the edge. Others can be moved by a hair when one goes by that.
        let facing = facing(f, Kind::Connector).filter(|k| k.is_drawn)?;
        let pads = f.pads.iter().map(|p| pad_box(f, Angle::ZERO, p)).fold(Rect::EMPTY, |a, b| a.union(b));
        let pins = crate::state::middle(&pads);
        let d = direction(facing.quarter);
        let front = if d.x != 0 { pt(d.x * facing.at, pins.y) } else { pt(pins.x, d.y * facing.at) };
        let (front, pins) = (f.transform.apply(front), f.transform.apply(pins));
        let ahead = front - pins;
        let quarter = (0..4).find(|&q| {
            let d = direction(q);
            let (along, across) = if d.x != 0 { (ahead.x * d.x, ahead.y) } else { (ahead.y * d.y, ahead.x) };
            along > 0 && across.abs() < 10
        })?;
        (self.0.to_edge(front, quarter).abs() < TOUCHES).then_some((quarter, pins))
    }

    /// Whether a part is where this wish wants it.
    pub fn holds(&self, f: &Footprint, wish: &Wish) -> bool {
        is_there(f, wish, Some(&self.0))
    }
}

/// Whether a part is where this wish wants it, as far as that can be told without an edge.
pub(crate) fn is_there(f: &Footprint, wish: &Wish, region: Option<&Region>) -> bool {
    wish.side.is_none_or(|s| (s == BACK) == (f.side == Layer::B_CU))
        && wish.turned.is_none_or(|a| ((a - f.transform.rotate.0 + 180.0).rem_euclid(360.0) - 180.0).abs() < 0.5)
        && region.is_none_or(|r| is_at(f, wish.spot, r))
}
