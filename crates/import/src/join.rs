//! Ties a board to its schematic, so that each part knows its symbol and both call the nets the
//! same. What differs between the two in the other program is reported, not repaired.

use crate::Import;
use crate::board::{Board, Field, Footprint, Net, Text};
use crate::report::{Level, Report};
use crate::schematic::{Power, Schematic};
use crate::write::{self, file_name};
use ecad_geom::Pt;
use ecad_project::Project;
use ecad_schematic::{Audience, Component, Design, Nets, Page, Terminal};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

/// A symbol in one use of its page: the index into [`Schematic::uses`], and that of the part on
/// the page.
pub type Place = (usize, usize);

/// The parts of a schematic with their nets, as KiCad sees them once it is written.
#[derive(Debug, Default)]
pub struct Circuit {
    pub components: Vec<Component>,
    /// By the id of the sheet and that of the symbol, `/id/id/id`.
    by_id: HashMap<String, usize>,
    by_reference: HashMap<String, usize>,
}

impl Import {
    /// Reads the schematic as it is going to be written.
    pub fn circuit(&self) -> Result<Circuit, String> {
        let Some(schematic) = &self.schematic else { return Ok(Circuit::default()) };
        let name = file_name(&self.name);
        let mut pages = Vec::new();
        for (file, text) in write::pages(schematic, &name) {
            let page = Page::parse(text).map_err(|e| format!("{file}: {e}"))?;
            pages.push((PathBuf::from(file), page));
        }
        let project = write::project(self, &name);
        let project = Project::parse(&name, project.as_bytes()).ok_or("the project")?;
        let first = PathBuf::from(format!("{name}.kicad_sch"));
        let design = Design::assemble(project, &first, pages).map_err(|e| e.to_string())?;
        let components = design.components(&Nets::new(&design), Audience::Board);
        let mut c = Circuit::default();
        for (i, part) in components.iter().enumerate() {
            let sheet = &design.sheets[part.sheet].path;
            part.ids.iter().for_each(|id| _ = c.by_id.insert(format!("{sheet}/{id}"), i));
            c.by_reference.entry(part.reference.to_uppercase()).or_insert(i);
        }
        Ok(Circuit { components, ..c })
    }
}

impl Circuit {
    /// The net of a pin of the symbol with this path, `/id/id/id`.
    pub fn net(&self, path: &str, number: &str) -> Option<&str> {
        let part = &self.components[*self.by_id.get(path)?];
        part.terminals.iter().find(|t| t.number == number).map(|t| t.net.as_str())
    }

    fn find(&self, schematic: &Schematic, paths: &[String], place: Place) -> Option<usize> {
        let path = &paths[place.0];
        let page = &schematic.pages[schematic.page_at(path)?];
        let part = page.parts.get(place.1)?;
        let id = format!("{path}/{}", page.part_id(part));
        // Units on other sheets belong to a part that was found on the first one.
        let other = || self.by_reference.get(&schematic.reference(part, path).to_uppercase());
        self.by_id.get(&id).or_else(other).copied()
    }
}

impl Schematic {
    /// The symbols of parts by their designators. `None` for those it does not have.
    pub fn places<'a>(&self, references: impl Iterator<Item = &'a str>) -> Vec<Option<Place>> {
        let mut exact: HashMap<&str, Place> = HashMap::new();
        let mut any: HashMap<String, Place> = HashMap::new();
        let uses = self.uses();
        for (i, u) in uses.iter().enumerate() {
            for (at, p) in self.pages[u.page].parts.iter().enumerate() {
                if self.symbols[p.symbol].power == Power::No {
                    let name = self.reference(p, &u.path);
                    exact.entry(name).or_insert((i, at));
                    any.entry(name.to_uppercase()).or_insert((i, at));
                }
            }
        }
        let find = |r: &str| exact.get(r).or_else(|| any.get(&r.to_uppercase())).copied();
        references.map(find).collect()
    }
}

/// What became of the nets of a board.
#[derive(Clone, Debug, Default)]
pub struct Joined {
    /// The new number of each net the board had.
    pub nets: Vec<Net>,
}

/// Gives the parts of a board what the schematic says about them, and its nets the names they
/// have there. `places` has the symbol of each part.
pub fn join(
    circuit: &Circuit,
    schematic: &Schematic,
    board: &mut Board,
    places: &[Option<Place>],
    report: &mut Report,
) -> Joined {
    let paths: Vec<String> = schematic.uses().into_iter().map(|u| u.path).collect();
    let mut found: Vec<Option<usize>> =
        places.iter().map(|p| p.and_then(|p| circuit.find(schematic, &paths, p))).collect();
    found.resize(board.footprints.len(), None);
    let mut used = HashSet::new();
    let mut matching = 0;
    for (f, found) in board.footprints.iter_mut().zip(&mut found) {
        // Two of them for one symbol would fight over it.
        let Some(c) = found.filter(|i| used.insert(*i)) else {
            *found = None;
            if !f.board_only {
                let text = "Parts on the board that are not in the schematic, in the original too";
                report.item(Level::Info, text, f.reference());
                f.board_only = true;
            }
            continue;
        };
        let c = &circuit.components[c];
        matching += 1;
        if f.reference() != c.reference {
            let text = "Parts that have another designator on the board than in the schematic, in the original too";
            report.item(Level::Info, text, format!("{} is {}", f.reference(), c.reference));
        }
        f.take_from(c);
    }
    for (_, c) in circuit.components.iter().enumerate().filter(|(i, _)| !used.contains(i)) {
        let text = "Parts of the schematic that are not on the board, in the original too";
        report.item(Level::Info, text, c.reference.as_str());
    }

    let differences = report.notes.len();
    let mut open = Vec::new();
    for (f, c) in board.footprints.iter().zip(&found) {
        let Some(c) = c else { continue };
        let pads: HashSet<&str> = f.pads.iter().map(|p| p.number.as_str()).collect();
        let pins = f.pins(&circuit.components[*c]);
        let bare = pins.values().filter(|p| !pads.contains(p.number.as_str()));
        let (loose, wired): (Vec<&Terminal>, _) =
            bare.partition(|p| p.net.is_empty() || p.net.starts_with("unconnected-("));
        let list = |pins: &[&Terminal]| {
            let numbers: Vec<&str> = pins.iter().map(|p| p.number.as_str()).collect();
            format!("{} {}", f.reference(), numbers.join(" "))
        };
        if !wired.is_empty() {
            let text =
                "Pins on a net whose part on the board has no pad for them, in the original too";
            report.item(Level::Info, text, list(&wired));
        }
        if !loose.is_empty() {
            open.push(list(&loose));
        }
    }
    let joined = name_nets(circuit, board, &found, report);
    if matching > 0 && report.notes.len() == differences {
        let nets = board.nets.iter().skip(1).filter(|n| !n.starts_with("unconnected-(")).count();
        report.add(
            Level::Info,
            format!("Checked: the schematic and the board agree on all {nets} nets of the {matching} parts they share"),
        );
    }
    for pins in open {
        let text = "Unused pins whose part on the board has no pad for them, in the original too";
        report.item(Level::Info, text, pins);
    }
    joined
}

impl Footprint {
    fn take_from(&mut self, c: &Component) {
        let sheet = c.sheet_path.trim_end_matches('/');
        self.path = c.ids.first().map(|id| format!("{sheet}/{id}"));
        let name = || c.sheet_fields.first().map_or("", |f| &f.1).to_owned();
        self.sheet_name = if c.sheet_name.is_empty() { name() } else { c.sheet_name.clone() };
        self.sheet_file = c.sheet_fields.get(1).map_or(String::new(), |f| f.1.clone());
        self.board_only = false;
        (self.not_in_bom, self.not_fitted) = (!c.in_bom, c.dnp);
        self.not_in_positions = !c.in_position_files;
        self.filters.clone_from(&c.filters);
        self.units.clone_from(&c.units);
        self.classes.clone_from(&c.classes);
        let first = [("Reference", &c.reference), ("Value", &c.value)];
        let own = |name: &str| !matches!(name, "Reference" | "Value" | "Footprint");
        let others = c.fields.iter().filter(|(name, _)| own(name));
        for (name, value) in first.into_iter().chain(others.map(|(n, v)| (n.as_str(), v))) {
            match self.fields.iter_mut().find(|f| f.name == name) {
                Some(f) => f.text.text.clone_from(value),
                None => {
                    let mut text = Text::hidden(value, self.back);
                    text.position = Pt::default();
                    self.fields.push(Field { name: name.to_owned(), text });
                }
            }
        }
        for (number, pin) in self.pins(c) {
            for p in self.pads.iter_mut().filter(|p| p.number == number) {
                p.pin_name.clone_from(&pin.function);
                let open = if pin.no_connect { "+no_connect" } else { "" };
                p.pin_kind = format!("{}{open}", pin.kind.name());
            }
        }
    }

    /// The pins behind the pads. An own name of a net counts more than one that was made up, where
    /// units share a pin.
    fn pins<'a>(&self, c: &'a Component) -> BTreeMap<&'a str, &'a Terminal> {
        let mut out: BTreeMap<&str, &Terminal> = BTreeMap::new();
        for t in &c.terminals {
            let had = out.entry(&t.number).or_insert(t);
            if is_made_up(&had.net) && !is_made_up(&t.net) {
                *had = t;
            }
        }
        out
    }
}

/// Whether it is a name for a net without one.
fn is_made_up(net: &str) -> bool {
    net.is_empty() || net.starts_with("unconnected-(") || net.starts_with("Net-(")
}

fn name_nets(
    circuit: &Circuit,
    board: &mut Board,
    found: &[Option<usize>],
    report: &mut Report,
) -> Joined {
    // How many pads of a net are on which net of the schematic.
    let mut votes: Vec<BTreeMap<&str, usize>> = vec![BTreeMap::new(); board.nets.len()];
    let mut pins: Vec<BTreeMap<&str, &Terminal>> = Vec::new();
    for (f, c) in board.footprints.iter().zip(found) {
        let own = c.map_or_else(BTreeMap::new, |c| f.pins(&circuit.components[c]));
        for p in f.pads.iter().filter(|p| p.net != 0) {
            if let Some(pin) = own.get(p.number.as_str()).filter(|p| !p.net.is_empty()) {
                *votes[p.net].entry(&pin.net).or_default() += 1;
            }
        }
        pins.push(own);
    }
    // The clearest cases first, so that a name goes to the net with most of its pads.
    let mut order: Vec<(usize, &str, Net)> = votes
        .iter()
        .enumerate()
        .flat_map(|(net, all)| all.iter().map(move |(name, n)| (*n, *name, net)))
        .collect();
    order.sort_by_key(|(n, name, net)| (std::cmp::Reverse(*n), *net, *name));
    let mut names: Vec<Option<String>> = vec![None; board.nets.len()];
    let mut taken: HashMap<String, Net> = HashMap::new();
    for (_, name, net) in &order {
        if names[*net].is_none() && !taken.contains_key(*name) {
            names[*net] = Some((*name).to_owned());
            taken.insert((*name).to_owned(), *net);
        }
    }

    // The others keep theirs. Those with the same name become one.
    let old = std::mem::replace(&mut board.nets, vec![String::new()]);
    let mut out = Joined::default();
    let mut numbers: HashMap<String, Net> = HashMap::new();
    let mut add = |name: String, all: &mut Vec<String>| {
        *numbers.entry(name.clone()).or_insert_with(|| {
            all.push(name);
            all.len() - 1
        })
    };
    for (net, name) in names.into_iter().enumerate() {
        let of_schematic = name.is_some();
        let mut name = name.unwrap_or_else(|| old[net].clone());
        // It is not the net the schematic means by this name.
        while !of_schematic && !votes[net].is_empty() && taken.contains_key(&name) {
            name += "_board";
        }
        out.nets.push(if net == 0 { 0 } else { add(name, &mut board.nets) });
    }
    board.each_net(|n| *n = out.nets[*n]);

    let mut open = HashSet::new();
    for (f, own) in board.footprints.iter_mut().zip(&pins) {
        let reference = f.reference().to_owned();
        for p in &mut f.pads {
            let Some(pin) = own.get(p.number.as_str()) else { continue };
            let here = board.nets[p.net].clone();
            if here == pin.net || !p.layers.iter().any(|l| l.is_copper()) {
                continue;
            }
            // Pads that lead nowhere have a net of their own here.
            if p.net == 0 && pin.net.starts_with("unconnected-(") {
                let mut name = pin.net.clone();
                for i in 1.. {
                    if open.insert(name.clone()) || !pin.no_connect {
                        break;
                    }
                    name = format!("{}_{i}", pin.net);
                }
                p.net = add(name, &mut board.nets);
                continue;
            }
            let shown = |net: &str| match net {
                "" => "no net".to_owned(),
                n if n.starts_with("unconnected-(") => "no net".to_owned(),
                n => ecad_sexpr::markup::unescape(n),
            };
            let text = "Pads whose net on the board is not that of the schematic, in the original too. Updating the board from the schematic would change them";
            let what = format!("{reference}.{} {} / {}", p.number, shown(&here), shown(&pin.net));
            report.item(Level::Info, text, what);
        }
    }
    out
}

impl Board {
    /// Calls `f` with the net of everything that has one.
    pub fn each_net(&mut self, mut f: impl FnMut(&mut Net)) {
        for part in &mut self.footprints {
            part.pads.iter_mut().for_each(|p| f(&mut p.net));
            part.drawings.iter_mut().for_each(|d| f(&mut d.net));
            part.zones.iter_mut().for_each(|z| f(&mut z.net));
        }
        self.tracks.iter_mut().for_each(|t| f(&mut t.net));
        self.vias.iter_mut().for_each(|v| f(&mut v.net));
        self.zones.iter_mut().for_each(|z| f(&mut z.net));
        self.drawings.iter_mut().for_each(|d| f(&mut d.net));
    }
}
