//! Which net and which net classes each item of a schematic belongs to.

use crate::design::Design;
use crate::drag::on_segment;
use crate::graphics::DrawingKind;
use crate::island::Item;
use crate::nets::Nets;
use ecad_geom::{Geometry, Pt};
use ecad_project::NetClass;
use rayon::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Everything the net classes say about a design. Empty, as by default, it says nothing.
#[derive(Debug, Clone, Default)]
pub struct Classes {
    /// The name and the class of each net and bus.
    pub nets: Vec<(String, NetClass)>,
    /// By sheet, the index of the net of each item that has one.
    items: Vec<HashMap<Item, u32>>,
}

impl Classes {
    pub fn new(design: &Design, nets: &Nets) -> Classes {
        // What the schematic itself says, with labels for net classes.
        let given: Vec<Vec<Given>> = (0..design.sheets.len()).map(|s| areas(design, s)).collect();
        let mut names: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
        for net in &nets.all {
            let mut found = BTreeSet::new();
            for &(sheet, item) in &net.items {
                let on = design.page(sheet);
                if let Item::Directive(i) = item {
                    found.extend(classes_on(design, sheet, i as usize));
                }
                for area in &given[sheet] {
                    let inside = match item {
                        Item::Line(i) => {
                            let l = &on.lines[i as usize];
                            area.touches(l.from, l.to)
                        }
                        Item::Label(i) => area.has(on.labels[i as usize].at),
                        Item::Pin { part, pin } => {
                            let pin = design.pin(&design.parts[part as usize], pin as usize);
                            pin.is_some_and(|p| area.has(p.at))
                        }
                        _ => false,
                    };
                    if inside {
                        found.extend(area.classes.iter().cloned());
                    }
                }
            }
            if !found.is_empty() {
                // The members of a bus get its classes too.
                for name in net.members.iter().chain([&net.name]) {
                    names.entry(name).or_default().extend(found.iter().cloned());
                }
            }
        }
        let classes = &design.project.classes;
        let of = |name: &str| {
            let mut all = classes.by_name(name);
            all.extend(names.get(name).into_iter().flatten().map(String::as_str));
            all
        };
        let class = |net: &crate::Net| {
            let own = of(&net.name);
            // A bus without a class is like its members, if they are all alike.
            let own = match net.members.split_first() {
                Some((first, others)) if own.is_empty() => {
                    let first = of(first);
                    if others.iter().all(|m| of(m) == first) { first } else { own }
                }
                _ => own,
            };
            (net.name.clone(), classes.combine(own))
        };
        let mut items = vec![HashMap::new(); design.sheets.len()];
        for (i, net) in nets.all.iter().enumerate() {
            for &(sheet, item) in &net.items {
                items[sheet].insert(item, i as u32);
            }
        }
        Classes { nets: nets.all.par_iter().map(class).collect(), items }
    }

    /// The name and the class of the net that an item is on.
    pub fn of(&self, sheet: usize, item: Item) -> Option<&(String, NetClass)> {
        self.nets.get(*self.items.get(sheet)?.get(&item)? as usize)
    }
}

/// An area on a sheet where all nets get more classes.
struct Given {
    outline: Vec<Pt>,
    classes: Vec<String>,
}

fn areas(design: &Design, sheet: usize) -> Vec<Given> {
    let page = design.page(sheet);
    let mut all = Vec::new();
    for d in &page.drawings {
        let DrawingKind::RuleArea(f) = &d.kind else { continue };
        let outline = match &f.geometry {
            Geometry::Polygon(c) => c.points().to_vec(),
            Geometry::Rect { a, b, .. } => {
                vec![*a, Pt { x: b.x, y: a.y }, *b, Pt { x: a.x, y: b.y }]
            }
            _ => continue,
        };
        let edges = || outline.iter().zip(outline.iter().cycle().skip(1));
        let classes: Vec<String> = (0..page.directives.len())
            .filter(|&i| edges().any(|(a, b)| on_segment([*a, *b], page.directives[i].at)))
            .flat_map(|i| classes_on(design, sheet, i))
            .collect();
        if !classes.is_empty() {
            all.push(Given { outline, classes });
        }
    }
    all
}

/// The net classes that a flag names.
fn classes_on(design: &Design, sheet: usize, directive: usize) -> Vec<String> {
    let fields = &design.page(sheet).directives[directive].fields;
    let named = fields.iter().filter(|f| f.name == "Netclass");
    let all = named.map(|f| design.shown(&crate::unescape(&f.value), sheet, fields));
    all.filter(|c| !c.is_empty()).collect()
}

fn side(a: Pt, b: Pt, p: Pt) -> i64 {
    let (d, e) = (b - a, p - a);
    (d.x as i64 * e.y as i64 - d.y as i64 * e.x as i64).signum()
}

impl Given {
    fn edges(&self) -> impl Iterator<Item = (Pt, Pt)> {
        self.outline.iter().copied().zip(self.outline.iter().copied().cycle().skip(1))
    }

    /// Whether a point is inside or on the edge.
    fn has(&self, p: Pt) -> bool {
        let mut inside = false;
        for (a, b) in self.edges() {
            if on_segment([a, b], p) {
                return true;
            }
            if (a.y > p.y) != (b.y > p.y) && (side(a, b, p) > 0) == (b.y > a.y) {
                inside = !inside;
            }
        }
        inside
    }

    fn touches(&self, from: Pt, to: Pt) -> bool {
        self.has(from)
            || self.has(to)
            || self.edges().any(|(a, b)| {
                side(a, b, from) != side(a, b, to) && side(from, to, a) != side(from, to, b)
            })
    }
}
