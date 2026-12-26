//! Net labels that connect sheets. Others write them like any other label, KiCad wants to see
//! which ones do so.

use crate::lines::touches;
use crate::schematic::{
    Direction, HAlign, Label, LabelKind, Page, Part, Power, Shape, Symbol, SymbolThing, TextStyle,
    VAlign, Way, Wire,
};
use ecad_geom::{Nm, Pt, Rect, pt};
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
        raise(page, symbols, &shared, LabelKind::Global);
    }
}

/// Makes the labels of some nets connect further than their page: to all others, or to the box
/// that stands for it.
pub fn raise(page: &mut Page, symbols: &[Symbol], shared: &HashSet<String>, kind: LabelKind) {
    let (ours, others): (Vec<Label>, Vec<Label>) = std::mem::take(&mut page.labels)
        .into_iter()
        .partition(|l| l.kind == LabelKind::Local && shared.contains(&l.name));
    page.labels = others;
    if ours.is_empty() {
        return;
    }
    let mut groups = groups(&page.wires);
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
            page.labels.push(Label { kind, ..l });
            continue;
        };
        let group = groups[line];
        // One for all that is connected is enough, unless it is easier to read with more.
        let is_first = done.insert((group, l.name.clone())) && !is_supplied(page, symbols, &l);
        let free = |p: &Pt| ends.get(p) == Some(&1) && !pins.contains(p);
        let of_group = page.wires.iter().zip(&groups).filter(|(_, g)| **g == group);
        let mut places: Vec<(Pt, Way)> = of_group
            .flat_map(|(w, _)| [(w.from, Way::of(w.from - w.to)), (w.to, Way::of(w.to - w.from))])
            .filter(|(p, _)| free(p))
            .collect();
        let far = |p: Pt| (p.x - l.at.x).abs().saturating_add((p.y - l.at.y).abs());
        places.sort_by_key(|(p, _)| far(*p));
        let fits = |p: Pt, way: Way| {
            let own = room(&l, p, way);
            !taken.iter().any(|t| own.meets(t))
        };
        if !is_first {
            // The others stay if the nearest end is still free.
            places.truncate(1);
        }
        let mut place = places.into_iter().find(|(p, way)| fits(*p, *way));
        if !is_first && place.is_none_or(|(p, _)| far(p) > NEARBY) {
            continue;
        }
        if place.is_none()
            && let Some((at, wire, way)) = branch(page, &groups, group, &l, &pins, &taken)
        {
            let (end, w) = (at + way.point(BRANCH), page.wires[wire]);
            page.wires.push(Wire { from: at, to: end, ..w });
            groups.push(group);
            if at != w.from && at != w.to {
                page.wires[wire].to = at;
                page.wires.push(Wire { from: at, ..w });
                groups.push(group);
                *ends.entry(at).or_default() += 2;
            }
            *ends.entry(at).or_default() += 1;
            if ends[&at] > 2 && !page.junctions.contains(&at) {
                page.junctions.push(at);
            }
            taken.extend(Room::of([at, end]).map(|r| r.grown(100_000)));
            place = Some((end, way));
        }
        let (at, way) = place.unwrap_or_else(|| {
            // On the wire itself, where it covers the least.
            let covered = |(p, way): &(Pt, Way)| {
                let own = room(&l, *p, *way);
                taken.iter().filter(|t| own.meets(t)).count()
            };
            let all = steps(page, &groups, group, &pins).into_iter();
            let mut all: Vec<(Pt, Way)> =
                all.flat_map(|(p, _, along)| [(p, along), (p, along.back())]).collect();
            all.sort_by_key(|(p, way)| (far(*p), *way != l.way));
            all.insert(0, (l.at, l.way));
            all.into_iter().min_by_key(covered).expect("the place it had")
        });
        taken.push(room(&l, at, way));
        page.labels.push(Label { kind, at, way, ..l });
    }
}

/// Moves labels that stand somewhere on a wire to its end, if nothing else is there. Then no wire
/// ends without anything, which KiCad would point out.
pub fn move_to_ends(page: &mut Page, symbols: &[Symbol]) {
    let mut ends: HashMap<Pt, usize> = HashMap::new();
    for p in page.wires.iter().flat_map(|w| [w.from, w.to]) {
        *ends.entry(p).or_default() += 1;
    }
    let pins = pins(page, symbols);
    let mut taken = pins.clone();
    taken.extend(page.labels.iter().map(|l| l.at));
    for l in page.labels.iter_mut().filter(|l| l.kind == LabelKind::Local) {
        let free = |p: &Pt| ends.get(p) == Some(&1) && !taken.contains(p);
        let of_wire = page.wires.iter().filter(|w| !w.bus && touches(w, l.at));
        let near = |(p, _): &(Pt, Pt)| p.distance(l.at);
        let all = of_wire.flat_map(|w| [(w.from, w.to), (w.to, w.from)]).filter(|(p, _)| free(p));
        let Some((end, other)) = all.min_by(|a, b| near(a).total_cmp(&near(b))) else { continue };
        // Labels at the other end or at a corner are where they should be.
        if ends.contains_key(&l.at) && !pins.contains(&l.at) {
            continue;
        }
        let back = Way::of(other - end);
        if back.is_vertical() == l.way.is_vertical() {
            l.way = back;
        }
        l.at = end;
        taken.insert(end);
    }
}

/// Labels this far from where they were are still where one looks for them.
const NEARBY: Nm = 20_000_000;
/// The length of a wire that only leads to a label.
const BRANCH: Nm = 2_540_000;

/// Whether a power symbol on the wire says its name already.
fn is_supplied(page: &Page, symbols: &[Symbol], l: &Label) -> bool {
    page.parts.iter().any(|p| {
        symbols[p.symbol].power != Power::No
            && p.field("Value") == l.name
            && connects(&page.wires, l.at, p.at)
    })
}

/// Whether wires lead from one place to another.
fn connects(wires: &[Wire], from: Pt, to: Pt) -> bool {
    let groups = groups(wires);
    let at = |p: Pt| wires.iter().position(|w| touches(w, p)).map(|i| groups[i]);
    at(from).is_some() && at(from) == at(to)
}

/// A place on a wire where another one can lead away to a label, with the number of the wire and
/// the way.
fn branch(
    page: &Page,
    groups: &[usize],
    group: usize,
    l: &Label,
    pins: &HashSet<Pt>,
    taken: &[Room],
) -> Option<(Pt, usize, Way)> {
    let far = |p: Pt| (p.x - l.at.x).abs().saturating_add((p.y - l.at.y).abs());
    let all = steps(page, groups, group, pins).into_iter();
    let mut places: Vec<(Pt, usize, Way)> =
        all.flat_map(|(p, i, w)| [(p, i, w.left()), (p, i, w.left().back())]).collect();
    places.sort_by_key(|(p, _, _)| far(*p));
    let touching = |p: Pt| Room { min: p, max: p }.grown(300_000);
    places.into_iter().find(|(p, _, way)| {
        // The first bit may touch the wire itself.
        let line = Room::of([*p + way.point(GRID / 2), *p + way.point(BRANCH)]);
        let own = [line.map(|r| r.grown(50_000)), Some(room(l, *p + way.point(BRANCH), *way))];
        let ends = page.wires.iter().flat_map(|w| [w.from, w.to]).chain(pins.iter().copied());
        !taken.iter().any(|t| own.iter().flatten().any(|o| o.meets(t)))
            && !ends.into_iter().any(|e| touching(*p + way.point(BRANCH)).has(e))
    })
}

/// Places on the straight wires of a group, with the number of the wire and its way. Two nets that
/// cross there would become one, so those are left out.
fn steps(page: &Page, groups: &[usize], group: usize, pins: &HashSet<Pt>) -> Vec<(Pt, usize, Way)> {
    let mut places = Vec::new();
    for (i, w) in page.wires.iter().enumerate().filter(|(i, _)| groups[*i] == group) {
        let d = w.to - w.from;
        if d.x != 0 && d.y != 0 {
            continue;
        }
        let along = Way::of(d);
        let length = d.x.abs().max(d.y.abs());
        let steps = (0..=length / GRID).map(|k| w.from + along.point(k * GRID)).chain([w.to]);
        let others = || page.wires.iter().zip(groups).filter(|(_, g)| **g != group);
        let free = |p: &Pt| !pins.contains(p) && !others().any(|(w, _)| touches(w, *p));
        places.extend(steps.filter(free).map(|p| (p, i, along)));
    }
    places
}

/// Steps on which wires usually are.
const GRID: Nm = 1_270_000;

/// Writes the names of nets on their wires, where there is room for them. Each of `nets` is a
/// name with the wires that have it.
pub fn name_wires(page: &mut Page, symbols: &[Symbol], nets: &[(String, Vec<Wire>)]) {
    let mut taken = taken(page, symbols);
    for (name, wires) in nets {
        let style = TextStyle::default();
        let mut wires = wires.clone();
        let length = |w: &Wire| (w.to.x - w.from.x).abs().max((w.to.y - w.from.y).abs());
        wires.sort_by_key(|w| std::cmp::Reverse(length(w)));
        let long = width(name, &style);
        let own_room = |at: Pt, way: Way| {
            let up = if way.is_vertical() { Way::Left } else { Way::Up };
            let (from, to) = (at + up.point(200_000), at + up.point(200_000 + style.size.y));
            Room::of([from, to + way.point(long)]).expect("two corners")
        };
        // A name where two nets cross would be that of both.
        let is_crossing =
            |p: Pt| page.wires.iter().any(|w| touches(w, p) && !wires.iter().any(|o| o == w));
        let mut best: Option<(usize, Pt, Way)> = None;
        for w in &wires {
            let d = w.to - w.from;
            let ways =
                if d.x.abs() >= d.y.abs() { [Way::Right, Way::Left] } else { [Way::Up, Way::Down] };
            let straight = d.x == 0 || d.y == 0;
            for way in ways {
                let back = way.point(1);
                let start = if d.x * back.x + d.y * back.y > 0 { w.from } else { w.to };
                let steps = if straight { (length(w) - long).max(0) / GRID } else { 0 };
                for k in 0..=steps {
                    let at = start + way.point(k * GRID);
                    let own = own_room(at, way);
                    let bad = taken.iter().filter(|t| own.meets(t)).count() * 2
                        + usize::from(long > length(w))
                        + if is_crossing(at) { 1000 } else { 0 };
                    if best.is_none_or(|b| bad < b.0) {
                        best = Some((bad, at, way));
                    }
                }
            }
            if best.is_some_and(|b| b.0 == 0) {
                break;
            }
        }
        let Some((_, at, way)) = best else { continue };
        taken.push(own_room(at, way));
        let kind = LabelKind::Local;
        let direction = Direction::Passive;
        page.labels.push(Label { kind, name: name.clone(), at, way, direction, style });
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
pub(crate) struct Room {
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

    pub fn rect(self) -> Rect {
        Rect::of([self.min, self.max])
    }

    fn grown(self, by: Nm) -> Room {
        Room { min: self.min - pt(by, by), max: self.max + pt(by, by) }
    }

    fn has(&self, p: Pt) -> bool {
        self.min.x <= p.x && p.x <= self.max.x && self.min.y <= p.y && p.y <= self.max.y
    }

    fn meets(&self, o: &Room) -> bool {
        self.min.x < o.max.x && o.min.x < self.max.x && self.min.y < o.max.y && o.min.y < self.max.y
    }
}

/// The width of the longest line.
fn width(text: &str, style: &TextStyle) -> Nm {
    text.lines().map(|l| ecad_text::advance(l, style.size)).max().unwrap_or(0)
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

/// Where a part stands, with its pins.
pub(crate) fn part_room(part: &Part, symbols: &[Symbol]) -> Option<Room> {
    let mut points = Vec::new();
    let symbol = &symbols[part.symbol];
    for i in symbol
        .items
        .iter()
        .filter(|i| (i.unit == 0 || i.unit == part.unit) && (i.style == 0 || i.style == part.style))
    {
        match &i.thing {
            SymbolThing::Pin(p) => points.extend([p.at, p.at + p.way.point(p.length)]),
            SymbolThing::Figure(f) => corners(&f.shape, &mut points),
            SymbolThing::Text(t) => points.push(t.at),
            SymbolThing::Box(b) => points.extend([b.at, b.at + b.size]),
        }
    }
    Room::of(points.into_iter().map(|p| part.at + part.turn.apply(p)))
}

/// Everything on a page that a label should not cover.
pub(crate) fn taken(page: &Page, symbols: &[Symbol]) -> Vec<Room> {
    let mut all: Vec<Room> = Vec::new();
    all.extend(
        page.wires.iter().filter_map(|w| Room::of([w.from, w.to])).map(|r| r.grown(100_000)),
    );
    all.extend(page.sheets.iter().filter_map(|s| Room::of([s.at, s.at + s.size])));
    for part in &page.parts {
        all.extend(part_room(part, symbols));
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
    // Lines are 1.62 letters apart.
    let below = (text.trim_end().lines().count() as Nm - 1).max(0);
    let (w, h) = (width(text, style), style.size.y + below * (style.size.y / 100 * 162));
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
    use crate::schematic::{Direction, Pen};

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
    fn labels_move_to_ends() {
        let (a, b) = (pt(0, 0), pt(10_000_000, 0));
        let mut one = page(a, b);
        one.labels.truncate(1);
        one.labels[0].at = pt(7_000_000, 0);
        one.no_connects.push(a);
        move_to_ends(&mut one, &[]);
        assert_eq!((one.labels[0].at, one.labels[0].way), (b, Way::Left));
        // Both ends are taken.
        one.labels[0].at = pt(5_000_000, 0);
        one.no_connects.push(b);
        move_to_ends(&mut one, &[]);
        assert_eq!(one.labels[0].at, pt(5_000_000, 0));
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
