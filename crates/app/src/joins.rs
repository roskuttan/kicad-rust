//! Finds out whether a change on a schematic joins nets that were apart, or cuts one.

use crate::pages::Pages;
use ecad_schematic::{Design, Item, Nets, unescape};
use ecad_sexpr::NodeId;
use std::collections::{BTreeSet, HashMap};

/// Most names in one message.
const MOST: usize = 3;

/// A pin or label, by a name that outlives a change.
type Key = (usize, NodeId, u32);

/// Which net each pin and label is on.
pub(crate) struct Joints {
    net: HashMap<Key, u32>,
    names: Vec<String>,
    /// More than a single pin that nothing was ever joined to.
    matters: Vec<bool>,
}

#[derive(Default, PartialEq, Debug)]
pub(crate) struct Rewired {
    /// The names of nets that are one now.
    pub joined: BTreeSet<Vec<String>>,
    /// Nets that have come apart.
    pub cut: BTreeSet<String>,
}

impl Joints {
    pub fn of(pages: &Pages) -> Joints {
        Joints::new(&pages.design, &pages.nets)
    }

    fn new(design: &Design, nets: &Nets) -> Joints {
        let mut all = Joints { net: HashMap::new(), names: Vec::new(), matters: Vec::new() };
        for (i, net) in (0..).zip(&nets.all) {
            let given = !net.name.starts_with("Net-(") && !net.name.starts_with("unconnected-(");
            all.net.extend(keys(design, net).map(|k| (k, i)));
            all.names.push(unescape(&net.name));
            all.matters.push(given || net.nodes.len() > 1);
        }
        all
    }

    /// What is different on these pages.
    pub fn compare(&self, design: &Design, nets: &Nets) -> Rewired {
        let mut out = Rewired::default();
        let mut found_in: HashMap<u32, usize> = HashMap::new();
        for (i, net) in nets.all.iter().enumerate() {
            let old: BTreeSet<u32> =
                keys(design, net).filter_map(|k| self.net.get(&k).copied()).collect();
            for &n in &old {
                if found_in.insert(n, i).is_some_and(|before| before != i) {
                    out.cut.insert(self.names[n as usize].clone());
                }
            }
            let old: BTreeSet<&String> = old
                .iter()
                .filter(|n| self.matters[**n as usize])
                .map(|n| &self.names[*n as usize])
                .collect();
            if old.len() > 1 {
                out.joined.insert(old.into_iter().cloned().collect());
            }
        }
        out
    }
}

fn keys<'a>(design: &'a Design, net: &'a ecad_schematic::Net) -> impl Iterator<Item = Key> + 'a {
    net.items.iter().filter_map(|&(sheet, item)| {
        let page = design.page(sheet);
        Some(match item {
            Item::Pin { part, pin } => {
                (sheet, design.symbol(&design.parts[part as usize]).node, pin)
            }
            Item::SheetPin { sheet: s, pin } => {
                (sheet, page.sheets[s as usize].pins[pin as usize].node, 0)
            }
            Item::Label(i) => (sheet, page.labels[i as usize].node, 0),
            _ => return None,
        })
    })
}

impl Rewired {
    /// What to say about it, if there is something to say. `done` is for afterwards.
    pub fn words(&self, done: bool) -> Option<String> {
        let list = |names: Vec<&str>| match names.as_slice() {
            [] => String::new(),
            [one] => (*one).to_owned(),
            all if all.len() > MOST => {
                format!("{} and {} more", all[..MOST].join(", "), all.len() - MOST)
            }
            [first @ .., last] => format!("{} and {last}", first.join(", ")),
        };
        let mut parts = Vec::new();
        if let Some(first) = self.joined.first() {
            let verb = if done { "Joined" } else { "Joins" };
            let others = match self.joined.len() - 1 {
                0 => String::new(),
                1 => ", and another two nets".to_owned(),
                n => format!(", and nets in {n} other places"),
            };
            parts.push(format!(
                "{verb} {}{others}",
                list(first.iter().map(String::as_str).collect())
            ));
        }
        if !self.cut.is_empty() {
            let verb = if done { "Cut" } else { "Cuts" };
            parts.push(format!("{verb} {}", list(self.cut.iter().map(String::as_str).collect())));
        }
        (!parts.is_empty()).then(|| parts.join(". "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rewired(joined: &[&[&str]], cut: &[&str]) -> Rewired {
        let own = |names: &[&str]| names.iter().map(|n| n.to_string()).collect();
        Rewired {
            joined: joined.iter().map(|n| own(n)).collect(),
            cut: own(cut).into_iter().collect(),
        }
    }

    #[test]
    fn says_what_happens() {
        let says = |r: Rewired| r.words(false);
        assert_eq!(says(rewired(&[], &[])), None);
        assert_eq!(says(rewired(&[&["A", "B"]], &[])).unwrap(), "Joins A and B");
        let many = says(rewired(&[&["A", "B", "C", "D", "E"]], &["F"])).unwrap();
        assert_eq!(many, "Joins A, B, C and 2 more. Cuts F");
        let twice = rewired(&[&["A", "B"], &["C", "D"]], &[]).words(true).unwrap();
        assert_eq!(twice, "Joined A and B, and another two nets");
    }
}
