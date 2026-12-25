//! Which net and which net classes each item of a schematic belongs to.

use crate::area::Area;
use crate::design::Design;
use crate::island::Item;
use crate::nets::Nets;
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
        let given: Vec<Vec<(Area, Vec<String>)>> =
            (0..design.sheets.len()).map(|s| areas(design, s)).collect();
        let mut names: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
        for net in &nets.all {
            let mut found = BTreeSet::new();
            for &(sheet, item) in &net.items {
                let on = design.page(sheet);
                if let Item::Directive(i) = item {
                    found.extend(named_on(design, sheet, i as usize, "Netclass"));
                }
                for (area, classes) in &given[sheet] {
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
                        found.extend(classes.iter().cloned());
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

fn areas(design: &Design, sheet: usize) -> Vec<(Area, Vec<String>)> {
    let with_classes = |a: Area| {
        let on = a.directives.iter();
        let classes: Vec<String> =
            on.flat_map(|&i| named_on(design, sheet, i, "Netclass")).collect();
        (!classes.is_empty()).then_some((a, classes))
    };
    Area::all_on(design.page(sheet)).into_iter().filter_map(with_classes).collect()
}

/// What a flag says under this name.
pub(crate) fn named_on(design: &Design, sheet: usize, directive: usize, name: &str) -> Vec<String> {
    let fields = &design.page(sheet).directives[directive].fields;
    let named = fields.iter().filter(|f| f.name == name);
    let all = named.map(|f| design.shown(&crate::unescape(&f.value), sheet, fields));
    all.filter(|c| !c.is_empty()).collect()
}
