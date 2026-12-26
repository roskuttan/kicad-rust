//! Where a person wants a part, as its field `Placement` says it: "left edge", "at 10 5 turned 90",
//! "back". The field may come from the schematic, so it holds for every board that is made of it.

use crate::problem::{BACK, FRONT, Part, Place};
use crate::region::Region;
use crate::edge::{direction, far_side, facing};
use ecad_board::{Board, Footprint, Layer};
use ecad_geom::{MM, Nm, Pt, Rect, pt};
use ecad_roles::Kind;
use ecad_sexpr::NodeId;
use ecad_shape::closed::{board_area, courtyard};
use std::fmt;
use std::str::FromStr;

/// The field of a symbol or footprint that says it.
pub const FIELD: &str = "Placement";

const EDGES: [&str; 4] = ["right", "top", "left", "bottom"];
/// Words that may be there and say nothing more.
const FILLERS: [&str; 9] = ["edge", "side", "the", "from", "of", "and", "mm", "degrees", "on"];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Spot {
    /// At an edge of the board, given in quarter turns counterclockwise from the right one, and so many
    /// millimetres from its upper or left end.
    Edge(u8, Option<f64>),
    /// The part's origin is so many millimetres right of the board's left end and below its upper end.
    At(f64, f64),
    Middle,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Wish {
    pub spot: Option<Spot>,
    /// [`FRONT`] or [`BACK`].
    pub side: Option<usize>,
    /// The angle of the part in degrees, as KiCad shows it.
    pub turned: Option<f64>,
}

impl FromStr for Wish {
    type Err = String;

    fn from_str(text: &str) -> Result<Wish, String> {
        let lower = text.to_lowercase().replace([',', ';', '/', '(', ')', '°'], " ");
        let words = lower.split_whitespace().filter(|w| !FILLERS.contains(w));
        let words: Vec<&str> = words.collect();
        let number = |i: usize| words.get(i).and_then(|w| w.trim_end_matches("mm").parse::<f64>().ok()).filter(|n| n.abs() <= 1000.0);
        let (mut wish, mut i) = (Wish::default(), 0);
        let put = |wish: &mut Wish, spot| match wish.spot.replace(spot) {
            Some(_) => Err("a part can only be at one place".to_owned()),
            None => Ok(()),
        };
        while let Some(&word) = words.get(i) {
            i += 1;
            match word {
                "front" => wish.side = Some(FRONT),
                "back" => wish.side = Some(BACK),
                "middle" | "center" | "centre" => put(&mut wish, Spot::Middle)?,
                "at" => {
                    let (Some(x), Some(y)) = (number(i), number(i + 1)) else {
                        return Err("after \"at\" come two numbers, from the left and from the top of the board".into());
                    };
                    put(&mut wish, Spot::At(x, y))?;
                    i += 2;
                }
                "turned" => {
                    wish.turned = Some(number(i).ok_or("after \"turned\" comes an angle in degrees")?);
                    i += 1;
                }
                _ => {
                    let Some(quarter) = EDGES.iter().position(|e| *e == word) else {
                        return Err(format!("\"{word}\" says no place; use left, right, top, bottom, middle, at X Y, front, back, turned ANGLE"));
                    };
                    put(&mut wish, Spot::Edge(quarter as u8, number(i)))?;
                    i += usize::from(number(i).is_some());
                }
            }
        }
        if wish.turned.is_some() && wish.spot.is_none() {
            return Err("an angle alone is not enough; say where the part is too, or lock it on the board".into());
        }
        Ok(wish)
    }
}

impl fmt::Display for Wish {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let mut words = Vec::new();
        match self.spot {
            Some(Spot::Edge(q, along)) => {
                words.push(format!("{} edge", EDGES[usize::from(q & 3)]));
                words.extend(along.map(|a| format!("{a}")));
            }
            Some(Spot::At(x, y)) => words.push(format!("at {x} {y}")),
            Some(Spot::Middle) => words.push("middle".into()),
            None => {}
        }
        words.extend(self.side.map(|s| ["front", "back"][s].to_owned()));
        words.extend(self.turned.map(|a| format!("turned {a}")));
        f.write_str(&words.join(" "))
    }
}

/// What the field of a footprint says. `None` if there is none, or if it is empty.
pub fn wish(f: &Footprint) -> Option<Result<Wish, String>> {
    let read = f.field(FIELD)?.parse::<Wish>();
    (read != Ok(Wish::default())).then_some(read)
}

fn nm(mm: f64) -> Nm {
    (mm * f64::from(MM)).round() as Nm
}

impl Wish {
    /// The width and height that a new board needs at least for it, in millimetres. `size` is that of
    /// the part.
    pub(crate) fn least(&self, size: (f64, f64)) -> (f64, f64) {
        let half = size.0.max(size.1) / 2.0;
        match self.spot {
            Some(Spot::At(x, y)) => (x + half, y + half),
            Some(Spot::Edge(q, Some(along))) if q & 1 == 0 => (0.0, along + half),
            Some(Spot::Edge(_, Some(along))) => (along + half, 0.0),
            _ => (0.0, 0.0),
        }
    }
}

/// Puts the parts whose place is settled where they are wanted. They stay there.
pub(crate) fn settle(parts: &mut [Part], region: &Region) {
    let b = region.bounds;
    for part in parts.iter_mut().filter(|p| !p.is_fixed && p.ride.is_none()) {
        let Some(wish) = part.wish else { continue };
        let own = part.home.pose;
        let turns = |all: bool| (0..4).map(move |q| own & 4 | (own + q) & 3).take(if all && wish.turned.is_none() { 4 } else { 1 });
        let place = match wish.spot {
            Some(Spot::At(..) | Spot::Middle) => {
                let at = match wish.spot {
                    Some(Spot::At(x, y)) => b.min + pt(nm(x), nm(y)),
                    _ => crate::state::middle(&b),
                };
                // A socket near an edge looks off the board.
                let looks = part.edge.as_ref().filter(|e| e.is_facing);
                let far = |pose: &u8| looks.map_or(f64::INFINITY, |e| e.cost(region, Place { at, pose: *pose }) / e.weight);
                let best = turns(true).min_by(|a, b| far(a).total_cmp(&far(b))).filter(|p| far(p) < NEAR);
                Place { at, pose: best.unwrap_or(own) }
            }
            Some(Spot::Edge(quarter, Some(along))) => {
                let Some(edge) = &part.edge else { continue };
                let extra = |pose: &u8| edge.fronts[usize::from(*pose)][0].extra;
                let Some(pose) = turns(true).min_by(|a, b| extra(a).total_cmp(&extra(b))) else { continue };
                let front = edge.fronts[usize::from(pose)][0].at;
                let middle = crate::state::middle(&b);
                let at = match quarter & 1 {
                    0 => pt(middle.x, b.min.y + nm(along) - front.y),
                    _ => pt(b.min.x + nm(along) - front.x, middle.y),
                };
                edge.at_edge(region, Place { at, pose }, 0)
            }
            _ => continue,
        };
        part.home = place;
        part.is_fixed = true;
        part.edge = None;
    }
}

/// So near to an edge, in millimetres, a socket that was given a place looks off the board there.
const NEAR: f64 = 15.0;

/// Something about a part that is not as a person wants it.
#[derive(Clone, PartialEq, Debug)]
pub struct Broken {
    pub node: NodeId,
    pub text: String,
}

/// So far from its edge a part still counts as standing there, in millimetres: also on round boards and
/// where the edge has a gap for it.
const AT_EDGE: f64 = 2.5;

/// The parts of a finished board that are not where their field wants them.
pub fn misplaced(board: &Board) -> Vec<Broken> {
    let wishes = board.footprints.iter().filter_map(|f| Some((f, wish(f)?)));
    let wishes: Vec<_> = wishes.collect();
    if wishes.is_empty() {
        return Vec::new();
    }
    let closed = board_area(board, 5_000);
    let region = (closed.is_good && !closed.area.is_empty()).then(|| Region::new(&closed.area, &[]));
    let mut out = Vec::new();
    for (f, wish) in wishes {
        let name = f.reference();
        let mut tell = |text: String| out.push(Broken { node: f.node, text });
        let wish = match wish {
            Ok(wish) => wish,
            Err(e) => {
                let said = f.field(FIELD).unwrap_or_default();
                tell(format!("The field {FIELD} of {name} says \"{said}\", which cannot be read: {e}"));
                continue;
            }
        };
        let is_there = wish.side.is_none_or(|s| (s == BACK) == (f.side == Layer::B_CU))
            && wish.turned.is_none_or(|a| ((a - f.transform.rotate.0 + 180.0).rem_euclid(360.0) - 180.0).abs() < 0.5)
            && region.as_ref().is_none_or(|r| is_at(f, wish.spot, r));
        if !is_there {
            tell(format!("{name} is not where its field {FIELD} wants it: {wish}"));
        } else if wish.spot.is_some() && closed.is_good && !closed.area.is_empty() {
            let points = Rect::of(f.pads.iter().map(|p| p.position));
            let middle = if points.is_empty() { f.transform.translate } else { crate::state::middle(&points) };
            if !closed.area.contains(middle) {
                tell(format!("{name} is off the board, as its field {FIELD} wants it: {wish}"));
            }
        }
    }
    out
}

fn is_at(f: &Footprint, spot: Option<Spot>, region: &Region) -> bool {
    let b = &region.bounds;
    let at = f.transform.translate;
    let near = |p: Pt| at.distance(p) < 0.03 * f64::from(MM);
    match spot {
        None => true,
        Some(Spot::At(x, y)) => near(b.min + pt(nm(x), nm(y))),
        Some(Spot::Middle) => near(crate::state::middle(b)),
        Some(Spot::Edge(quarter, along)) => {
            let side = if f.side == Layer::B_CU { Layer::B_COURTYARD } else { Layer::F_COURTYARD };
            let pads = Rect::of(f.pads.iter().map(|p| p.position));
            let yard = courtyard(f, side).area.bounds();
            let own = if yard.is_empty() { pads } else { yard };
            let own = if own.is_empty() { crate::art::printed(f) } else { own };
            let own = if own.is_empty() { Rect::of([at]) } else { own };
            let middle = crate::state::middle(&own);
            let d = direction(quarter);
            // Its middle has to be on the board, and one of its three points ahead at the edge.
            let (ahead, half) = (far_side(&own, quarter), if d.x != 0 { own.size().1 } else { own.size().0 } as Nm / 2);
            let front = if d.x != 0 { pt(d.x * ahead, middle.y) } else { pt(middle.x, d.y * ahead) };
            let beside = direction(quarter + 1);
            let points = [-1, 0, 1].map(|s| front + pt(beside.x * s * half, beside.y * s * half));
            // Sockets may reach out, as far as their footprint says.
            let drawn = facing(f, Kind::Connector).map_or(0.0, |k| f64::from(k.at.abs()) / 1e6);
            let is_near = points.iter().any(|&p| (-AT_EDGE - drawn..AT_EDGE).contains(&region.to_edge(p, quarter)));
            let pins = crate::state::middle(&if pads.is_empty() { own } else { pads });
            let is_along = along.is_none_or(|a| {
                let is = if d.x != 0 { pins.y - b.min.y } else { pins.x - b.min.x };
                let body = if d.x != 0 { middle.y - b.min.y } else { middle.x - b.min.x };
                [is, body].iter().any(|v| (f64::from(*v) / f64::from(MM) - a).abs() < 1.0)
            });
            is_near && is_along
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_people_write() {
        let read = |t: &str| t.parse::<Wish>().map(|w| w.to_string());
        assert_eq!(read("Left edge").unwrap(), "left edge");
        assert_eq!(read("top, 12.5mm from the left end").unwrap_err().split(';').next(), Some("a part can only be at one place"));
        assert_eq!(read("top edge 12.5 mm, back").unwrap(), "top edge 12.5 back");
        assert_eq!(read("at 10, 5 turned 90°").unwrap(), "at 10 5 turned 90");
        assert_eq!(read("middle front").unwrap(), "middle front");
        assert_eq!(read("").unwrap(), "");
        for bad in ["at 10", "turned 90", "somewhere", "left right", "at x y"] {
            assert!(read(bad).is_err(), "{bad}");
        }
    }
}
