//! Places on a schematic page that wires can be joined to, and ways for wires between them.

use crate::change::nearest;
use crate::pages::{PAGE_GRID, Pages};
use ecad_geom::{Pt, pt};
use ecad_schematic::Others;

/// What is at a place.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum On {
    Pin,
    SheetPin,
    /// The end of a wire, a label or a dot.
    Joint,
    /// Somewhere along a wire.
    Wire,
    BusEnd,
    Bus,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Spot {
    pub at: Pt,
    pub on: Option<On>,
    /// The way that leads out of a symbol or sheet, one unit long.
    pub out: Option<Pt>,
    /// The symbol and pin.
    pub pin: Option<(u32, u32)>,
}

impl Spot {
    fn new(at: Pt, on: On) -> Spot {
        Spot { at, on: Some(on), out: None, pin: None }
    }

    /// A place with nothing to join.
    pub fn free(at: Pt) -> Spot {
        Spot { at, on: None, out: None, pin: None }
    }

    /// Whether a wire is joined to something here.
    pub fn joins(&self) -> bool {
        self.on.is_some()
    }

    pub fn on_bus(&self) -> bool {
        matches!(self.on, Some(On::Bus | On::BusEnd))
    }
}

/// The ends of all pins, wires and buses, and all labels and dots.
pub(crate) fn ends(pages: &Pages) -> Vec<Spot> {
    let mut all = Vec::new();
    each(pages, |_| true, |spot| all.push(spot));
    all
}

/// The place nearest to `at` that something can be joined to, if there is one within reach.
pub(crate) fn find(pages: &Pages, at: Pt, reach: f64) -> Option<Spot> {
    let mut best: Option<(f64, Spot)> = None;
    let mut look = |spot: Spot, handicap: f64| {
        let d = spot.at.distance(at);
        if d <= reach && best.is_none_or(|(b, _)| d + handicap < b) {
            best = Some((d + handicap, spot));
        }
    };
    // Pins win over what is joined to them, and ends win over the wire itself.
    each(
        pages,
        |symbol| symbol.distance(at) <= 200e6,
        |spot| {
            let is_pin = matches!(spot.on, Some(On::Pin | On::SheetPin));
            look(spot, if is_pin { 0.0 } else { reach * 0.01 });
        },
    );
    for l in &pages.page().lines {
        if let Some(p) = along(l.from, l.to, at) {
            look(Spot::new(p, if l.is_bus { On::Bus } else { On::Wire }), reach * 0.4);
        }
    }
    best.map(|(_, spot)| spot)
}

/// Gives the pins first, but only those of symbols that are near.
fn each(pages: &Pages, is_near: impl Fn(Pt) -> bool, mut look: impl FnMut(Spot)) {
    let page = pages.page();
    for (i, s) in (0u32..).zip(&page.symbols) {
        if !is_near(s.at) {
            continue;
        }
        let Some(lib) = page.lib(s) else { continue };
        let unit = pages.part(i).unit;
        for (k, p) in lib.pins.iter().enumerate() {
            let other = (p.unit != 0 && p.unit != unit) || (p.body != 0 && p.body != s.body);
            if other || p.hidden {
                continue;
            }
            let into = match p.angle {
                90 => pt(0, -1),
                180 => pt(-1, 0),
                270 => pt(0, 1),
                _ => pt(1, 0),
            };
            let into = s.turn.apply(into);
            let out = Some(pt(-into.x, -into.y));
            let pin = Some((i, k as u32));
            look(Spot { at: s.place(k, p).at, on: Some(On::Pin), out, pin });
        }
    }
    for s in &page.sheets {
        for p in &s.pins {
            let out = match p.at {
                q if q.x == s.at.x => pt(-1, 0),
                q if q.x == s.at.x + s.size.x => pt(1, 0),
                q if q.y == s.at.y => pt(0, -1),
                _ => pt(0, 1),
            };
            look(Spot { out: Some(out), ..Spot::new(p.at, On::SheetPin) });
        }
    }
    for l in &page.lines {
        let end = if l.is_bus { On::BusEnd } else { On::Joint };
        look(Spot::new(l.from, end));
        look(Spot::new(l.to, end));
    }
    let ends = page.bus_entries.iter().flat_map(|e| [e.from, e.to]);
    let marks = page.labels.iter().map(|l| l.at).chain(page.junctions.iter().map(|j| j.at));
    ends.chain(marks).for_each(|p| look(Spot::new(p, On::Joint)));
}

/// The point of the grid on a level or upright line that is nearest to `at`.
fn along(from: Pt, to: Pt, at: Pt) -> Option<Pt> {
    let on = |v: i32, a: i32, b: i32| nearest(v as f64, PAGE_GRID).clamp(a.min(b), a.max(b));
    match (from.x == to.x, from.y == to.y) {
        (false, true) => Some(pt(on(at.x, from.x, to.x), from.y)),
        (true, false) => Some(pt(from.x, on(at.y, from.y, to.y))),
        _ => None,
    }
}

/// How a wire gets from one place to another.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Wish {
    /// Starts level if nothing else decides.
    pub level: bool,
    /// Goes the other way around.
    pub flip: bool,
    /// Where the part before came from, seen from the last corner. It does not go back there.
    pub back: Pt,
}

/// The corners of a wire with level and upright parts, with its end. It leaves pins straight and
/// comes straight to them.
pub(crate) fn way(from: Spot, to: Spot, wish: Wish) -> Vec<Pt> {
    let (a, b) = (from.at, to.at);
    let d = b - a;
    if d == pt(0, 0) {
        return Vec::new();
    }
    if d.x == 0 || d.y == 0 {
        return vec![b];
    }
    // Level, unless that would run back over the symbol.
    let level = |out: Pt, d: Pt| {
        let ahead = out.x as i64 * d.x as i64 + out.y as i64 * d.y as i64 > 0;
        (out.x != 0) == ahead
    };
    let last = to.out.map(|o| level(o, pt(-d.x, -d.y)));
    let first = match from.out {
        Some(o) => level(o, d),
        None => {
            let first = last.map_or(wish.level, |l| !l);
            let returns = |a: i32, b: i32| a as i64 * b as i64 > 0;
            let (x, y) = (returns(wish.back.x, d.x), returns(wish.back.y, d.y));
            if first { !x } else { y }
        }
    };
    let first = first != wish.flip;
    if last == Some(first) {
        // Two corners half way.
        let middle = |a: i32, b: i32| nearest((a as f64 + b as f64) / 2.0, PAGE_GRID);
        return match first {
            true => {
                let x = middle(a.x, b.x);
                vec![pt(x, a.y), pt(x, b.y), b]
            }
            false => {
                let y = middle(a.y, b.y);
                vec![pt(a.x, y), pt(b.x, y), b]
            }
        };
    }
    vec![if first { pt(b.x, a.y) } else { pt(a.x, b.y) }, b]
}

/// The same, but it joins nothing on the way. If the simple way would, it bends otherwise or leads
/// around. A straight wire is left as it is if it ends at nothing, or by a wish to flip it.
pub(crate) fn way_past(from: Spot, to: Spot, wish: Wish, others: &Others) -> Vec<Pt> {
    let plain = way(from, to, wish);
    let d = to.at - from.at;
    if plain.is_empty() || ((d.x == 0 || d.y == 0) && (wish.flip || !to.joins())) {
        return plain;
    }
    let whole = |way: &[Pt]| [&[from.at], way].concat();
    let mut simple = vec![whole(&plain)];
    // Not where it could run back over the part before.
    if wish.back == pt(0, 0) {
        simple.push(whole(&way(from, to, Wish { flip: !wish.flip, ..wish })));
    }
    others.way([from.at, to.at], &simple).map_or(plain, |w| w[1..].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    const G: i32 = PAGE_GRID as i32;
    const WISH: Wish = Wish { level: true, flip: false, back: Pt { x: 0, y: 0 } };

    fn at(x: i32, y: i32) -> Spot {
        Spot::free(pt(x * G, y * G))
    }

    fn pin(x: i32, y: i32, out: Pt) -> Spot {
        Spot { out: Some(out), ..Spot::new(pt(x * G, y * G), On::Pin) }
    }

    fn corners(from: Spot, to: Spot, wish: Wish) -> Vec<(i32, i32)> {
        way(from, to, wish).iter().map(|p| (p.x / G, p.y / G)).collect()
    }

    #[test]
    fn wires_have_one_corner_between_free_places() {
        assert_eq!(corners(at(0, 0), at(4, 0), WISH), [(4, 0)]);
        assert_eq!(corners(at(0, 0), at(4, 3), WISH), [(4, 0), (4, 3)]);
        assert_eq!(corners(at(0, 0), at(4, 3), Wish { flip: true, ..WISH }), [(0, 3), (4, 3)]);
        assert_eq!(corners(at(1, 1), at(1, 1), WISH), []);
    }

    #[test]
    fn wires_leave_pins_and_meet_them_straight() {
        let (right, left, up) = (pt(1, 0), pt(-1, 0), pt(0, -1));
        // Between two parts next to each other.
        let z = corners(pin(0, 0, right), pin(8, 4, left), WISH);
        assert_eq!(z, [(4, 0), (4, 4), (8, 4)]);
        assert_eq!(corners(at(0, 0), pin(4, 4, left), WISH), [(0, 4), (4, 4)]);
        assert_eq!(corners(pin(0, 0, up), at(4, -4), WISH), [(0, -4), (4, -4)]);
        // Nor back over the part before, also where that needs one more corner.
        let back = |x, y| Wish { back: pt(x, y), ..WISH };
        assert_eq!(corners(at(0, 0), at(4, 4), back(9, 0)), [(0, 4), (4, 4)]);
        let z = corners(at(0, 0), pin(8, 4, left), back(0, 9));
        assert_eq!(z, [(4, 0), (4, 4), (8, 4)]);
        // Not back over the symbol.
        assert_eq!(corners(pin(0, 0, right), at(-4, 4), WISH), [(0, 4), (-4, 4)]);
    }
}
