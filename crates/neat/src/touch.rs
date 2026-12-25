//! Wires of different nets that touch. They are not connected in the file, but KiCad joins lines
//! that lie on each other when it opens a page, and people read a wire that ends on another as
//! joined to it.

use ecad_geom::{Pt, Rect};
use ecad_schematic::{Design, Item, Nets};
use std::collections::BTreeSet;

/// The names of nets that touch on a page, two at a time.
pub type Touching = BTreeSet<(String, String)>;

pub fn touching(design: &Design, sheet: usize, nets: &Nets) -> Touching {
    let page = design.page(sheet);
    let (mut ends, mut lines) = (Vec::new(), Vec::new());
    for (n, net) in nets.all.iter().enumerate() {
        for (_, item) in net.items.iter().filter(|(s, _)| *s == sheet) {
            match *item {
                Item::Line(l) => {
                    let l = &page.lines[l as usize];
                    if !l.is_bus {
                        ends.extend([(n, l.from), (n, l.to)]);
                        lines.push((n, l.from, l.to));
                    }
                }
                Item::Pin { part, pin } => {
                    let pin = design.pin(&design.parts[part as usize], pin as usize);
                    ends.extend(pin.map(|p| (n, p.at)));
                }
                Item::SheetPin { sheet, pin } => {
                    ends.push((n, page.sheets[sheet as usize].pins[pin as usize].at));
                }
                Item::Label(l) => ends.push((n, page.labels[l as usize].at)),
                Item::Directive(_) | Item::BusEntry(_) | Item::Junction(_) | Item::NoConnect(_) => {
                }
            }
        }
    }
    ends.sort_unstable_by_key(|(n, p)| (p.x, p.y, *n));
    ends.dedup();
    let mut out = Touching::new();
    for (n, a, b) in lines {
        let area = Rect::of([a, b]);
        let first = ends.partition_point(|(_, p)| p.x < area.min.x);
        for (m, p) in ends[first..].iter().take_while(|(_, p)| p.x <= area.max.x) {
            if *m != n && on([a, b], *p) {
                let (x, y) = (&nets.all[n].name, &nets.all[*m].name);
                out.insert((x.min(y).clone(), x.max(y).clone()));
            }
        }
    }
    out
}

/// Whether a line goes through a place, its ends included.
pub fn on([a, b]: [Pt; 2], p: Pt) -> bool {
    let across = (i64::from(b.x) - i64::from(a.x)) * (i64::from(p.y) - i64::from(a.y))
        - (i64::from(b.y) - i64::from(a.y)) * (i64::from(p.x) - i64::from(a.x));
    across == 0 && Rect::of([a, b]).contains(p)
}
