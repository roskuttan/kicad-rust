//! Tidies a page and proves that everything is connected as before.

use crate::faults::{Faults, faults};
use crate::grid::{Cells, lines};
use crate::model::{Cell, Model, STEP};
use crate::state::State;
use crate::text::{Put, place_texts};
use crate::touch::{Touching, touching};
use ecad_edit::EditError;
use ecad_geom::{Color, LineStyle, Pt, format_mm, pt};
use ecad_schematic::{Classes, Design, Edit, Item, Nets, Pen};
use ecad_sexpr::NodeId;
use std::collections::{HashMap, HashSet};

/// How often it starts again, without the things that went wrong.
const TRIES: usize = 5;

/// What tidying did to a page.
#[derive(Clone, Debug, Default)]
pub struct Tidied {
    pub before: Faults,
    pub after: Faults,
    /// Parts, labels and boxes that are elsewhere now.
    pub moved: Vec<NodeId>,
    /// How many texts have new places.
    pub texts: usize,
    /// How many nets have new wires.
    pub wires: usize,
}

impl Tidied {
    pub fn is_nothing(&self) -> bool {
        self.moved.is_empty() && self.texts == 0 && self.wires == 0
    }
}

/// The nets with what is on them. Lines and dots may differ.
type Joined = Vec<(String, Vec<(usize, Item)>)>;

/// Everything about the connections that has to stay as it is.
struct Wiring {
    nets: Joined,
    classes: Classes,
    touching: Touching,
}

fn wiring(design: &Design, sheet: usize) -> Wiring {
    let nets = Nets::new(design);
    let classes = Classes::new(design, &nets);
    let touching = touching(design, sheet, &nets);
    let key = |i: &(usize, Item)| match i.1 {
        Item::Pin { part, pin } => (i.0, 0, part, pin),
        Item::SheetPin { sheet, pin } => (i.0, 1, sheet, pin),
        Item::Label(l) => (i.0, 2, l, 0),
        Item::Directive(d) => (i.0, 3, d, 0),
        Item::NoConnect(n) => (i.0, 4, n, 0),
        Item::BusEntry(e) => (i.0, 5, e, 0),
        Item::Line(_) | Item::Junction(_) => (i.0, 9, 0, 0),
    };
    let mut all: Joined = nets
        .all
        .into_iter()
        .map(|n| {
            let mut items: Vec<_> = n.items.into_iter().filter(|i| key(i).1 != 9).collect();
            items.sort_by_key(key);
            items.dedup();
            (n.name, items)
        })
        .filter(|(_, items)| !items.is_empty())
        .collect();
    all.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.iter().map(key).cmp(b.1.iter().map(key))));
    Wiring { nets: all, classes, touching }
}

/// The items on `sheet` whose nets are not as they were.
fn differing(design: &Design, sheet: usize, old: &Wiring, new: &Wiring) -> HashSet<NodeId> {
    let page = design.page(sheet);
    let node = |i: &(usize, Item)| {
        if design.sheets[i.0].page != design.sheets[sheet].page {
            return None;
        }
        Some(match i.1 {
            Item::Pin { part, .. } => design.symbol(&design.parts[part as usize]).node,
            Item::SheetPin { sheet, .. } => page.sheets[sheet as usize].node,
            Item::Label(l) => page.labels[l as usize].node,
            Item::Directive(d) => page.directives[d as usize].node,
            Item::NoConnect(n) => page.no_connects[n as usize].node,
            Item::BusEntry(e) => page.bus_entries[e as usize].node,
            Item::Line(_) | Item::Junction(_) => return None,
        })
    };
    let classes = |c: &Classes| -> HashMap<String, String> {
        c.nets.iter().map(|(n, c)| (n.clone(), format!("{c:?}"))).collect()
    };
    let (a, b) = (classes(&old.classes), classes(&new.classes));
    let of = |all: &Joined| -> HashMap<(usize, Item), usize> {
        all.iter()
            .enumerate()
            .flat_map(|(k, (_, items))| items.iter().map(move |i| (*i, k)))
            .collect()
    };
    let (x, y) = (of(&old.nets), of(&new.nets));
    let mut out = HashSet::new();
    for (item, k) in &x {
        let before = &old.nets[*k];
        let same = y.get(item).is_some_and(|l| new.nets[*l] == *before)
            && a.get(&before.0) == b.get(&before.0);
        if !same {
            out.extend(node(item));
        }
    }
    out.extend(y.keys().filter(|i| !x.contains_key(i)).filter_map(node));
    for (a, b) in new.touching.difference(&old.touching) {
        let nets = new.nets.iter().filter(|(name, _)| name == a || name == b);
        out.extend(nets.flat_map(|(_, items)| items).filter_map(node));
    }
    out
}

/// Makes the page that `sheet` shows easier to read, as one step to undo. Things move a little,
/// wires get new ways and texts new places. The connections, the net names and the net classes
/// stay the same, or nothing is changed.
pub fn tidy(design: &mut Design, sheet: usize) -> Result<Tidied, EditError> {
    let before = faults(design, sheet);
    let nothing = |before: Faults| Tidied { after: before.clone(), before, ..Tidied::default() };
    let old = wiring(design, sheet);
    let mut kept: HashSet<NodeId> = HashSet::new();
    for _ in 0..TRIES {
        let mut state = State::new(Model::new(design, sheet, &kept));
        let mut puts = HashMap::new();
        let lost = state.draw_missing();
        if !lost.is_empty() {
            for g in &state.model.groups {
                if g.ends.iter().any(|e| e.joint.is_some_and(|j| lost.contains(&j))) {
                    kept.extend(&g.nodes);
                }
            }
            continue;
        }
        place_texts(&mut state, design, sheet, &mut puts);
        state.improve();
        place_texts(&mut state, design, sheet, &mut puts);

        // On a copy first, as it may turn out wrong.
        let mut trial = design.clone();
        let page = design.sheets[sheet].page;
        let mut done = nothing(before.clone());
        trial.edit(page, "Tidy up", |e| write(e, &state, &puts, &mut done))?;
        if done.is_nothing() {
            return Ok(done);
        }
        let wrong = differing(&trial, sheet, &old, &wiring(&trial, sheet));
        if !wrong.is_empty() {
            let known = kept.len();
            kept.extend(wrong);
            if kept.len() == known {
                break;
            }
            continue;
        }
        done.after = faults(&trial, sheet);
        if done.after.score() > done.before.score() {
            break;
        }
        *design = trial;
        return Ok(done);
    }
    Ok(nothing(before))
}

fn write(
    e: &mut Edit,
    state: &State,
    puts: &HashMap<NodeId, Put>,
    done: &mut Tidied,
) -> Result<(), EditError> {
    let model = &state.model;
    let mut fields: Vec<&Put> = puts.values().collect();
    fields.sort_by_key(|p| p.field);
    for p in &fields {
        e.put_field(p.field, p.at, p.vertical, p.align)?;
    }
    done.texts = fields.len();
    for g in &model.groups {
        let by = pt(g.by.x * STEP, g.by.y * STEP) + g.snap;
        if by != pt(0, 0) && !g.nodes.is_empty() {
            e.translate(&g.nodes, by)?;
            done.moved.extend(&g.nodes);
        }
    }
    for (j, joint) in model.joints.iter().enumerate() {
        if !state.changed[j] || joint.frozen {
            continue;
        }
        let ends: Cells = state.targets(j).iter().map(|t| t.0).collect();
        let new = lines(&state.trees[j], &ends);
        let same = |l: &[[Cell; 2]]| -> HashSet<[Cell; 2]> {
            l.iter().map(|&[a, b]| if a < b { [a, b] } else { [b, a] }).collect()
        };
        if same(&new) == same(&joint.lines) && !joint.redo {
            continue;
        }
        done.wires += 1;
        e.delete(&joint.nodes)?;
        // Pins a hair off the grid still get their wire exactly.
        let on_pins: HashMap<Cell, Pt> = model
            .groups
            .iter()
            .flat_map(|g| &g.ends)
            .filter(|p| p.joint == Some(j) && p.off != pt(0, 0))
            .map(|p| (p.at, model.place(p.at) + p.off))
            .collect();
        let place = |c: Cell| on_pins.get(&c).copied().unwrap_or_else(|| model.place(c));
        for [a, b] in &new {
            e.add(&wire(place(*a), place(*b), &joint.pen))?;
        }
        let mut dots: Vec<Cell> = Vec::new();
        for (c, ways) in &state.trees[j] {
            let pins = model.groups.iter().filter(|g| !g.light).flat_map(|g| &g.ends);
            let pins = pins.filter(|p| p.at == *c && p.joint == Some(j)).count();
            if ways.count_ones() as usize + pins >= 3 {
                dots.push(*c);
            }
        }
        dots.sort_unstable();
        for c in dots {
            let at = place(c);
            let at = format!("(at {} {})", format_mm(at.x), format_mm(at.y));
            e.add(&format!("(junction {at} (diameter 0) (color 0 0 0 0))"))?;
        }
    }
    Ok(())
}

/// A wire that looks like those before it.
fn wire(a: Pt, b: Pt, pen: &Pen) -> String {
    let xy = |p: Pt| format!("(xy {} {})", format_mm(p.x), format_mm(p.y));
    let width = pen.width.map_or("0".to_owned(), format_mm);
    let style = match pen.style {
        None => "default",
        Some(LineStyle::Solid) => "solid",
        Some(LineStyle::Dash) => "dash",
        Some(LineStyle::Dot) => "dot",
        Some(LineStyle::DashDot) => "dash_dot",
        Some(LineStyle::DashDotDot) => "dash_dot_dot",
    };
    let color = pen.color.map_or(String::new(), |Color([r, g, b, a])| {
        format!(" (color {r} {g} {b} {})", f64::from(a) / 255.0)
    });
    format!("(wire (pts {} {}) (stroke (width {width}) (type {style}){color}))", xy(a), xy(b))
}
