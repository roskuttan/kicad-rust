//! Keeps nets apart that touch on the page without being connected. Many programs only connect
//! wires where a dot or their data says so. KiCad connects a wire with everything that ends on it.

use crate::lines::{is_inside, is_near, touches};
use crate::schematic::{Label, Pen, Wire};
use ecad_geom::{Nm, Pt, Rect, pt};

/// Wires that are connected, and what hangs on them.
#[derive(Clone, Debug, Default)]
pub struct Segment {
    pub net: String,
    pub wires: Vec<Wire>,
    pub pins: Vec<Pt>,
    pub labels: Vec<Label>,
    /// Something else shows its name, such as a power symbol.
    pub named: bool,
    /// It ends on a bus.
    pub on_bus: bool,
}

/// The nets that had to change.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Apart {
    /// Their wires end a little earlier.
    pub shorter: Vec<String>,
    /// Their wires go around something.
    pub around: Vec<String>,
    /// Their wires still touch something else.
    pub touching: Vec<String>,
}

/// What does not belong to a net.
struct Others {
    wires: Vec<Wire>,
    /// Where wires connect to it.
    hot: Vec<Pt>,
}

impl Others {
    fn of(segments: &[Segment], nets: &[usize], open: &[Pt], net: usize) -> Others {
        let mut out = Others { wires: Vec::new(), hot: open.to_vec() };
        for (s, _) in segments.iter().zip(nets).filter(|(_, n)| **n != net) {
            out.wires.extend(&s.wires);
            out.hot
                .extend(s.wires.iter().flat_map(|w| [w.from, w.to]).chain(s.pins.iter().copied()));
        }
        out
    }

    fn touch(&self, p: Pt) -> bool {
        self.wires.iter().any(|w| touches(w, p)) || self.hot.iter().any(|h| is_near(*h, p))
    }
}

/// Separates what only touches. `open` are pins that no wire connects, and `parts` the places of
/// the parts, which wires that go around something avoid if they can.
pub fn keep_apart(segments: &mut [Segment], open: &[Pt], parts: &[Rect]) -> Apart {
    let mut out = Apart::default();
    let names: Vec<String> = segments.iter().map(|s| s.net.clone()).collect();
    // The number of the first segment stands for the net.
    let net = |i: usize| names.iter().position(|n| *n == names[i]).unwrap_or(i);
    let nets: Vec<usize> = (0..names.len()).map(net).collect();
    let tell = |list: &mut Vec<String>, net: usize| {
        if !list.contains(&names[net]) {
            list.push(names[net].clone());
        }
    };

    for i in 0..segments.len() {
        let others = Others::of(segments, &nets, open, nets[i]);
        for at in 0..segments[i].wires.len() {
            for far in [false, true] {
                let w = segments[i].wires[at];
                let (end, other) = if far { (w.to, w.from) } else { (w.from, w.to) };
                let own = &segments[i];
                let is_free = !own.pins.contains(&end)
                    && own.wires.iter().enumerate().all(|(k, w)| k == at || !touches(w, end));
                if !is_free || !others.touch(end) {
                    continue;
                }
                let d = other - end;
                let length = f64::from(d.x).hypot(f64::from(d.y));
                let part = (length / 4.0).min(635_000.0) / length;
                let by = pt((f64::from(d.x) * part) as Nm, (f64::from(d.y) * part) as Nm);
                let w = &mut segments[i].wires[at];
                if far {
                    w.to = end + by
                } else {
                    w.from = end + by
                }
                tell(&mut out.shorter, i);
            }
        }
    }

    for i in 0..segments.len() {
        let others = Others::of(segments, &nets, open, nets[i]);
        let mut wires = Vec::new();
        for w in std::mem::take(&mut segments[i].wires) {
            let spans = spans(&w, &others);
            if spans.is_empty() {
                wires.push(w);
                continue;
            }
            let Some(line) = go_around(&w, &spans, &others, parts) else {
                tell(&mut out.touching, i);
                wires.push(w);
                continue;
            };
            tell(&mut out.around, i);
            wires.extend(line.windows(2).map(|p| Wire { from: p[0], to: p[1], ..w }));
        }
        segments[i].wires = wires;
    }

    // Labels connect to every wire below them.
    for i in 0..segments.len() {
        if segments[i].labels.is_empty() {
            continue;
        }
        let others = Others::of(segments, &nets, open, nets[i]);
        for k in 0..segments[i].labels.len() {
            let at = segments[i].labels[k].at;
            let clear = |p: Pt| !others.touch(p);
            let own = &segments[i].wires;
            if clear(at) && (own.is_empty() || own.iter().any(|w| touches(w, at))) {
                continue;
            }
            let places = own.iter().flat_map(places).filter(|p| clear(*p));
            if let Some(p) = places.min_by(|a, b| a.distance(at).total_cmp(&b.distance(at))) {
                segments[i].labels[k].at = p;
            }
        }
    }
    out
}

/// Places on a wire where a label can be.
fn places(w: &Wire) -> impl Iterator<Item = Pt> {
    let length = w.from.distance(w.to);
    let steps = (length / f64::from(STEP)).ceil().max(1.0) as usize;
    let w = *w;
    (0..=steps).map(move |i| on(&w, (i as f64 * f64::from(STEP)).min(length)))
}

/// The usual distance of things on a page.
const STEP: Nm = 1_270_000;

/// How far along a wire a place is.
fn along(w: &Wire, p: Pt) -> f64 {
    let (d, v) = (w.to - w.from, p - w.from);
    let (dx, dy) = (f64::from(d.x), f64::from(d.y));
    (dx * f64::from(v.x) + dy * f64::from(v.y)) / dx.hypot(dy).max(1.0)
}

fn on(w: &Wire, t: f64) -> Pt {
    beside(w, t, 0.0)
}

/// The place `t` along a wire and `by` to its side.
fn beside(w: &Wire, t: f64, by: f64) -> Pt {
    let d = w.to - w.from;
    let (dx, dy) = (f64::from(d.x), f64::from(d.y));
    let length = dx.hypot(dy).max(1.0);
    let (ux, uy) = (dx / length, dy / length);
    w.from + pt((ux * t - uy * by).round() as Nm, (uy * t + ux * by).round() as Nm)
}

/// The parts of a wire that something of another net touches.
fn spans(w: &Wire, others: &Others) -> Vec<(f64, f64)> {
    let length = w.from.distance(w.to);
    let hot = others.hot.iter().filter(|p| is_inside(w, **p)).map(|p| along(w, *p));
    let mut all: Vec<(f64, f64)> = hot.map(|t| (t, t)).collect();
    // Wires that lie on each other over some length.
    for v in &others.wires {
        let line = |p: Pt| {
            let t = along(w, p);
            on(w, t).distance(p) < 2_000.0
        };
        if !line(v.from) || !line(v.to) {
            continue;
        }
        let (a, b) = (along(w, v.from), along(w, v.to));
        let (a, b) = (a.min(b).max(0.0), a.max(b).min(length));
        // One that is covered from end to end cannot leave the other one's line, but that one can.
        if b - a > 2_000.0 && b - a < length - 2_000.0 {
            all.push((a, b));
        }
    }
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    all
}

/// The corners of a line that leads around parts of a wire.
fn go_around(w: &Wire, spans: &[(f64, f64)], others: &Others, parts: &[Rect]) -> Option<Vec<Pt>> {
    let length = w.from.distance(w.to);
    let step = f64::from(STEP);
    let sides = [1.0, -1.0, 2.0, -2.0, 0.5, -0.5, 3.0, -3.0, 1.5, -1.5].map(|k| k * step);
    let mut found: Option<(usize, Vec<Pt>)> = None;
    for room in [step, step / 2.0, step / 4.0] {
        // Things near to each other are passed at once.
        let mut wide: Vec<(f64, f64)> = Vec::new();
        for (a, b) in spans {
            let before = if *a > 1_000.0 { (a - room).max(a / 2.0) } else { 0.0 };
            let after =
                if *b < length - 1_000.0 { (b + room).min((b + length) / 2.0) } else { length };
            match wide.last_mut() {
                Some(last) if before <= last.1 + 1_000.0 => last.1 = last.1.max(after),
                _ => wide.push((before, after)),
            }
        }
        let mut line = vec![w.from];
        let mut bad = 0;
        let mut done = true;
        for (a, b) in wide {
            let ways = sides.iter().filter_map(|by| {
                let way = [on(w, a), beside(w, a, *by), beside(w, b, *by), on(w, b)];
                let is_clear = is_clear(w, &way, others);
                let score =
                    way.windows(2).map(|p| parts.iter().filter(|r| crosses(r, p[0], p[1])).count());
                is_clear.then(|| (score.sum::<usize>(), way))
            });
            let Some((score, way)) = ways.min_by_key(|(score, _)| *score) else {
                done = false;
                break;
            };
            bad += score;
            line.extend(way);
        }
        line.push(w.to);
        line.dedup();
        if done && found.as_ref().is_none_or(|f| bad < f.0) {
            found = Some((bad, line));
        }
    }
    found.map(|(_, line)| line)
}

/// Whether nothing else touches a line. Its first and last place may be the ends of the wire,
/// which stay where they are.
fn is_clear(w: &Wire, line: &[Pt], others: &Others) -> bool {
    let mut corners = line.iter().filter(|p| **p != w.from && **p != w.to);
    let piece = |p: &[Pt]| Wire { from: p[0], to: p[1], bus: false, pen: Pen::default() };
    !corners.any(|p| others.touch(*p))
        && line.windows(2).map(piece).all(|w| !others.hot.iter().any(|h| is_inside(&w, *h)))
}

/// Whether a straight line leads through a box. Slanted ones count by their own box.
fn crosses(r: &Rect, a: Pt, b: Pt) -> bool {
    a.x.min(b.x) < r.max.x
        && a.x.max(b.x) > r.min.x
        && a.y.min(b.y) < r.max.y
        && a.y.max(b.y) > r.min.y
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lines::cut;
    use crate::schematic::{Direction, LabelKind, TextStyle, Way};

    const MM: Nm = 1_270_000;

    fn wire(a: (Nm, Nm), b: (Nm, Nm)) -> Wire {
        let at = |(x, y)| pt(x * MM, y * MM);
        Wire { from: at(a), to: at(b), bus: false, pen: Pen::default() }
    }

    fn segment(net: &str, wires: &[Wire], pins: &[(Nm, Nm)]) -> Segment {
        let pins = pins.iter().map(|(x, y)| pt(x * MM, y * MM)).collect();
        Segment { net: net.to_owned(), wires: wires.to_vec(), pins, ..Segment::default() }
    }

    /// Whether KiCad would connect two of them.
    fn meet(a: &Segment, b: &Segment) -> bool {
        let ends = |s: &Segment| -> Vec<Pt> {
            s.wires.iter().flat_map(|w| [w.from, w.to]).chain(s.pins.iter().copied()).collect()
        };
        ends(a).iter().any(|p| b.wires.iter().any(|w| touches(w, *p)) || ends(b).contains(p))
            || ends(b).iter().any(|p| a.wires.iter().any(|w| touches(w, *p)))
    }

    #[test]
    fn a_wire_goes_around_a_pin() {
        let mut all = [
            segment("A", &[wire((0, 0), (10, 0))], &[(0, 0), (10, 0)]),
            segment("B", &[wire((0, -8), (0, 8))], &[(0, -8), (0, 8)]),
        ];
        let body = Rect::of([pt(-6 * MM, -MM), pt(-MM / 2, MM)]);
        let out = keep_apart(&mut all, &[], &[body]);
        assert_eq!(out.around, ["B"]);
        assert!(out.touching.is_empty() && !meet(&all[0], &all[1]));
        // On the side where no part is.
        assert!(all[1].wires.iter().all(|w| w.from.x >= 0 && w.to.x >= 0), "{:?}", all[1].wires);
        let whole = cut(all[1].wires.clone(), &[]);
        assert!(
            whole.first().unwrap().from == pt(0, -8 * MM)
                && whole.last().unwrap().to == pt(0, 8 * MM)
        );
    }

    #[test]
    fn free_ends_get_shorter_and_open_pins_stay_open() {
        let mut all = [
            segment("A", &[wire((0, 0), (10, 0))], &[(0, 0)]),
            segment("B", &[wire((10, -8), (10, 8))], &[(10, -8), (10, 8)]),
        ];
        let open = pt(10 * MM, 4 * MM);
        let out = keep_apart(&mut all, &[open], &[]);
        assert_eq!((out.shorter, out.around), (vec!["A".to_owned()], vec!["B".to_owned()]));
        assert!(!meet(&all[0], &all[1]) && !all[1].wires.iter().any(|w| touches(w, open)));
    }

    #[test]
    fn wires_on_each_other_part() {
        let mut all = [
            segment("A", &[wire((0, 0), (10, 0))], &[(0, 0), (10, 0)]),
            segment("B", &[wire((5, 0), (15, 0))], &[(5, 0), (15, 0)]),
            segment("C", &[wire((0, 20), (10, 20))], &[(0, 20), (10, 20)]),
            segment("D", &[wire((3, 20), (7, 20))], &[(3, 20), (7, 20)]),
        ];
        let out = keep_apart(&mut all, &[], &[]);
        assert!(out.touching.is_empty(), "{out:?}");
        for (i, a) in all.iter().enumerate() {
            assert!(!all[..i].iter().any(|b| meet(a, b)), "{all:?}");
        }
    }

    #[test]
    fn labels_leave_crossings() {
        let mut a = segment("A", &[wire((0, 0), (10, 0))], &[(0, 0), (10, 0)]);
        a.labels.push(Label {
            kind: LabelKind::Local,
            name: "A".to_owned(),
            at: pt(5 * MM, 0),
            way: Way::Right,
            direction: Direction::Passive,
            style: TextStyle::default(),
        });
        let mut all = [a, segment("B", &[wire((5, -8), (5, 8))], &[(5, -8), (5, 8)])];
        assert_eq!(keep_apart(&mut all, &[], &[]), Apart::default());
        assert!([4, 6].map(|x| pt(x * MM, 0)).contains(&all[0].labels[0].at));
    }
}
