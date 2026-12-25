//! Gives parts their numbers: `R?` becomes `R12`.

use crate::netlist::natural_order;
use crate::{Design, EditAll, Power};
use ecad_edit::EditError;
use ecad_project::{NumberOrder, NumberRange, NumberRules};
use ecad_sexpr::NodeId;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

/// Which of the parts get a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Renumber {
    /// Those without one.
    New,
    /// All. The units that are one part now stay one part.
    All,
    /// All. Units go together in the order in which they are on the page.
    AllAndRegroup,
    /// All, as they are copies of others. Each gets the next free number after the one it has.
    Copies,
}

/// A part that gets another reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Renamed {
    /// Its place in [`Design::parts`].
    pub part: usize,
    pub from: String,
    pub to: String,
}

struct Item<'a> {
    part: usize,
    /// `R` of `R12`.
    prefix: &'a str,
    number: i32,
    /// The number as it is written, which may start with zeros.
    digits: String,
    new: bool,
    done: bool,
    unit: u32,
    units: u32,
    value: &'a str,
    lib_id: &'a str,
    power: bool,
    sheet: i32,
    uuid: &'a str,
}

impl Item<'_> {
    /// Whether both can be units of one part.
    fn is_same_kind(&self, other: &Item) -> bool {
        self.lib_id == other.lib_id && self.value == other.value
    }

    fn give(&mut self, number: i32, digits: String) {
        (self.number, self.digits, self.new, self.done) = (number, digits, false, true);
    }
}

/// The prefix, the number and how it is written. There is no number if the part needs one.
fn split(reference: &str) -> (&str, Option<(i32, &str)>) {
    if let Some(prefix) = reference.strip_suffix('?') {
        return (prefix, None);
    }
    let prefix = reference.trim_end_matches(|c: char| c.is_ascii_digit());
    let digits = &reference[prefix.len()..];
    let number = digits.parse().unwrap_or(i32::MAX);
    (prefix, (!digits.is_empty()).then_some((number, digits)))
}

fn by_prefix(a: &str, b: &str) -> Ordering {
    natural_order(&a.to_uppercase(), &b.to_uppercase()).then_with(|| a.cmp(b))
}

/// The numbers that are in use.
struct Numbers<'a> {
    taken: HashMap<&'a str, HashMap<i32, Vec<usize>>>,
    /// The first number to try, by prefix and lowest number, for parts with one unit.
    next: HashMap<(&'a str, i32), i32>,
    used: Option<HashSet<String>>,
}

impl<'a> Numbers<'a> {
    fn take(&mut self, items: &[Item<'a>], i: usize) {
        let of_prefix = self.taken.entry(items[i].prefix).or_default();
        of_prefix.entry(items[i].number).or_default().push(i);
    }

    /// The first number from `low` on at which these units are free. Without units, the first that
    /// nothing has.
    fn free(&mut self, items: &[Item<'a>], i: usize, low: i32, units: &[u32]) -> i32 {
        let item = &items[i];
        let taken = self.taken.entry(item.prefix).or_default();
        let next = self.next.entry((item.prefix, low)).or_insert(low);
        let first = if units.is_empty() { *next } else { low };
        let is_free = |n: &i32| match taken.get(n) {
            Some(there) => {
                let fits =
                    |&j: &usize| items[j].is_same_kind(item) && !units.contains(&items[j].unit);
                !units.is_empty() && there.iter().all(fits)
            }
            None => self.used.as_ref().is_none_or(|u| !u.contains(&format!("{}{n}", item.prefix))),
        };
        let found = (first..i32::MAX).find(is_free).unwrap_or(i32::MAX);
        if units.is_empty() {
            *next = found;
        }
        if let Some(used) = &mut self.used {
            used.insert(format!("{}{found}", item.prefix));
        }
        found
    }
}

impl Design {
    /// Whether a part is only a sign, such as a power symbol, which has no number on the page.
    pub fn is_virtual(&self, part: usize) -> bool {
        let p = &self.parts[part];
        let lib = self.page(p.sheet).lib(self.symbol(p));
        p.reference.starts_with('#') || lib.is_some_and(|l| l.power != Power::No)
    }

    /// The parts that people number: all that are not virtual.
    pub fn real_parts(&self) -> Vec<usize> {
        (0..self.parts.len()).filter(|&i| !self.is_virtual(i)).collect()
    }

    /// Finds references for these parts, which are places in [`Design::parts`]. No others change.
    /// Gives only those that get a new one.
    pub fn numbers(&self, parts: &[usize], which: Renumber, rules: &NumberRules) -> Vec<Renamed> {
        let chosen: HashSet<usize> = parts.iter().copied().collect();
        let mut items: Vec<Item> = Vec::new();
        // The units that are to stay together, and which of the groups an item is in.
        let mut groups: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, p) in self.parts.iter().enumerate() {
            let symbol = self.symbol(p);
            let lib = self.page(p.sheet).lib(symbol);
            if lib.is_none() && chosen.contains(&i) {
                continue;
            }
            let (prefix, number) = split(&p.reference);
            let has_number = number.is_some();
            let again = has_number && chosen.contains(&i) && which != Renumber::New;
            // Before their variables are replaced, values are the same on all sheets.
            let raw = symbol.field("Value").filter(|v| v.contains("${"));
            let units = lib.map_or(1, |l| l.units);
            if again && (units > 1 || which == Renumber::Copies) && which != Renumber::AllAndRegroup
            {
                groups.entry(&p.reference).or_default().push(i);
            }
            items.push(Item {
                part: i,
                prefix,
                number: number.map_or(-1, |n| n.0),
                digits: number.map_or(String::new(), |n| n.1.to_owned()),
                new: chosen.contains(&i) && (again || !has_number),
                done: false,
                unit: p.unit,
                units,
                value: raw.unwrap_or(&p.value),
                lib_id: &symbol.lib_id,
                power: lib.is_some_and(|l| l.power != Power::No),
                sheet: self.sheets[p.sheet].number.trim().parse().unwrap_or(p.sheet as i32 + 1),
                uuid: &symbol.uuid,
            });
        }
        items.sort_by(|a, b| {
            let at = |i: &Item| {
                let p = self.symbol(&self.parts[i.part]).at;
                match rules.order {
                    NumberOrder::LeftToRight => (p.x, p.y),
                    NumberOrder::TopToBottom => (p.y, p.x),
                }
            };
            let others = |i: &Item| !chosen.contains(&i.part);
            others(a)
                .cmp(&others(b))
                .then_with(|| by_prefix(a.prefix, b.prefix))
                .then_with(|| (a.sheet, at(a), a.uuid).cmp(&(b.sheet, at(b), b.uuid)))
        });

        let place: HashMap<usize, usize> =
            items.iter().enumerate().map(|(k, i)| (i.part, k)).collect();
        for group in groups.values_mut() {
            group.iter_mut().for_each(|i| *i = place[i]);
        }
        if which == Renumber::All {
            // The same unit twice is no part that could be kept.
            groups.retain(|_, g| {
                let mut seen = HashSet::new();
                g.iter().all(|&i| seen.insert(items[i].unit))
            });
        }
        let mut group_of: Vec<Option<&[usize]>> = vec![None; items.len()];
        for group in groups.values() {
            group.iter().for_each(|&i| group_of[i] = Some(group));
        }

        let used = rules.used.clone().map(|mut used| {
            used.extend(self.parts.iter().map(|p| p.reference.clone()));
            used
        });
        let mut numbers = Numbers { taken: HashMap::new(), next: HashMap::new(), used };
        let settled = |i: &Item| !i.new;
        for i in (0..items.len()).filter(|&i| settled(&items[i])) {
            numbers.take(&items, i);
        }
        // References with their units, as each can be given only once.
        let mut whole: HashSet<(&str, String, u32)> = HashSet::new();
        for i in items.iter().filter(|i| !chosen.contains(&i.part) && i.number >= 0) {
            whole.insert((i.prefix, i.digits.clone(), i.unit));
        }

        let step = match rules.range {
            NumberRange::Whole => None,
            NumberRange::Hundreds => Some(100),
            NumberRange::Thousands => Some(1000),
        };
        let from_own = which == Renumber::Copies && step.is_none();
        for i in 0..items.len() {
            let item = &items[i];
            if item.done || !item.new {
                continue;
            }
            let mut low = match step {
                Some(step) => item.sheet.saturating_mul(step).saturating_add(1),
                None => rules.after.saturating_add(1),
            };
            if from_own && item.number > 0 {
                low = item.number;
            }
            let group = group_of[i].filter(|_| item.units > 1);
            let units: Vec<u32> = match group {
                Some(g) => {
                    let others = g.iter().filter(|&&j| items[j].is_same_kind(item));
                    others.map(|&j| items[j].unit).collect()
                }
                None if item.units > 1 => vec![item.unit],
                None => Vec::new(),
            };
            let number = numbers.free(&items, i, low, &units);
            // Power symbols often are numbered on their own, so they are to look different.
            let digits = if item.power { format!("0{number}") } else { number.to_string() };
            items[i].give(number, digits.clone());
            numbers.take(&items, i);
            let Some(group) = group else { continue };
            let prefix = items[i].prefix;
            whole.insert((prefix, digits.clone(), items[i].unit));
            for &j in group {
                let other = &items[j];
                let fits = j > i && other.prefix == prefix && other.is_same_kind(&items[i]);
                if fits && whole.insert((prefix, digits.clone(), other.unit)) {
                    items[j].give(number, digits.clone());
                    numbers.take(&items, j);
                }
            }
        }

        let mut renamed: Vec<Renamed> = Vec::new();
        for item in items.iter().filter(|i| i.done) {
            let from = self.parts[item.part].reference.clone();
            let to = format!("{}{}", item.prefix, item.digits);
            if from != to {
                renamed.push(Renamed { part: item.part, from, to });
            }
        }
        renamed.sort_by_key(|r| r.part);
        renamed
    }
}

impl EditAll<'_> {
    /// Gives these parts numbers, as [`Design::numbers`] finds them. It counts with what was done
    /// before in this edit, so `parts` must be from after the last [`EditAll::refresh`].
    pub fn number(
        &mut self,
        parts: &[usize],
        which: Renumber,
        rules: &NumberRules,
    ) -> Result<Vec<Renamed>, EditError> {
        let renamed = self.refresh().numbers(parts, which, rules);
        for r in &renamed {
            self.name(r.part, &r.to)?;
        }
        self.refresh();
        Ok(renamed)
    }

    /// Gives symbols of a page numbers on all sheets that show it, by the rules of the project.
    /// Use this for new symbols with [`Renumber::New`], and for pasted ones with
    /// [`Renumber::Copies`].
    pub fn number_symbols(
        &mut self,
        page: usize,
        symbols: &[NodeId],
        which: Renumber,
    ) -> Result<Vec<Renamed>, EditError> {
        let design = self.refresh();
        let rules = design.project.numbers.clone();
        let is_here = |&i: &usize| {
            let p = &design.parts[i];
            design.sheets[p.sheet].page == page && symbols.contains(&design.symbol(p).node)
        };
        let parts: Vec<usize> = (0..design.parts.len()).filter(is_here).collect();
        self.number(&parts, which, &rules)
    }

    /// Gives a part another reference, on its sheet only.
    pub fn name(&mut self, part: usize, reference: &str) -> Result<(), EditError> {
        let design = self.design();
        let p = &design.parts[part];
        let (symbol, sheet) = (design.symbol(p), &design.sheets[p.sheet]);
        let (node, unit, page, path) = (symbol.node, p.unit, sheet.page, sheet.path.clone());
        let Some(root) = design.page_with_references() else {
            // Sheets that the symbol does not know show the name of another, which may change now.
            let uses = design.sheets.iter().filter(|s| s.page == page);
            let others: Vec<(String, String, u32)> = uses
                .map(|s| (&s.path, &design.parts[s.parts.start + p.symbol]))
                .map(|(path, p)| (path.clone(), p.reference.clone(), p.unit))
                .collect();
            for (path, reference, unit) in others {
                let mut e = self.page(page);
                if !e.knows_sheet(node, &path) {
                    e.name_on_sheet(node, &path, &reference, unit)?;
                }
            }
            return self.page(page).name_on_sheet(node, &path, reference, unit);
        };
        let is_first = design.sheets.iter().position(|s| s.page == page) == Some(p.sheet);
        let below_root = path[1..].find('/').map_or("", |at| &path[at + 1..]);
        let key = format!("{below_root}/{}", symbol.uuid);
        self.page(root).name_in_list(&key, reference, unit)?;
        if is_first {
            self.page(page).show_reference(node, reference);
        }
        Ok(())
    }
}
