//! Counts what hangs on which pins in finished designs.

use crate::around::{Far, Supply, alike, plain};
use crate::view::{Kind, View};
use std::collections::{BTreeMap, BTreeSet};

/// What can hang on a pin.
pub type What = (Kind, Far);

/// Values by their place among the usual ones, 24 for each power of ten, with how often each is
/// used.
pub type Values = BTreeMap<i16, f64>;

/// What was seen on a pin, in designs. The pairs are for pins that nothing else is on, and for
/// the others.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Seen {
    pub designs: [f64; 2],
    /// Whole projects, for telling people.
    pub projects: u32,
    pub with: BTreeMap<What, With>,
}

/// How often something was seen, in designs and whole projects, and its values.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct With {
    pub designs: [f64; 2],
    pub projects: u32,
    pub values: Values,
}

/// What was seen on a supply of a chip.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Fed {
    pub designs: f64,
    pub projects: u32,
    /// Projects with small and with large capacitors.
    pub with: [u32; 2],
    pub pins: f64,
    /// Capacitors up to 1 µF, and larger ones.
    pub count: [f64; 2],
    /// Designs that have at least one.
    pub some: [f64; 2],
    pub values: [Values; 2],
}

/// What a line of the table is about, from the closest to the widest.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum About {
    /// The name of a chip and the plain name of its pin.
    Chip(String, String),
    /// The name of a pin on any chip.
    Name(String),
    /// The same without its numbers.
    Alike(String),
    Any,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Table {
    pub projects: u32,
    pub pins: BTreeMap<About, Seen>,
    pub fed: BTreeMap<About, Fed>,
}

pub fn notch(value: f64) -> i16 {
    (value.log10() * 24.0).round() as i16
}

/// The usual value at a notch.
pub fn of_notch(notch: i16) -> f64 {
    const E24: [f64; 24] = [
        1.0, 1.1, 1.2, 1.3, 1.5, 1.6, 1.8, 2.0, 2.2, 2.4, 2.7, 3.0, 3.3, 3.6, 3.9, 4.3, 4.7, 5.1,
        5.6, 6.2, 6.8, 7.5, 8.2, 9.1,
    ];
    let power = i32::from(notch.div_euclid(24));
    let within = 10f64.powf(f64::from(notch.rem_euclid(24)) / 24.0);
    let nearest = E24.iter().copied().chain([10.0]);
    let nearest =
        nearest.min_by(|a, b| (a / within).ln().abs().total_cmp(&(b / within).ln().abs()));
    // Dividing keeps 1e-7 from becoming 1.0000000000000001e-7.
    let nearest = nearest.unwrap_or(within);
    if power < 0 { nearest / 10f64.powi(-power) } else { nearest * 10f64.powi(power) }
}

/// Larger capacitors than this store energy for the whole supply; smaller ones belong to pins.
pub const LARGE: f64 = 1.05e-6;

fn merge(into: &mut Values, from: &Values, by: f64) {
    from.iter().for_each(|(v, n)| *into.entry(*v).or_default() += n * by);
}

impl Seen {
    pub fn add(&mut self, o: &Seen, by: f64) {
        (0..2).for_each(|i| self.designs[i] += o.designs[i] * by);
        self.projects += o.projects;
        for (what, with) in &o.with {
            let own = self.with.entry(what.clone()).or_default();
            (0..2).for_each(|i| own.designs[i] += with.designs[i] * by);
            own.projects += with.projects;
            merge(&mut own.values, &with.values, by);
        }
    }
}

impl Fed {
    pub fn add(&mut self, o: &Fed, by: f64) {
        self.designs += o.designs * by;
        self.pins += o.pins * by;
        self.projects += o.projects;
        for i in 0..2 {
            self.with[i] += o.with[i];
            self.count[i] += o.count[i] * by;
            self.some[i] += o.some[i] * by;
            merge(&mut self.values[i], &o.values[i], by);
        }
    }
}

/// How much `n` pins or chips of one project count: more than one, but not as much as `n`
/// projects, because one engineer does all of them the same way.
fn share(n: f64) -> f64 {
    n.powf(0.25) / n
}

impl Table {
    /// Adds a project with all its boards. A chip that is there many times counts once.
    pub fn learn(&mut self, views: &[View]) {
        self.projects += 1;
        let mut own = Table::default();
        let mut done: BTreeSet<&str> = BTreeSet::new();
        for view in views {
            let users = view.users();
            let supplies = view.supplies();
            for (c, chip) in view.chips.iter().enumerate() {
                if done.insert(&chip.name) {
                    own.chip(view, c, &users);
                    supplies[c].iter().for_each(|s| own.supply(view, c, s));
                }
            }
        }
        for (about, mut seen) in own.pins {
            seen.projects = 1;
            seen.with.values_mut().for_each(|w| w.projects = 1);
            let by = share(seen.designs[0] + seen.designs[1]);
            self.pins.entry(about).or_default().add(&seen, by);
        }
        for (about, mut fed) in own.fed {
            fed.projects = 1;
            fed.with = fed.some.map(|n| u32::from(n > 0.0));
            self.fed.entry(about).or_default().add(&fed, share(fed.designs));
        }
    }

    fn chip(&mut self, view: &View, c: usize, users: &[usize]) {
        let chip = &view.chips[c];
        let hangs = view.hangs(c);
        let mut nets = BTreeSet::new();
        for (i, p) in chip.pins.iter().enumerate() {
            let Some(state) = view.state(c, i, users) else { continue };
            if p.net.is_some_and(|n| !nets.insert(n)) {
                continue;
            }
            let mut seen = Seen::default();
            seen.designs[state as usize] = 1.0;
            for h in hangs.iter().filter(|h| h.pin == i) {
                let own = seen.with.entry((h.kind, h.far.clone())).or_default();
                own.designs[state as usize] = 1.0;
                if let Some(v) = view.supports[h.support].value.filter(|v| *v > 0.0) {
                    *own.values.entry(notch(v)).or_default() += 1.0;
                }
            }
            for about in abouts(&chip.name, &p.name) {
                self.pins.entry(about).or_default().add(&seen, 1.0);
            }
        }
    }

    fn supply(&mut self, view: &View, c: usize, s: &Supply) {
        let chip = &view.chips[c];
        let mut fed = Fed { designs: 1.0, pins: s.pins.len() as f64, ..Fed::default() };
        for v in s.capacitors.iter().map(|k| view.supports[*k].value) {
            let v = v.filter(|v| *v > 0.0);
            let large = usize::from(v.is_some_and(|v| v > LARGE));
            fed.count[large] += 1.0;
            fed.some[large] = 1.0;
            if let Some(v) = v {
                *fed.values[large].entry(notch(v)).or_default() += 1.0;
            }
        }
        for about in abouts(&chip.name, &chip.pins[s.pins[0]].name) {
            self.fed.entry(about).or_default().add(&fed, 1.0);
        }
    }
}

/// The lines of the table that say something about a pin.
pub fn abouts(chip: &str, pin: &str) -> [About; 4] {
    let pin = plain(pin);
    [
        About::Chip(chip.to_owned(), pin.clone()),
        About::Alike(alike(&pin)),
        About::Name(pin),
        About::Any,
    ]
}

/// Whether two names of chips are from one family: they start with the same letters and numbers.
pub fn akin(a: &str, b: &str) -> bool {
    let same = a.chars().zip(b.chars()).take_while(|(a, b)| a == b).count();
    same >= 5 && same * 10 >= a.len().min(b.len()) * 6
}

/// All that is known of the chips of one family, but not of `chip` itself.
pub fn family<T: Clone + Default>(
    lines: &BTreeMap<About, T>,
    chip: &str,
    pin: &str,
    add: impl Fn(&mut T, &T),
) -> T {
    let mut out = T::default();
    // The lines are sorted, so names that start alike are together.
    let start: String = chip.chars().take(5).collect();
    for (about, line) in lines.range(About::Chip(start.clone(), String::new())..) {
        match about {
            About::Chip(name, p) if name.starts_with(&start) => {
                if p == pin && name != chip && akin(name, chip) {
                    add(&mut out, line);
                }
            }
            _ => break,
        }
    }
    out
}
