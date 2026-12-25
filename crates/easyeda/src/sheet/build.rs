//! Puts a page together: parts, wires that connect to them, names and marks.

use super::known::Placed;
use super::look::{Words, step};
use ecad_geom::{Nm, Pt, Rect, pt};
use ecad_import::lines::{Spots, cut, onto, touches};
use ecad_import::schematic::{
    Direction, Field, Image, Label, LabelKind, Page, Part, Power, Symbol, SymbolThing, TextStyle,
    Way, Wire,
};
use ecad_import::{Level, Report, labels, picture};
use std::collections::{BTreeMap, HashMap, HashSet};

/// A name of a net in a box.
pub struct Port {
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
    fn pin(&mut self, p: Pt) -> Pt {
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
        let Placed { symbol, unit, at, turn } = placed;
        let items = self.symbols[symbol].items.iter().filter(|i| i.unit == 0 || i.unit == unit);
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
            style: 1,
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

    /// Names a net on all pages.
    pub fn port(&mut self, p: &Port) {
        let at = self.pin(p.at);
        self.page.labels.push(Label {
            kind: LabelKind::Global,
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

    /// The names of nets that the file does not show, with their wires. They are written where
    /// nothing else names the net.
    pub fn name_unseen(&mut self, names: Vec<(String, Vec<Wire>)>) {
        let wires = &self.page.wires;
        let mut nets: Vec<usize> = (0..wires.len()).collect();
        fn root(nets: &mut [usize], mut i: usize) -> usize {
            while nets[i] != i {
                nets[i] = nets[nets[i]];
                i = nets[i];
            }
            i
        }
        let mut first: HashMap<Pt, usize> = HashMap::new();
        for (i, w) in wires.iter().enumerate() {
            for p in [w.from, w.to] {
                let other = *first.entry(p).or_insert(i);
                let (a, b) = (root(&mut nets, i), root(&mut nets, other));
                nets[a] = b;
            }
        }
        let mut known: HashMap<usize, HashSet<String>> = HashMap::new();
        for l in &self.page.labels {
            if let Some(i) = wires.iter().position(|w| touches(w, l.at)) {
                known.entry(root(&mut nets, i)).or_default().insert(l.name.clone());
            }
        }
        for p in &self.page.parts {
            let symbol = &self.symbols[p.symbol];
            for i in symbol.items.iter().filter(|_| symbol.power != Power::No) {
                let SymbolThing::Pin(pin) = &i.thing else { continue };
                let at = p.at + p.turn.apply(pin.at);
                let at = self.spots.find(at).unwrap_or(at);
                if let Some(i) = first.get(&at) {
                    known.entry(root(&mut nets, *i)).or_default().insert(p.field("Value").into());
                }
            }
        }
        let mut found: Vec<(String, Vec<Wire>)> = Vec::new();
        for (name, own) in names {
            let ends = own.iter().flat_map(|w| [w.from, w.to]);
            let mut of: Vec<usize> = ends.filter_map(|p| first.get(&p).copied()).collect();
            of.iter_mut().for_each(|i| *i = root(&mut nets, *i));
            of.sort_unstable();
            of.dedup();
            for net in of {
                let names = known.entry(net).or_default();
                if names.insert(name.clone()) {
                    let all = (0..wires.len()).filter(|i| root(&mut nets, *i) == net);
                    found.push((name.clone(), all.map(|i| wires[i]).collect()));
                }
            }
        }
        labels::name_wires(&mut self.page, self.symbols, &found);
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
            let middle = step(at + pt(w / 2, h / 2));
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

/// A field that is where the file shows it.
pub fn shown(name: &str, value: &str, words: &Words) -> Field {
    let t = &words.text;
    Field {
        name: name.to_owned(),
        value: value.to_owned(),
        at: t.at,
        vertical: t.vertical,
        style: t.style.clone(),
        hidden: !words.visible,
        show_name: false,
    }
}

/// Names count for all sheets. KiCad wants to see which ones do so.
pub fn connect(pages: &mut [Page], symbols: &[Symbol]) {
    let mut users: BTreeMap<String, HashSet<usize>> = BTreeMap::new();
    let everywhere = usize::MAX;
    for (i, page) in pages.iter().enumerate() {
        for Label { kind, name, .. } in &page.labels {
            let of = users.entry(name.clone()).or_default();
            of.insert(i);
            if *kind == LabelKind::Global {
                of.insert(everywhere);
            }
        }
        for p in page.parts.iter().filter(|p| symbols[p.symbol].power != Power::No) {
            users.entry(p.field("Value").to_owned()).or_default().insert(everywhere);
        }
    }
    let shared: HashSet<String> =
        users.into_iter().filter(|(_, u)| u.len() > 1).map(|(n, _)| n).collect();
    for page in pages {
        labels::move_to_ends(page, symbols);
        labels::raise(page, symbols, &shared, LabelKind::Global);
    }
}
