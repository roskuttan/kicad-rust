//! What makes a page hard to read. This looks at the drawing only, so it also judges what
//! [`crate::tidy`] does without knowing how.

use crate::model::is_corner;
use crate::picture::{Piece, What, overlap, passes, pieces};
use ecad_geom::{MM, Nm, Pt, Rect};
use ecad_schematic::Design;
use ecad_sexpr::NodeId;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum FaultKind {
    /// Two texts lie on each other.
    TextOnText,
    /// A text lies on a part it does not belong to.
    TextOnPart,
    WireThroughText,
    WireThroughPart,
    PartOnPart,
    /// Two wires cross that are not connected.
    Crossing,
    /// Four wires meet at one dot, which looks like a crossing.
    FourWays,
    SlantedWire,
}

impl FaultKind {
    pub const ALL: [FaultKind; 8] = [
        FaultKind::TextOnText,
        FaultKind::TextOnPart,
        FaultKind::WireThroughText,
        FaultKind::WireThroughPart,
        FaultKind::PartOnPart,
        FaultKind::Crossing,
        FaultKind::FourWays,
        FaultKind::SlantedWire,
    ];

    /// How much it disturbs.
    pub fn weight(self) -> f64 {
        match self {
            FaultKind::PartOnPart | FaultKind::WireThroughPart => 5.0,
            FaultKind::TextOnText | FaultKind::TextOnPart | FaultKind::WireThroughText => 3.0,
            FaultKind::FourWays | FaultKind::SlantedWire => 1.0,
            FaultKind::Crossing => 1.0,
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            FaultKind::TextOnText => "texts on each other",
            FaultKind::TextOnPart => "texts on other parts",
            FaultKind::WireThroughText => "wires through texts",
            FaultKind::WireThroughPart => "wires through parts",
            FaultKind::PartOnPart => "parts on each other",
            FaultKind::Crossing => "crossing wires",
            FaultKind::FourWays => "four wires at one dot",
            FaultKind::SlantedWire => "slanted wires",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Fault {
    pub kind: FaultKind,
    pub at: Pt,
    /// The one or two items it is about.
    pub items: Vec<NodeId>,
}

#[derive(Clone, Debug, Default)]
pub struct Faults {
    pub all: Vec<Fault>,
    /// The corners of all wires.
    pub bends: usize,
    /// In millimetres.
    pub wire: f64,
}

impl Faults {
    pub fn count(&self, kind: FaultKind) -> usize {
        self.all.iter().filter(|f| f.kind == kind).count()
    }

    /// One number for how hard the page is to read. 0 is best.
    pub fn score(&self) -> f64 {
        self.all.iter().map(|f| f.kind.weight()).sum()
    }
}

/// Letters are drawn with room around them, so a bit of overlap is not seen.
const HAIR: Nm = MM / 4;

/// Looks at the page that `sheet` shows.
pub fn faults(design: &Design, sheet: usize) -> Faults {
    let mut out = Faults::default();
    let all = pieces(design, sheet);
    let middle = |a: &Rect, b: &Rect| {
        let (x, y) = (a.min.x.max(b.min.x), a.min.y.max(b.min.y));
        let (r, d) = (a.max.x.min(b.max.x), a.max.y.min(b.max.y));
        ecad_geom::pt(x + (r - x) / 2, y + (d - y) / 2)
    };

    // Sorted by their left edge, each has to look only at those that begin before it ends.
    let mut order: Vec<&Piece> = all.iter().collect();
    order.sort_by_key(|p| p.area.min.x);
    let mut seen: HashSet<(FaultKind, NodeId, NodeId)> = HashSet::new();
    for (i, a) in order.iter().enumerate() {
        for b in order[i + 1..].iter().take_while(|b| b.area.min.x < a.area.max.x) {
            if !overlap(&a.area, &b.area, HAIR) {
                continue;
            }
            let own = a.owner == b.owner;
            let kind = match (a.what.is_text(), b.what.is_text()) {
                (true, true) if own && a.what == What::PinText && b.what == What::PinText => {
                    continue;
                }
                (true, true) => FaultKind::TextOnText,
                (false, false) if own || a.what == What::Pin || b.what == What::Pin => continue,
                (false, false) => FaultKind::PartOnPart,
                _ if own => continue,
                _ => FaultKind::TextOnPart,
            };
            // Things inside a large symbol, such as the outline of a module, are meant to be there.
            let (small, large) = if size(&a.area) < size(&b.area) { (a, b) } else { (b, a) };
            let is_frame =
                large.what == What::Body && size(&large.area) > 100.0 * size(&small.area).max(1.0);
            if is_frame && kind != FaultKind::TextOnText {
                continue;
            }
            if seen.insert((kind, a.node.min(b.node), a.node.max(b.node))) {
                out.all.push(Fault {
                    kind,
                    at: middle(&a.area, &b.area),
                    items: vec![a.node, b.node],
                });
            }
        }
    }

    let page = design.page(sheet);
    let wires: Vec<_> = page.lines.iter().filter(|l| l.from != l.to).collect();
    for l in &wires {
        let line = [l.from, l.to];
        for p in &all {
            let hair = if p.what.is_text() { HAIR } else { HAIR * 2 };
            let area = p.area.grown(-hair);
            if area.is_empty() || !passes(line, &area) {
                continue;
            }
            let kind = match p.what {
                What::Body => FaultKind::WireThroughPart,
                What::Pin => continue,
                _ => FaultKind::WireThroughText,
            };
            if seen.insert((kind, l.node, p.node)) {
                let at = middle(&Rect::of(line), &area);
                out.all.push(Fault { kind, at, items: vec![l.node, p.node] });
            }
        }
        if l.from.x != l.to.x && l.from.y != l.to.y && !is_corner(l.from, l.to) {
            out.all.push(Fault { kind: FaultKind::SlantedWire, at: l.from, items: vec![l.node] });
        }
        out.wire += l.from.distance(l.to) / f64::from(MM);
    }

    let level = wires.iter().filter(|l| l.from.y == l.to.y);
    let upright: Vec<_> = wires.iter().filter(|l| l.from.x == l.to.x).collect();
    let mut dots: HashSet<Pt> = page.junctions.iter().map(|j| j.at).collect();
    dots.extend(page.missing_junctions());
    for a in level {
        let (x0, x1) = (a.from.x.min(a.to.x), a.from.x.max(a.to.x));
        for b in upright.iter().filter(|b| x0 < b.from.x && b.from.x < x1) {
            let (y0, y1) = (b.from.y.min(b.to.y), b.from.y.max(b.to.y));
            let at = ecad_geom::pt(b.from.x, a.from.y);
            if y0 < at.y && at.y < y1 && !dots.contains(&at) {
                out.all.push(Fault { kind: FaultKind::Crossing, at, items: vec![a.node, b.node] });
            }
        }
    }
    // The ways in which wires leave each place: right, down, left and up.
    let mut ways: HashMap<Pt, u8> = HashMap::new();
    for l in &wires {
        for (p, to) in [(l.from, l.to), (l.to, l.from)] {
            *ways.entry(p).or_default() |= way(p, to);
        }
        for d in dots.iter().filter(|d| on_inside([l.from, l.to], **d)) {
            *ways.entry(*d).or_default() |= way(*d, l.from) | way(*d, l.to);
        }
    }
    for (at, ways) in ways {
        match ways.count_ones() {
            2 if ways != 0b0101 && ways != 0b1010 => out.bends += 1,
            4 => out.all.push(Fault { kind: FaultKind::FourWays, at, items: Vec::new() }),
            _ => {}
        }
    }
    out.all.sort_by_key(|f| (f.kind, f.at.x, f.at.y));
    out
}

fn size(r: &Rect) -> f64 {
    let (w, h) = r.size();
    w as f64 * h as f64
}

fn on_inside([a, b]: [Pt; 2], p: Pt) -> bool {
    let (d, e) = (b - a, p - a);
    p != a
        && p != b
        && d.x as i64 * e.y as i64 == d.y as i64 * e.x as i64
        && Rect::of([a, b]).contains(p)
}

fn way(from: Pt, to: Pt) -> u8 {
    let d = to - from;
    match (d.x.signum(), d.y.signum()) {
        (1, 0) => 1,
        (0, 1) => 2,
        (-1, 0) => 4,
        (0, -1) => 8,
        _ => 0,
    }
}
