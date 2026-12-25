//! Puts a page of a schematic together: parts, wires that connect to them, names and marks.

use crate::lines::{Spots, cut, onto, touches};
use crate::schematic::{
    Direction, Field, Image, Label, LabelKind, Page, Part, Power, Symbol, SymbolItem, SymbolThing,
    TextStyle, Turn, Way, Wire,
};
use crate::{Level, Report, labels, picture};
use ecad_geom::{Nm, Pt, Rect, pt};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Where a symbol is.
#[derive(Clone, Copy, Debug)]
pub struct Placed {
    pub symbol: usize,
    pub unit: u32,
    /// Which of its body styles.
    pub style: u32,
    pub at: Pt,
    pub turn: Turn,
}

/// A name of a net in a box.
pub struct Port {
    pub kind: LabelKind,
    pub name: String,
    pub at: Pt,
    pub way: Way,
    pub direction: Direction,
    pub style: TextStyle,
}

pub struct Builder<'a> {
    pub title: &'a str,
    pub symbols: &'a [Symbol],
    pub report: &'a mut Report,
    pub page: Page,
    spots: Spots,
    /// How many parts have a pin at a place.
    pins: HashMap<Pt, usize>,

    keys: HashSet<String>,
    unknown: BTreeMap<String, usize>,
}

fn root(nets: &mut [usize], mut i: usize) -> usize {
    while nets[i] != i {
        nets[i] = nets[nets[i]];
        i = nets[i];
    }
    i
}

/// The nets of the wires on a page.
struct Known {
    /// For each wire, the first one of its net.
    nets: Vec<usize>,
    /// A wire that ends at a place.
    first: HashMap<Pt, usize>,
    names: HashMap<usize, HashSet<String>>,
}

impl Known {
    /// The nets that these wires are on.
    fn of(&self, wires: &[Wire]) -> BTreeSet<usize> {
        let ends = wires.iter().flat_map(|w| [w.from, w.to]);
        ends.filter_map(|p| self.first.get(&p)).map(|i| self.nets[*i]).collect()
    }

    fn wires(&self, net: usize, all: &[Wire]) -> Vec<Wire> {
        self.nets.iter().zip(all).filter(|(n, _)| **n == net).map(|(_, w)| *w).collect()
    }
}

impl<'a> Builder<'a> {
    pub fn new(title: &'a str, symbols: &'a [Symbol], report: &'a mut Report) -> Builder<'a> {
        Builder {
            title,
            symbols,
            report,
            page: Page::default(),
            spots: Spots::default(),
            pins: HashMap::new(),

            keys: HashSet::new(),
            unknown: BTreeMap::new(),
        }
    }

    /// The place known nearby, or this one, which is known from now on.
    pub fn snap(&mut self, p: Pt) -> Pt {
        self.spots.snap(p)
    }

    /// Something that wires connect to.
    pub fn pin(&mut self, p: Pt) -> Pt {
        let p = self.spots.snap(p);
        *self.pins.entry(p).or_default() += 1;
        p
    }

    /// Adds a symbol, and knows its pins from now on.
    pub fn add(&mut self, id: &str, placed: Placed, fields: Vec<Field>) -> &mut Part {
        let mut key = id.to_owned();
        for i in 2.. {
            if !key.is_empty() && self.keys.insert(key.clone()) {
                break;
            }
            key = format!("{id} {i}");
        }
        let Placed { symbol, unit, style, at, turn } = placed;
        let is_own =
            |i: &&SymbolItem| (i.unit == 0 || i.unit == unit) && (i.style == 0 || i.style == style);
        let items = self.symbols[symbol].items.iter().filter(is_own);
        let own: HashSet<Pt> = items
            .filter_map(|i| match &i.thing {
                SymbolThing::Pin(p) => Some(at + turn.apply(p.at)),
                _ => None,
            })
            .collect();
        for p in own {
            self.pin(p);
        }
        self.page.parts.push(Part {
            key,
            symbol,
            unit,
            style,
            at,
            turn,
            fields,
            not_in_bom: false,
            not_on_board: false,
            not_in_positions: false,
            not_fitted: false,
            references: Vec::new(),
            variants: Vec::new(),
        });
        self.page.parts.last_mut().expect("it was just added")
    }

    pub fn port(&mut self, p: &Port) {
        let at = self.pin(p.at);
        self.page.labels.push(Label {
            kind: p.kind,
            name: p.name.clone(),
            at,
            way: p.way,
            direction: p.direction,
            style: p.style.clone(),
        });
    }

    pub fn unknown(&mut self, kind: &str) {
        *self.unknown.entry(kind.to_owned()).or_default() += 1;
    }

    /// Cuts wires where they connect, and puts dots where three or more things meet.
    pub fn join(&mut self, lines: Vec<Wire>, dots: &[Pt]) {
        let marks: Vec<Pt> = dots.iter().map(|p| self.spots.find(*p).unwrap_or(*p)).collect();
        let (buses, wires): (Vec<Wire>, Vec<Wire>) = lines.into_iter().partition(|w| w.bus);
        let ends = |all: &[Wire]| all.iter().flat_map(|w| [w.from, w.to]).collect::<Vec<Pt>>();
        let mut at = ends(&wires);
        at.extend(self.pins.keys());
        at.extend(&marks);
        at.extend(ends(&self.page.entries));
        let wires = cut(wires, &at);
        let mut at = ends(&buses);
        at.extend(&marks);
        let buses = cut(buses, &at);
        for (all, pins) in [(&wires, true), (&buses, false)] {
            let mut count: HashMap<Pt, usize> = HashMap::new();
            ends(all).into_iter().for_each(|p| *count.entry(p).or_default() += 1);
            if pins {
                for p in self.pins.keys() {
                    count.entry(*p).and_modify(|n| *n += 1);
                }
            }
            let mut dots: Vec<Pt> =
                count.into_iter().filter(|(_, n)| *n >= 3).map(|(p, _)| p).collect();
            dots.sort_by_key(|p| (p.x, p.y));
            self.page.junctions.extend(dots);
        }
        self.page.wires = wires;
        self.page.wires.extend(buses);
    }

    /// Adds names of nets, which stand on their wires or pins.
    pub fn name(&mut self, names: Vec<Label>) {
        for mut l in names {
            let wire = self.page.wires.iter().find(|w| touches(w, l.at));
            let pin = self.spots.find(l.at).filter(|p| self.pins.contains_key(p));
            match (pin, wire) {
                (Some(p), _) => l.at = p,
                (None, Some(w)) => l.at = onto(w, l.at),
                (None, None) => {
                    let text = "Net labels that touch no wire, in the original too";
                    self.report.item(Level::Info, text, format!("{} on {}", l.name, self.title));
                }
            }
            self.page.labels.push(l);
        }
    }

    /// Which wires are connected, and by what names they are known.
    fn known(&self) -> Known {
        let wires = &self.page.wires;
        let mut nets: Vec<usize> = (0..wires.len()).collect();
        let mut first: HashMap<Pt, usize> = HashMap::new();
        for (i, w) in wires.iter().enumerate() {
            for p in [w.from, w.to] {
                let other = *first.entry(p).or_insert(i);
                let (a, b) = (root(&mut nets, i), root(&mut nets, other));
                nets[a] = b;
            }
        }
        let mut names: HashMap<usize, HashSet<String>> = HashMap::new();
        for l in &self.page.labels {
            if let Some(i) = wires.iter().position(|w| touches(w, l.at)) {
                names.entry(root(&mut nets, i)).or_default().insert(l.name.clone());
            }
        }
        for p in &self.page.parts {
            let symbol = &self.symbols[p.symbol];
            for i in symbol.items.iter().filter(|_| symbol.power != Power::No) {
                let SymbolThing::Pin(pin) = &i.thing else { continue };
                let at = p.at + p.turn.apply(pin.at);
                let at = self.spots.find(at).unwrap_or(at);
                if let Some(i) = first.get(&at) {
                    names.entry(root(&mut nets, *i)).or_default().insert(p.field("Value").into());
                }
            }
        }
        let nets = (0..nets.len()).map(|i| root(&mut nets, i)).collect();
        Known { nets, first, names }
    }

    /// The names of nets that the file does not show, with their wires. They are written where
    /// nothing else names the net.
    pub fn name_unseen(&mut self, names: Vec<(String, Vec<Wire>)>) {
        let mut known = self.known();
        let mut found: Vec<(String, Vec<Wire>)> = Vec::new();
        for (name, own) in names {
            for net in known.of(&own) {
                if known.names.entry(net).or_default().insert(name.clone()) {
                    found.push((name.clone(), known.wires(net, &self.page.wires)));
                }
            }
        }
        labels::name_wires(&mut self.page, self.symbols, &found);
    }

    /// Nets with their wires, all of which are connected in the original. Where the drawing does
    /// not show that, the parts of the net get its name. Gives back the names of these nets.
    pub fn hold_together(&mut self, nets: &[(String, Vec<Wire>)]) -> Vec<String> {
        let known = self.known();
        let mut found: Vec<(String, Vec<Wire>)> = Vec::new();
        let mut out = Vec::new();
        for (name, own) in nets {
            // Parts that share a name are one.
            let mut apart: Vec<(Vec<usize>, HashSet<&String>)> = Vec::new();
            for net in known.of(own) {
                let mut one = (vec![net], known.names.get(&net).into_iter().flatten().collect());
                apart.retain(|other| {
                    let is_same = !other.1.is_disjoint(&one.1);
                    if is_same {
                        one.0.extend(&other.0);
                        one.1.extend(&other.1);
                    }
                    !is_same
                });
                apart.push(one);
            }
            if apart.len() < 2 {
                continue;
            }
            for (nets, names) in apart {
                if !names.contains(name) {
                    found.push((name.clone(), known.wires(nets[0], &self.page.wires)));
                }
            }
            out.push(name.clone());
        }
        labels::name_wires(&mut self.page, self.symbols, &found);
        out
    }

    /// Marks for pins that are not connected.
    pub fn leave_open(&mut self, marks: &[Pt]) {
        let mut ends: HashMap<Pt, usize> = HashMap::new();
        for w in &self.page.wires {
            *ends.entry(w.from).or_default() += 1;
            *ends.entry(w.to).or_default() += 1;
        }
        let mut seen = HashSet::new();
        for p in marks {
            let at = self.spots.find(*p).unwrap_or(*p);
            let pins = self.pins.get(&at).copied().unwrap_or(0);
            let ends = ends.get(&at).copied().unwrap_or(0);
            if (pins == 1 && ends == 0) || (pins == 0 && ends == 1) {
                if seen.insert(at) {
                    self.page.no_connects.push(at);
                }
            } else {
                let text =
                    "Marks for open pins are left out where something is connected, or nothing is";
                self.report.item(Level::Info, text, self.title);
            }
        }
    }

    /// Adds a picture that has a corner at `at` and this width and height.
    pub fn image(&mut self, at: Pt, (w, h): (Nm, Nm), data: &[u8], is_turned: bool) {
        let image = picture(data).and_then(|(data, natural)| {
            let scale = (f64::from(w) / natural.x).min(f64::from(h) / natural.y);
            // Schematics have a grid of 100 nm.
            let step = |v: Nm| (f64::from(v) / 100.0).round() as Nm * 100;
            let middle = at + pt(w / 2, h / 2);
            let middle = pt(step(middle.x), step(middle.y));
            (scale > 0.0).then_some(Image { at: middle, scale, data })
        });
        match image {
            Some(i) => {
                if is_turned {
                    let text = "Pictures that were turned are upright now";
                    self.report.item(Level::Changed, text, self.title);
                }
                self.page.images.push(i);
            }
            None => {
                let text = "Pictures in formats that schematics can't show here";
                self.report.item(Level::Lost, text, self.title);
            }
        }
    }

    /// The page with a size. `sheet` is where its paper was.
    pub fn finish(mut self, sheet: Option<Rect>) -> Page {
        for (kind, count) in std::mem::take(&mut self.unknown) {
            let text = "Things of a kind that is not known here";
            self.report.item(Level::Lost, text, format!("{kind} ({count}) on {}", self.title));
        }
        let space = self.page.bounds(self.symbols);
        match sheet {
            Some(sheet) => self.page.fit_sheet(space, sheet),
            None => self.page.fit(space, false),
        }
        self.page
    }
}
