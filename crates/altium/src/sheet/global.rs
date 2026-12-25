//! Net labels that connect sheets. Altium writes them like any other label, KiCad wants to see
//! which ones do so.

use super::lines::touches;
use ecad_geom::{Nm, Pt, pt};
use ecad_import::schematic::{
    HAlign, Label, LabelKind, Page, Shape, Symbol, SymbolThing, TextStyle, VAlign, Way, Wire,
};
use std::collections::{HashMap, HashSet};

/// Makes labels connect to those of the same name on other pages, as far as there are any.
pub fn spread(pages: &mut [Page], symbols: &[Symbol]) {
    let mut users: HashMap<&str, HashSet<usize>> = HashMap::new();
    for (i, page) in pages.iter().enumerate() {
        for l in &page.labels {
            users.entry(&l.name).or_default().insert(i);
        }
    }
    let shared: HashSet<String> =
        users.into_iter().filter(|(_, u)| u.len() > 1).map(|(n, _)| n.to_owned()).collect();
    for page in pages {
        spread_on(page, symbols, &shared);
    }
}

fn spread_on(page: &mut Page, symbols: &[Symbol], shared: &HashSet<String>) {
    let (ours, others): (Vec<Label>, Vec<Label>) = std::mem::take(&mut page.labels)
        .into_iter()
        .partition(|l| l.kind == LabelKind::Local && shared.contains(&l.name));
    page.labels = others;
    if ours.is_empty() {
        return;
    }
    let groups = groups(&page.wires);
    let mut taken = taken(page, symbols);
    let mut ends: HashMap<Pt, usize> = HashMap::new();
    for w in &page.wires {
        *ends.entry(w.from).or_default() += 1;
        *ends.entry(w.to).or_default() += 1;
    }
    let pins = pins(page, symbols);
    let mut done: HashSet<(usize, String)> = HashSet::new();
    for l in ours {
        let line = page.wires.iter().position(|w| touches(w, l.at));
        let Some(line) = line else {
            page.labels.push(Label { kind: LabelKind::Global, ..l });
            continue;
        };
        // One for all that is connected is enough.
        if !done.insert((groups[line], l.name.clone())) {
            continue;
        }
        let free = |p: &Pt| ends[p] == 1 && !pins.contains(p);
        let of_group = page.wires.iter().zip(&groups).filter(|(_, g)| **g == groups[line]);
        let mut places: Vec<(Pt, Way)> = of_group
            .flat_map(|(w, _)| [(w.from, Way::of(w.from - w.to)), (w.to, Way::of(w.to - w.from))])
            .filter(|(p, _)| free(p))
            .collect();
        let far = |p: Pt| (p.x - l.at.x).abs().saturating_add((p.y - l.at.y).abs());
        places.sort_by_key(|(p, _)| far(*p));
        let place = places
            .into_iter()
            .find(|(p, way)| {
                let own = room(&l, *p, *way);
                !taken.iter().any(|t| own.meets(t))
            })
            .unwrap_or((l.at, l.way));
        taken.push(room(&l, place.0, place.1));
        page.labels.push(Label { kind: LabelKind::Global, at: place.0, way: place.1, ..l });
    }
}

/// For each wire the number of the net it is a part of.
fn groups(wires: &[Wire]) -> Vec<usize> {
    let mut group: Vec<usize> = (0..wires.len()).collect();
    let mut first: HashMap<Pt, usize> = HashMap::new();
    fn root(group: &mut [usize], mut i: usize) -> usize {
        while group[i] != i {
            group[i] = group[group[i]];
            i = group[i];
        }
        i
    }
    for (i, w) in wires.iter().enumerate() {
        for p in [w.from, w.to] {
            let other = *first.entry(p).or_insert(i);
            let (a, b) = (root(&mut group, i), root(&mut group, other));
            group[a] = b;
        }
    }
    (0..wires.len()).map(|i| root(&mut group, i)).collect()
}

#[derive(Clone, Copy, Debug)]
struct Room {
    min: Pt,
    max: Pt,
}

impl Room {
    fn of(points: impl IntoIterator<Item = Pt>) -> Option<Room> {
        points.into_iter().fold(None, |room: Option<Room>, p| {
            let r = room.unwrap_or(Room { min: p, max: p });
            Some(Room {
                min: pt(r.min.x.min(p.x), r.min.y.min(p.y)),
                max: pt(r.max.x.max(p.x), r.max.y.max(p.y)),
            })
        })
    }

    fn meets(&self, o: &Room) -> bool {
        self.min.x < o.max.x && o.min.x < self.max.x && self.min.y < o.max.y && o.min.y < self.max.y
    }
}

/// About as wide as KiCad's letters are.
fn width(text: &str, style: &TextStyle) -> Nm {
    text.chars().count() as Nm * style.size.x / 20 * 19
}

/// The room a global label takes at a place, without the end of the wire itself.
fn room(l: &Label, at: Pt, way: Way) -> Room {
    let (height, gap) = (l.style.size.y, 100_000);
    let length = width(&l.name, &l.style) + height * 2;
    let side = way.left().point(height * 3 / 4);
    let corners = [at + way.point(gap) + side, at + way.point(length) - side];
    Room::of(corners).expect("two corners")
}

fn pins(page: &Page, symbols: &[Symbol]) -> HashSet<Pt> {
    let mut all: HashSet<Pt> = page.sheets.iter().flat_map(|s| &s.pins).map(|p| p.at).collect();
    all.extend(page.entries.iter().flat_map(|e| [e.from, e.to]));
    all.extend(page.no_connects.iter().copied());
    for part in &page.parts {
        for i in symbols[part.symbol].items.iter().filter(|i| i.unit == 0 || i.unit == part.unit) {
            if let SymbolThing::Pin(p) = &i.thing {
                all.insert(part.at + part.turn.apply(p.at));
            }
        }
    }
    all
}

/// Everything on a page that a label should not cover.
fn taken(page: &Page, symbols: &[Symbol]) -> Vec<Room> {
    let mut all: Vec<Room> = Vec::new();
    all.extend(
        page.wires
            .iter()
            .filter_map(|w| Room::of([w.from, w.to]))
            .map(|r| Room { min: r.min - pt(100_000, 100_000), max: r.max + pt(100_000, 100_000) }),
    );
    all.extend(page.sheets.iter().filter_map(|s| Room::of([s.at, s.at + s.size])));
    for part in &page.parts {
        let mut points = Vec::new();
        let symbol = &symbols[part.symbol];
        for i in symbol.items.iter().filter(|i| {
            (i.unit == 0 || i.unit == part.unit) && (i.style == 0 || i.style == part.style)
        }) {
            match &i.thing {
                SymbolThing::Pin(p) => points.extend([p.at, p.at + p.way.point(p.length)]),
                SymbolThing::Figure(f) => corners(&f.shape, &mut points),
                SymbolThing::Text(t) => points.push(t.at),
                SymbolThing::Box(b) => points.extend([b.at, b.at + b.size]),
            }
        }
        all.extend(Room::of(points.into_iter().map(|p| part.at + part.turn.apply(p))));
        let shown = part.fields.iter().filter(|f| !f.hidden && !f.value.is_empty());
        all.extend(shown.map(|f| text_room(&f.value, f.at, f.vertical, &f.style)));
    }
    all.extend(page.texts.iter().map(|t| text_room(&t.text, t.at, t.vertical, &t.style)));
    all.extend(page.labels.iter().map(|l| room(l, l.at, l.way)));
    all
}

fn corners(shape: &Shape, out: &mut Vec<Pt>) {
    match shape {
        Shape::Lines(all) => out.extend(all),
        Shape::Rect { a, b, .. } => out.extend([a, b]),
        Shape::Circle { center, radius } => {
            out.extend([*center - pt(*radius, *radius), *center + pt(*radius, *radius)]);
        }
        Shape::Arc { start, mid, end } => out.extend([start, mid, end]),
        Shape::Bezier(all) => out.extend(all),
    }
}

fn text_room(text: &str, at: Pt, vertical: bool, style: &TextStyle) -> Room {
    let (w, h) = (width(text, style), style.size.y);
    let left = match style.h_align {
        HAlign::Left => 0,
        HAlign::Center => -w / 2,
        HAlign::Right => -w,
    };
    let top = match style.v_align {
        VAlign::Top => 0,
        VAlign::Center => -h / 2,
        VAlign::Bottom => -h,
    };
    let place = |p: Pt| at + if vertical { pt(p.y, -p.x) } else { p };
    let corners = [place(pt(left, top)), place(pt(left + w, top + h))];
    Room::of(corners).expect("two corners")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_import::schematic::{Direction, Pen};

    fn page(from: Pt, to: Pt) -> Page {
        let wire = Wire { from, to, bus: false, pen: Pen::default() };
        let label = Label {
            kind: LabelKind::Local,
            name: "SDA".to_owned(),
            at: from,
            way: Way::Right,
            direction: Direction::Passive,
            style: TextStyle::default(),
        };
        Page { wires: vec![wire], labels: vec![label.clone(), label], ..Page::default() }
    }

    #[test]
    fn labels_stand_at_free_ends() {
        let (a, b) = (pt(0, 0), pt(10_000_000, 0));
        let mut one = [page(a, b)];
        spread(&mut one, &[]);
        assert_eq!(one[0].labels[0].kind, LabelKind::Local);

        let mut two = [page(a, b), page(a, b)];
        two[1].no_connects.push(a);
        spread(&mut two, &[]);
        let l = &two[0].labels;
        assert_eq!((l.len(), l[0].kind, l[0].at, l[0].way), (1, LabelKind::Global, a, Way::Left));
        assert_eq!((two[1].labels[0].at, two[1].labels[0].way), (b, Way::Right));
    }
}
