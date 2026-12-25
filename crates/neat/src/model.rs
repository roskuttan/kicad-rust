//! A page as the tidying sees it: groups of things that move together, and the wires between
//! them, on a grid.

use crate::picture::{Piece, What, pieces};
use crate::touch::on;
use ecad_edit::values::yes;
use ecad_geom::{Geometry, HAlign, LineStyle, Nm, Pt, Rect, pt};
use ecad_schematic::{Design, DrawingKind, Page, Pen, PinKind};
use ecad_sexpr::NodeId;
use std::collections::{HashMap, HashSet};

/// Half of the distance between the pins of most symbols.
pub const STEP: Nm = 1_270_000;

/// Pins this close to the grid count as on it. Wires still end exactly on the pin.
const HAIR: Nm = 100_000;

/// Right, down, left and up. Two steps further is the way back.
pub const WAYS: [Cell; 4] =
    [Cell { x: 1, y: 0 }, Cell { x: 0, y: 1 }, Cell { x: -1, y: 0 }, Cell { x: 0, y: -1 }];

/// A place on the grid.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, Default)]
pub struct Cell {
    pub x: i32,
    pub y: i32,
}

impl Cell {
    pub fn step(self, way: usize) -> Cell {
        self + WAYS[way]
    }
}

impl std::ops::Add for Cell {
    type Output = Cell;
    fn add(self, o: Cell) -> Cell {
        Cell { x: self.x + o.x, y: self.y + o.y }
    }
}

impl std::ops::Sub for Cell {
    type Output = Cell;
    fn sub(self, o: Cell) -> Cell {
        Cell { x: self.x - o.x, y: self.y - o.y }
    }
}

/// Where a wire ends on a group.
#[derive(Clone, Copy, Debug)]
pub struct End {
    pub at: Cell,
    /// How far the pin is beside that place, a hair at most.
    pub off: Pt,
    /// The way a wire should leave.
    pub out: Option<usize>,
    /// The wires that end here, if any do.
    pub joint: Option<usize>,
}

#[derive(Clone, Copy, Debug)]
pub struct Room {
    pub what: What,
    pub area: Rect,
    pub node: NodeId,
    /// The symbol or label it is part of.
    pub owner: NodeId,
}

/// Things that touch directly, such as a part with a power symbol on its pin.
#[derive(Clone, Debug)]
pub struct Group {
    /// What to move in the file.
    pub nodes: Vec<NodeId>,
    pub rooms: Vec<Room>,
    pub ends: Vec<End>,
    /// Only labels and power symbols, which can follow the part they are on.
    pub light: bool,
    pub fixed: bool,
    /// How far it is from where it was, in steps.
    pub by: Cell,
    /// The shift that brings it on the grid.
    pub snap: Pt,
    /// Whether others stand in a row with it, side by side and above each other.
    pub rows: [bool; 2],
    /// The frames drawn around it.
    pub frames: Vec<usize>,
}

impl Group {
    pub fn area(&self) -> Rect {
        self.rooms.iter().fold(Rect::EMPTY, |all, r| all.union(r.area))
    }
}

/// Wires that touch each other.
#[derive(Clone, Debug)]
pub struct Joint {
    /// The lines and dots in the file.
    pub nodes: Vec<NodeId>,
    pub pen: Pen,
    /// From one place on the grid to another, level or upright.
    pub lines: Vec<[Cell; 2]>,
    pub frozen: bool,
    /// Its lines do not lie on the grid and have to be drawn anew.
    pub redo: bool,
}

#[derive(Clone, Debug)]
pub struct Model {
    /// The first place of the grid on the page.
    pub origin: Pt,
    pub size: Cell,
    pub groups: Vec<Group>,
    pub joints: Vec<Joint>,
    /// Buses and other lines that stay.
    pub fixed_lines: Vec<[Cell; 2]>,
    /// Frames that people drew around things.
    pub frames: Vec<Rect>,
    /// Wires in such an area get its net class, so none may come or go.
    pub rule_areas: Vec<Rect>,
    pub paper: Rect,
}

struct Sets(Vec<usize>);

impl Sets {
    fn find(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        self.0[a.max(b)] = a.min(b);
    }
}

/// Something with ends, before it is known what it touches.
struct Thing {
    node: Option<NodeId>,
    ends: Vec<(Pt, Option<usize>)>,
    light: bool,
    fixed: bool,
}

fn way(d: Pt) -> Option<usize> {
    let (x, y) = (d.x.signum(), d.y.signum());
    WAYS.iter().position(|w| (w.x, w.y) == (x, y))
}

/// Everything that wires can end on.
fn things(design: &Design, sheet: usize, areas: &HashMap<NodeId, Rect>) -> Vec<Thing> {
    let page = design.page(sheet);
    let locked = |n: NodeId| yes(&page.doc, n, "locked");
    let mut out = Vec::new();
    for i in design.sheets[sheet].parts.clone() {
        let part = &design.parts[i];
        let s = design.symbol(part);
        let ends: Vec<_> = design
            .pins(part)
            .filter(|p| p.kind != PinKind::NoConnect || !p.pin.hidden)
            .map(|p| {
                // The angle is that from its end to the body, with y up as in the library.
                let inward = match p.pin.angle {
                    90 => pt(0, -1),
                    180 => pt(-1, 0),
                    270 => pt(0, 1),
                    _ => pt(1, 0),
                };
                (p.at, way(-s.turn.apply(inward)))
            })
            .collect();
        let light = part.reference.starts_with('#');
        let fixed = locked(s.node) || ends.is_empty() || page.lib(s).is_none();
        out.push(Thing { node: Some(s.node), ends, light, fixed });
    }
    for s in &page.sheets {
        let ends = s.pins.iter().map(|p| {
            let (a, b) = (p.at - s.at, s.at + s.size - p.at);
            let near =
                [(b.x, 0), (b.y, 1), (a.x, 2), (a.y, 3)].into_iter().min_by_key(|(d, _)| d.abs());
            (p.at, near.map(|n| n.1))
        });
        out.push(Thing {
            node: Some(s.node),
            ends: ends.collect(),
            light: false,
            fixed: locked(s.node),
        });
    }
    for l in &page.labels {
        // Labels with an outline take their wire from the back. Others lie on theirs.
        let area = areas.get(&l.node).copied().unwrap_or(Rect::EMPTY);
        let back = (l.kind != ecad_schematic::LabelKind::Local && !area.is_empty()).then(|| {
            let (a, b) = (l.at - area.min, area.max - l.at);
            let near = [(b.x, 0), (b.y, 1), (a.x, 2), (a.y, 3)];
            let across = |k: usize| l.vertical == (k % 2 == 1);
            near.into_iter().filter(|n| across(n.1)).min_by_key(|n| n.0).map(|n| n.1)
        });
        let ends = vec![(l.at, back.flatten())];
        out.push(Thing { node: Some(l.node), ends, light: true, fixed: locked(l.node) });
    }
    for d in &page.directives {
        out.push(Thing {
            node: Some(d.node),
            ends: vec![(d.at, None)],
            light: true,
            fixed: locked(d.node),
        });
    }
    for m in &page.no_connects {
        out.push(Thing { node: Some(m.node), ends: vec![(m.at, None)], light: true, fixed: false });
    }
    for e in &page.bus_entries {
        let ends = vec![(e.from, None), (e.to, None)];
        out.push(Thing { node: None, ends, light: false, fixed: true });
    }
    out
}

/// Where most ends lie between the lines of the grid.
fn phase(all: &[Thing]) -> Pt {
    let mut count: HashMap<Pt, usize> = HashMap::new();
    for (p, _) in all.iter().flat_map(|t| &t.ends) {
        *count.entry(rest(*p)).or_default() += 1;
    }
    count.into_iter().max_by_key(|(p, n)| (*n, p.x, p.y)).map_or(pt(0, 0), |(p, _)| p)
}

fn rest(p: Pt) -> Pt {
    pt(p.x.rem_euclid(STEP), p.y.rem_euclid(STEP))
}

impl Model {
    /// `kept` stay where they are, and so do the wires that end on them.
    pub fn new(design: &Design, sheet: usize, kept: &HashSet<NodeId>) -> Model {
        let page = design.page(sheet);
        let pieces = pieces(design, sheet);
        let mut areas: HashMap<NodeId, Rect> = HashMap::new();
        for p in pieces.iter().filter(|p| p.node == p.owner) {
            let a = areas.entry(p.node).or_insert(Rect::EMPTY);
            *a = a.union(p.area);
        }
        let mut things = things(design, sheet, &areas);
        let wires: Vec<_> = page.lines.iter().filter(|l| !l.is_bus && l.from != l.to).collect();
        let mut sets = touching(page, &wires, &things);

        // Wires that end nowhere. Under a label, the rest of the line belongs to the label.
        let mut ends_at: HashMap<Pt, usize> = HashMap::new();
        for l in &wires {
            *ends_at.entry(l.from).or_default() += 1;
            *ends_at.entry(l.to).or_default() += 1;
        }
        let taken: HashSet<Pt> = things.iter().flat_map(|t| &t.ends).map(|e| e.0).collect();
        let dots: HashSet<Pt> = page.junctions.iter().map(|j| j.at).collect();
        let first_label = page.symbols.len() + page.sheets.len();
        let mut loose: Vec<(Pt, usize)> = ends_at
            .iter()
            .filter(|(p, n)| **n == 1 && !taken.contains(p) && !dots.contains(p))
            .filter(|(p, _)| wires.iter().filter(|l| on([l.from, l.to], **p)).count() == 1)
            .filter_map(|(p, _)| Some((*p, wires.iter().position(|l| l.from == *p || l.to == *p)?)))
            .collect();
        loose.sort_by_key(|(p, _)| (p.x, p.y));
        for (p, w) in loose {
            let line = [wires[w].from, wires[w].to];
            let label = (0..page.labels.len()).find(|&i| {
                let l = &page.labels[i];
                on(line, l.at) && l.at.distance(p) < f64::from(40 * STEP)
            });
            match label {
                Some(i) => things[first_label + i].ends.push((p, None)),
                None => things.push(Thing {
                    node: None,
                    ends: vec![(p, None)],
                    light: false,
                    fixed: true,
                }),
            }
        }

        // What touches directly is one group.
        let mut together = Sets((0..things.len()).collect());
        let mut first: HashMap<Pt, usize> = HashMap::new();
        for (i, t) in things.iter().enumerate() {
            for (p, _) in &t.ends {
                let f = *first.entry(*p).or_insert(i);
                together.join(f, i);
            }
        }

        let grid = phase(&things);
        let paper = page.paper.size;
        let mm = |v: f64| ecad_geom::round(v * f64::from(ecad_geom::MM));
        let paper = Rect::of([pt(0, 0), pt(mm(paper.x), mm(paper.y))]);
        let mut all = paper;
        all = things.iter().flat_map(|t| &t.ends).fold(all, |r, e| r.union(Rect::of([e.0])));
        all = wires.iter().fold(all, |r, l| r.union(Rect::of([l.from, l.to])));
        let down = |v: Nm, g: Nm| (v - g).div_euclid(STEP) * STEP + g;
        let origin = pt(down(all.min.x, grid.x) - 2 * STEP, down(all.min.y, grid.y) - 2 * STEP);
        let size =
            Cell { x: (all.max.x - origin.x) / STEP + 4, y: (all.max.y - origin.y) / STEP + 4 };
        let cell = |p: Pt| {
            let d = p - origin;
            let (c, off) = near(d);
            is_hair(off).then_some(c)
        };

        // Wires.
        let mut joint_of: HashMap<usize, usize> = HashMap::new();
        let mut joints: Vec<Joint> = Vec::new();
        let mut of_wire = Vec::with_capacity(wires.len());
        for (i, l) in wires.iter().enumerate() {
            let set = sets.find(i);
            let j = *joint_of.entry(set).or_insert_with(|| {
                joints.push(Joint {
                    nodes: Vec::new(),
                    pen: l.pen,
                    lines: Vec::new(),
                    frozen: false,
                    redo: false,
                });
                joints.len() - 1
            });
            of_wire.push(j);
            let joint = &mut joints[j];
            joint.nodes.push(l.node);
            match one_pen(&joint.pen, &l.pen) {
                Some(pen) => joint.pen = pen,
                None => joint.frozen = true,
            }
            match (cell(l.from), cell(l.to)) {
                (Some(a), Some(b)) if a.x == b.x || a.y == b.y => joint.lines.push([a, b]),
                // The end at a bus or a swapped pair is drawn slanted on purpose.
                (Some(_), Some(_)) if is_corner(l.from, l.to) => joint.frozen = true,
                _ => joint.redo = true,
            }
        }
        for d in &page.junctions {
            if let Some(w) = wires.iter().position(|l| on([l.from, l.to], d.at)) {
                joints[of_wire[w]].nodes.push(d.node);
            }
        }

        let rule_areas: Vec<Rect> = page
            .drawings
            .iter()
            .filter_map(|d| match &d.kind {
                DrawingKind::RuleArea(f) => outline(&f.geometry),
                _ => None,
            })
            .collect();
        // Which wires end at a place.
        let joint_at = |p: Pt| {
            let ends = |l: &&ecad_schematic::Line| l.from == p || l.to == p;
            let passes = |l: &&ecad_schematic::Line| on([l.from, l.to], p);
            let at = wires
                .iter()
                .position(|l| ends(&l))
                .or_else(|| wires.iter().position(|l| passes(&l)));
            at.map(|w| of_wire[w])
        };
        let buses: Vec<[Pt; 2]> =
            page.lines.iter().filter(|l| l.is_bus).map(|l| [l.from, l.to]).collect();

        let mut of_set: HashMap<usize, usize> = HashMap::new();
        let mut groups: Vec<Group> = Vec::new();
        let mut group_of_node: HashMap<NodeId, usize> = HashMap::new();
        for (i, t) in things.iter().enumerate() {
            let g = *of_set.entry(together.find(i)).or_insert_with(|| {
                groups.push(Group {
                    nodes: Vec::new(),
                    rooms: Vec::new(),
                    ends: Vec::new(),
                    light: true,
                    fixed: false,
                    by: Cell::default(),
                    snap: pt(0, 0),
                    rows: [false; 2],
                    frames: Vec::new(),
                });
                groups.len() - 1
            });
            let group = &mut groups[g];
            group.light &= t.light;
            group.fixed |= t.fixed || t.node.is_some_and(|n| kept.contains(&n));
            group.fixed |= t.ends.iter().any(|(p, _)| buses.iter().any(|b| on(*b, *p)));
            if let Some(n) = t.node {
                group.nodes.push(n);
                group_of_node.insert(n, g);
            }
        }
        // The shift that brings most of its ends onto the grid.
        let mut shifts: Vec<HashMap<Pt, usize>> = vec![HashMap::new(); groups.len()];
        for (i, t) in things.iter().enumerate() {
            let shifts = &mut shifts[of_set[&together.find(i)]];
            for (p, _) in &t.ends {
                *shifts.entry(pt(0, 0) - near(*p - origin).1).or_default() += 1;
            }
        }
        for (g, shifts) in groups.iter_mut().zip(shifts) {
            let most =
                shifts.into_iter().max_by_key(|(p, n)| (*n, -p.x.abs() - p.y.abs(), p.x, p.y));
            g.snap = most.map_or(pt(0, 0), |m| m.0);
        }
        // Off the grid, a group can be shifted onto it if all of its ends are off by the same.
        for (i, t) in things.iter().enumerate() {
            let g = of_set[&together.find(i)];
            for (k, (p, _)) in t.ends.iter().enumerate() {
                let group = &mut groups[g];
                let joint = joint_at(*p);
                let (at, off) = near(*p + group.snap - origin);
                if !is_hair(off) {
                    // This one cannot come onto the grid, so its wires stay as they are.
                    group.fixed = true;
                    if let Some(j) = joint {
                        joints[j].frozen = true;
                    }
                    continue;
                }
                match group.ends.iter_mut().find(|e| e.at == at) {
                    // Only what sticks out of a part says where its wire should go.
                    Some(e) => {
                        e.joint = e.joint.or(joint);
                        if !t.light {
                            e.out = t.ends[k].1;
                        } else if e.out != t.ends[k].1 {
                            e.out = e.out.filter(|_| !group.light);
                        }
                    }
                    None => group.ends.push(End { at, off, out: t.ends[k].1, joint }),
                }
            }
        }
        settle(&mut groups, &mut joints);

        for Piece { what, area, node, owner, .. } in pieces {
            let room = |snap: Pt| Room { what, area: moved(area, snap), node, owner };
            match group_of_node.get(&owner) {
                Some(&g) => {
                    let snap = groups[g].snap;
                    groups[g].rooms.push(room(snap));
                }
                None => groups.push(Group {
                    nodes: Vec::new(),
                    rooms: vec![room(pt(0, 0))],
                    ends: Vec::new(),
                    light: false,
                    fixed: true,
                    by: Cell::default(),
                    snap: pt(0, 0),
                    rows: [false; 2],
                    frames: Vec::new(),
                }),
            }
        }

        let frames: Vec<Rect> = page
            .drawings
            .iter()
            .filter_map(|d| match &d.kind {
                DrawingKind::Figure(f) | DrawingKind::RuleArea(f) => outline(&f.geometry),
                DrawingKind::Box(b) => Some(Rect::of([b.from, b.to])),
                _ => None,
            })
            .collect();
        let inside = |f: &Rect, r: &Rect| f.contains(r.min) && f.contains(r.max);
        for g in &mut groups {
            let area = g.area();
            g.frames = (0..frames.len()).filter(|&i| inside(&frames[i], &area)).collect();
        }
        find_rows(page, &group_of_node, &mut groups);

        let fixed_lines = page.lines.iter().filter(|l| l.is_bus);
        let fixed_lines = fixed_lines.filter_map(|l| {
            let (a, b) = (cell(l.from)?, cell(l.to)?);
            (a.x == b.x || a.y == b.y).then_some([a, b])
        });
        Model {
            origin,
            size,
            groups,
            joints,
            fixed_lines: fixed_lines.collect(),
            frames,
            rule_areas,
            paper,
        }
    }

    pub fn place(&self, c: Cell) -> Pt {
        self.origin + pt(c.x * STEP, c.y * STEP)
    }
}

/// A short line at 45 degrees.
pub fn is_corner(a: Pt, b: Pt) -> bool {
    let d = b - a;
    d.x.abs() == d.y.abs() && d.x.abs() <= 4 * STEP
}

fn outline(g: &Geometry) -> Option<Rect> {
    match g {
        Geometry::Rect { a, b, .. } => Some(Rect::of([*a, *b])),
        Geometry::Polygon(p) => Some(p.bounds()),
        _ => None,
    }
}

/// The nearest place on the grid, and how far beside it this is.
fn near(d: Pt) -> (Cell, Pt) {
    let to = |v: Nm| (v + STEP / 2).div_euclid(STEP);
    let c = Cell { x: to(d.x), y: to(d.y) };
    (c, pt(d.x - c.x * STEP, d.y - c.y * STEP))
}

fn is_hair(off: Pt) -> bool {
    off.x.abs() <= HAIR && off.y.abs() <= HAIR
}

/// The pen for wires drawn with either, if both look the same. Old files write "solid" where
/// new ones leave it open.
fn one_pen(a: &Pen, b: &Pen) -> Option<Pen> {
    let look = |p: &Pen| (p.width.unwrap_or(0), p.style.unwrap_or(LineStyle::Solid), p.color);
    (look(a) == look(b)).then(|| if a.style.is_some() { a.clone() } else { b.clone() })
}

pub fn moved(r: Rect, by: Pt) -> Rect {
    if r.is_empty() { r } else { Rect { min: r.min + by, max: r.max + by } }
}

/// Wires on something that stays off the grid stay, and with them everything they end on.
fn settle(groups: &mut [Group], joints: &mut [Joint]) {
    loop {
        let mut changed = false;
        for g in groups.iter_mut() {
            let stays = g.ends.iter().any(|e| e.joint.is_some_and(|j| joints[j].frozen));
            if (stays && !g.fixed) || (g.fixed && g.snap != pt(0, 0)) {
                (g.fixed, changed) = (true, true);
            }
            if g.fixed && g.snap != pt(0, 0) {
                // Its ends are not where the grid says.
                for e in &g.ends {
                    if let Some(j) = e.joint {
                        joints[j].frozen = true;
                    }
                }
                g.snap = pt(0, 0);
            } else if g.snap != pt(0, 0) {
                for j in g.ends.iter().filter_map(|e| e.joint) {
                    joints[j].redo = true;
                }
            }
        }
        if !changed {
            return;
        }
    }
}

/// Which wires touch.
fn touching(page: &Page, wires: &[&ecad_schematic::Line], things: &[Thing]) -> Sets {
    let mut sets = Sets((0..wires.len()).collect());
    // Whatever ends on a wire is joined to it, also between its ends.
    let mut places: Vec<Pt> = wires.iter().flat_map(|l| [l.from, l.to]).collect();
    places.extend(page.junctions.iter().map(|j| j.at));
    places.extend(things.iter().flat_map(|t| &t.ends).map(|e| e.0));
    places.sort_unstable_by_key(|p| (p.x, p.y));
    places.dedup();
    let mut first: Vec<Option<usize>> = vec![None; places.len()];
    for (i, l) in wires.iter().enumerate() {
        let area = Rect::of([l.from, l.to]);
        let start = places.partition_point(|p| p.x < area.min.x);
        for (k, p) in places.iter().enumerate().skip(start).take_while(|(_, p)| p.x <= area.max.x) {
            if on([l.from, l.to], *p) {
                let f = *first[k].get_or_insert(i);
                sets.join(f, i);
            }
        }
    }
    sets
}

/// Finds parts of one kind that stand side by side or above each other.
fn find_rows(page: &Page, of_node: &HashMap<NodeId, usize>, groups: &mut [Group]) {
    let mut rows: HashMap<(&str, u8, Nm), Vec<usize>> = HashMap::new();
    for s in &page.symbols {
        let Some(&g) = of_node.get(&s.node) else { continue };
        rows.entry((&s.lib_id, 0, s.at.x)).or_default().push(g);
        rows.entry((&s.lib_id, 1, s.at.y)).or_default().push(g);
    }
    for l in &page.labels {
        let Some(&g) = of_node.get(&l.node) else { continue };
        rows.entry(("", 0, l.at.x)).or_default().push(g);
        rows.entry(("", 1, l.at.y)).or_default().push(g);
    }
    for ((_, k, _), row) in rows {
        if row.len() > 1 {
            for g in row {
                groups[g].rows[k as usize] = true;
            }
        }
    }
}

/// How a field should be stored so that its text lies level and starts, ends or has its middle
/// at its place.
pub fn level(turn: ecad_schematic::Turn, align: HAlign) -> (bool, HAlign) {
    let vertical = turn.x.1 != 0;
    let flipped = turn.apply(if vertical { pt(0, -1) } else { pt(1, 0) }).x < 0;
    let align = match align {
        HAlign::Left if flipped => HAlign::Right,
        HAlign::Right if flipped => HAlign::Left,
        other => other,
    };
    (vertical, align)
}
