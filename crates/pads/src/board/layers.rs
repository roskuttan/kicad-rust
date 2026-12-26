//! Which of our layers a layer of PADS is, and what the films for the factory show of it.

use crate::design::{self, Design, Film, FilmKind, FilmLayer, LayerKind as Kind, Plane};
use ecad_import::board::{Layer, LayerDef, LayerKind};
use ecad_import::{Level, Report};
use std::collections::{BTreeMap, BTreeSet};

/// A thing that can lie on a layer, and that films show or leave out.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    Lines,
    Copper,
    Text,
    /// The name of a part, its kind, or another value of it.
    Name,
    Type,
    Value,
}

/// The kinds of layers that have two sides, with ours for them.
const SIDED: [(Kind, [Layer; 2]); 4] = [
    (Kind::Silk, [Layer::F_SILK, Layer::B_SILK]),
    (Kind::Mask, [Layer::F_MASK, Layer::B_MASK]),
    (Kind::Paste, [Layer::F_PASTE, Layer::B_PASTE]),
    (Kind::Assembly, [Layer::F_FAB, Layer::B_FAB]),
];

/// What the program has on its layers if a file does not say it: number, kind and back.
const USUAL: [(i32, Kind, bool); 9] = [
    (21, Kind::Mask, false),
    (22, Kind::Paste, true),
    (23, Kind::Paste, false),
    (24, Kind::Drill, false),
    (26, Kind::Silk, false),
    (27, Kind::Assembly, false),
    (28, Kind::Mask, true),
    (29, Kind::Silk, true),
    (30, Kind::Assembly, true),
];

/// Where the program expects the areas that parts need.
const PLACEMENT: [i32; 2] = [20, 120];

/// What the films of one kind and side show.
#[derive(Clone, Default, Debug)]
pub struct Shown {
    pub layers: BTreeMap<i32, FilmLayer>,
    /// The outlines of parts on this side.
    pub outlines: bool,
    /// How much larger pads are.
    pub oversize: f64,
}

#[derive(Default, Debug)]
pub struct Layers {
    /// The number of copper layers there.
    count: usize,
    map: BTreeMap<i32, Layer>,
    users: Vec<LayerDef>,
    /// Layers that change places when a part is turned over.
    twins: Vec<(i32, i32)>,
    /// The films for the factory by our layers.
    pub films: BTreeMap<Layer, Shown>,
    /// Where things go that no film shows.
    other: Option<Layer>,
}

/// Which side a name speaks of.
fn side_of_name(name: &str) -> Option<usize> {
    let name = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    let back = has(&["bot", "secondary", "back", "solder side", "saldature", "btm"]);
    let front = has(&["top", "primary", "front", "component", "componenti"]);
    (front != back).then_some(usize::from(back))
}

fn merge(into: &mut FilmLayer, l: &FilmLayer) {
    into.pads |= l.pads;
    into.vias |= l.vias;
    into.tracks |= l.tracks;
    into.copper |= l.copper;
    into.lines |= l.lines;
    into.texts |= l.texts;
    into.names |= l.names;
    into.types |= l.types;
    into.values |= l.values;
    into.tests |= l.tests;
}

/// The layers that something lies on, and how much.
fn used(d: &Design) -> BTreeMap<i32, usize> {
    let mut out = BTreeMap::new();
    let mut add = |l: i32| *out.entry(l).or_default() += 1;
    let pieces = d.items.iter().flat_map(|i| &i.pieces);
    pieces.chain(d.decals.iter().flat_map(|c| &c.pieces)).for_each(|p| add(p.layer));
    let texts = d.items.iter().flat_map(|i| &i.texts).chain(&d.texts);
    texts.chain(d.decals.iter().flat_map(|c| &c.texts)).for_each(|t| add(t.layer));
    let labels = d.parts.iter().flat_map(|p| &p.labels);
    let labels = labels.chain(d.decals.iter().flat_map(|c| &c.labels));
    labels.filter(|l| l.show != design::Show::Nothing).for_each(|l| add(l.look.layer));
    let stacks = d.decals.iter().flat_map(|c| c.stacks.values()).chain(d.vias.iter().map(|v| &v.stack));
    stacks.flat_map(|s| &s.rows).filter(|r| r.size > 0.0).for_each(|r| add(r.layer));
    out
}

impl Layers {
    pub fn read(d: &Design, report: &mut Report) -> Layers {
        let count = d.copper.max(1) as usize;
        let mut l = Layers { count, twins: twins(d), ..Layers::default() };
        let sides = sides(d);
        l.films(d, &sides);
        let used = used(d);
        let guessed = guess(d);
        let mut open: Vec<(i32, String)> = Vec::new();
        let mut unmade = BTreeSet::new();
        let mut known: BTreeSet<i32> = d.layers.keys().copied().collect();
        known.extend(used.keys());
        for n in known.into_iter().filter(|n| *n > d.copper) {
            let info = d.layers.get(&n);
            let name = info.map(|i| i.name.trim()).filter(|n| !n.is_empty());
            let name = name.map_or_else(|| format!("Layer {n}"), str::to_owned);
            if let Some(layer) = guessed.get(&n) {
                l.map.insert(n, *layer);
                continue;
            }
            let placement = name.to_lowercase();
            let placement = placement.contains("placement") || placement.contains("courtyard");
            let kind = info.map(|i| i.kind).unwrap_or_default();
            let usual = USUAL.iter().find(|u| d.layers.is_empty() && u.0 == n);
            if kind == Kind::Unknown
                && usual.is_none()
                && (placement || (PLACEMENT.contains(&n) && name == format!("Layer_{n}")))
            {
                let back = side_of_name(&name) == Some(1);
                l.map.insert(n, [Layer::F_COURTYARD, Layer::B_COURTYARD][usize::from(back)]);
                continue;
            }
            let (kind, side) = match usual {
                Some(u) => (u.1, Some(usize::from(u.2))),
                None => (kind, sides.get(&n).copied()),
            };
            let own = SIDED.iter().find(|s| s.0 == kind).zip(side).map(|(s, side)| s.1[side]);
            // Films say best what a layer is for.
            let on: Vec<Layer> = l.films.iter().filter(|f| shows(f.1, n)).map(|f| *f.0).collect();
            let on: Vec<Layer> = on.into_iter().filter(|f| !f.is_copper()).collect();
            let ours = match (own, on.as_slice()) {
                (Some(own), on) if on.contains(&own) => Some(own),
                (Some(own), _) if !l.films.contains_key(&own) => Some(own),
                (_, [one]) => Some(*one),
                // The factory makes this kind of layer without it.
                (Some(_), []) if used.contains_key(&n) => {
                    unmade.insert(name.clone());
                    None
                }
                _ => None,
            };
            match ours {
                Some(ours) => _ = l.map.insert(n, ours),
                None if kind == Kind::Drill => _ = l.map.insert(n, Layer::DWGS),
                None if used.contains_key(&n) => open.push((n, name)),
                None => {}
            }
        }
        for name in unmade {
            let text = "Drawings that none of the films for the factory shows are on layers of their own, or on the fabrication layer";
            report.item(Level::Info, text, name);
        }
        l.map.insert(0, Layer::CMTS);
        l.add_users(open, report);
        l
    }

    /// What each film shows, by our layer for it.
    fn films(&mut self, d: &Design, sides: &BTreeMap<i32, usize>) {
        for f in &d.films {
            let Some(layer) = self.film_layer(f, d, sides) else { continue };
            let entry = self.films.entry(layer).or_default();
            entry.outlines |= if layer.is_back() { f.outlines.1 } else { f.outlines.0 };
            if entry.oversize == 0.0 {
                entry.oversize = f.oversize;
            }
            for l in &f.layers {
                let own = FilmLayer { layer: l.layer, ..FilmLayer::default() };
                merge(entry.layers.entry(l.layer).or_insert(own), l);
            }
        }
    }

    fn film_layer(&self, f: &Film, d: &Design, sides: &BTreeMap<i32, usize>) -> Option<Layer> {
        let copper: Vec<i32> =
            f.layers.iter().map(|l| l.layer).filter(|l| *l <= d.copper).collect();
        let kind = match f.kind {
            FilmKind::Routing | FilmKind::Plane => {
                let one = [f.layer].into_iter().chain(copper).find(|l| (1..=d.copper).contains(l));
                return self.copper(one?);
            }
            FilmKind::Silk => Kind::Silk,
            FilmKind::Mask => Kind::Mask,
            FilmKind::Paste => Kind::Paste,
            FilmKind::Assembly => Kind::Assembly,
            FilmKind::Drill | FilmKind::Other => return None,
        };
        let by_copper = match copper.as_slice() {
            [one] if *one == 1 => Some(0),
            [one] if *one == d.copper => Some(1),
            _ => None,
        };
        let by_outlines = match f.outlines {
            (true, false) => Some(0),
            (false, true) => Some(1),
            _ => None,
        };
        let of_layers = || f.layers.iter().find_map(|l| sides.get(&l.layer).copied());
        let side = by_copper.or(by_outlines).or_else(|| sides.get(&f.layer).copied());
        let side = side.or_else(of_layers).or_else(|| side_of_name(&f.name))?;
        SIDED.iter().find(|s| s.0 == kind).map(|s| s.1[side])
    }

    /// Layers of people's own.
    fn add_users(&mut self, open: Vec<(i32, String)>, report: &mut Report) {
        const MOST: usize = 45;
        let mut free = (1..=MOST).filter_map(|i| Layer::from_name(&format!("User.{i}")));
        let mut names = BTreeSet::new();
        for (n, name) in open {
            let Some(layer) = free.next() else {
                let text = "KiCad has 45 layers for other drawings, so these are with the comments";
                report.item(Level::Changed, text, name.as_str());
                self.map.insert(n, Layer::CMTS);
                continue;
            };
            let name = if names.insert(name.clone()) { name } else { format!("{name} {n}") };
            self.users.push(LayerDef { layer, name: Some(name), kind: LayerKind::User });
            self.map.insert(n, layer);
        }
    }

    pub fn copper_len(&self) -> usize {
        self.count
    }

    /// The layer with this number if it has copper.
    pub fn copper(&self, n: i32) -> Option<Layer> {
        match usize::try_from(n).ok()? {
            0 => None,
            1 => Some(Layer::F_CU),
            n if n == self.count => Some(Layer::B_CU),
            n if n < self.count => Layer::inner(n as u32 - 1),
            _ => None,
        }
    }

    /// The layer of a drawing, wherever it is made.
    pub fn get(&self, n: i32) -> Layer {
        self.copper(n).or_else(|| self.map.get(&n).copied()).unwrap_or(Layer::CMTS)
    }

    /// Where the lines go that show a part on a copper layer or on all layers.
    pub fn outline(&self, back: bool) -> Layer {
        let silk = SIDED[0].1[usize::from(back)];
        match self.films.get(&silk) {
            Some(f) if !f.outlines => SIDED[3].1[usize::from(back)],
            _ => silk,
        }
    }

    /// The layer that something is made on if its own one is `n`: that of the films which show it.
    /// `None` if there are films, but none has it.
    pub fn made(&self, n: i32, what: What) -> Option<Layer> {
        let usual = match (self.copper(n), what) {
            (Some(l), What::Lines | What::Copper | What::Text) => l,
            // Texts of parts are never copper.
            (Some(l), _) => SIDED[0].1[usize::from(l == Layer::B_CU)],
            (None, _) => self.get(n),
        };
        let shows = |f: &Shown| {
            f.layers.get(&n).is_some_and(|l| match what {
                What::Lines => l.lines,
                What::Copper => l.copper,
                What::Text => l.texts,
                What::Name => l.names,
                What::Type => l.types,
                What::Value => l.values,
            })
        };
        let is_film = |l: Layer| l.is_copper() || SIDED.iter().any(|s| s.1.contains(&l));
        if !is_film(usual) || self.films.get(&usual).is_none_or(shows) {
            return Some(usual);
        }
        if what == What::Copper && usual.is_copper() {
            return Some(usual);
        }
        self.films.iter().find(|f| shows(f.1)).map(|f| *f.0)
    }

    /// The copper layers of ours, always an even number.
    pub fn copper_layers(&self) -> Vec<Layer> {
        let count = self.count.max(2).next_multiple_of(2) as u32;
        let inner = (1..count - 1).filter_map(Layer::inner);
        [Layer::F_CU].into_iter().chain(inner).chain([Layer::B_CU]).collect()
    }

    pub fn defs(&self, d: &Design, report: &mut Report) -> Vec<LayerDef> {
        let mut all: Vec<LayerDef> = Vec::new();
        for layer in self.copper_layers() {
            let n = (1..=d.copper).find(|n| self.copper(*n) == Some(layer));
            let info = n.and_then(|n| d.layers.get(&n));
            if n.is_none() {
                let text = "KiCad needs an even number of copper layers, so an empty one was added";
                report.item(Level::Changed, text, layer.name());
            }
            let name = info.map(|i| i.name.trim().to_owned());
            let name = name.filter(|n| !matches!(n.as_str(), "" | "Top" | "Bottom"));
            let plane = info.is_some_and(|i| i.plane == Plane::Negative);
            let kind = if plane { LayerKind::Power } else { LayerKind::Signal };
            all.push(LayerDef { layer, name, kind });
        }
        all.extend(self.users.iter().cloned());
        all
    }

    /// A layer for drawings that no film shows.
    pub fn hidden(&mut self) -> Layer {
        self.other.unwrap_or_else(|| {
            let taken = self.users.len() + 1;
            let layer = Layer::from_name(&format!("User.{taken}")).unwrap_or(Layer::CMTS);
            if layer != Layer::CMTS {
                let name = Some("Not on films".to_owned());
                self.users.push(LayerDef { layer, name, kind: LayerKind::User });
            }
            self.other = Some(layer);
            layer
        })
    }
}

/// Whether a film has anything of a layer.
fn shows(f: &Shown, n: i32) -> bool {
    f.layers.get(&n).is_some_and(|l| {
        l.pads || l.copper || l.lines || l.texts || l.names || l.types || l.values
    })
}

/// The sides of the layers that have one.
fn sides(d: &Design) -> BTreeMap<i32, usize> {
    let mut out: BTreeMap<i32, usize> = BTreeMap::new();
    for (n, i) in &d.layers {
        let Some(side) = side_of_name(&i.name).filter(|_| *n > d.copper) else { continue };
        out.insert(*n, side);
    }
    // The layers that the outer ones name are surely theirs.
    for (side, n) in [(1, d.copper), (0, 1)] {
        let Some(outer) = d.layers.get(&n) else { continue };
        for (kind, name) in &outer.others {
            let own = d.layers.iter().filter(|l| l.1.kind == *kind && l.1.name == *name);
            out.extend(own.map(|l| (*l.0, side)));
        }
    }
    out.extend([(1, 0), (d.copper, 1)]);
    out
}

/// Files of other programs can leave the table of layers away. The names of the parts are on the
/// silkscreen then.
fn guess(d: &Design) -> BTreeMap<i32, Layer> {
    let mut out = BTreeMap::new();
    if !d.layers.is_empty() {
        return out;
    }
    for (side, layer) in SIDED[0].1.into_iter().enumerate() {
        let mut count: BTreeMap<i32, usize> = BTreeMap::new();
        for p in d.parts.iter().filter(|p| p.back == (side == 1)) {
            for l in p.labels.iter().filter(|l| l.look.text == "Ref.Des.") {
                if l.show != design::Show::Nothing && l.look.layer > d.copper {
                    *count.entry(l.look.layer).or_default() += 1;
                }
            }
        }
        let most = count.into_iter().max_by_key(|c| c.1).map(|c| c.0);
        if let Some(n) = most.filter(|n| !USUAL.iter().any(|u| u.0 == *n)) {
            out.entry(n).or_insert(layer);
        }
    }
    out
}

impl Layers {
    /// Where something of a part goes when the part is on the back: the outer copper layers, and
    /// those that belong to them, change places.
    pub fn turned(&self, n: i32) -> i32 {
        let last = self.count as i32;
        match n {
            1 => last,
            n if n == last => 1,
            n => self.twins.iter().find_map(|(a, b)| match n {
                n if n == *a => Some(*b),
                n if n == *b => Some(*a),
                _ => None,
            }).unwrap_or(n),
        }
    }
}

/// Layers of front and back that belong to the outer copper layers in the same way.
fn twins(d: &Design) -> Vec<(i32, i32)> {
    if d.layers.is_empty() {
        return vec![(21, 28), (23, 22), (26, 29), (27, 30)];
    }
    let own = |copper: i32, kind: Kind| {
        let others = &d.layers.get(&copper)?.others;
        let name = &others.iter().find(|o| o.0 == kind)?.1;
        d.layers.iter().find(|l| l.1.kind == kind && l.1.name == *name).map(|l| *l.0)
    };
    let all = SIDED.iter().filter_map(|(kind, _)| Some((own(1, *kind)?, own(d.copper, *kind)?)));
    all.filter(|(a, b)| a != b).collect()
}
