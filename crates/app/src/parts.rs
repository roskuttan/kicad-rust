//! Putting parts on a page: the window to choose a symbol or a footprint, and the part that
//! hangs on the pointer.

use crate::app::{App, Command, Wake};
use crate::blocks::{Deed, to_use};
use crate::document::{Document, Target};
use crate::drawing::{Drawing, Tool, only_named};
use crate::exchange;
use crate::icons::Icon;
use crate::input::Key;
use crate::joins::Rewired;
use crate::line::Line;
use crate::moving::Step;
use crate::page_change::numbered;
use crate::pages::Owner;
use crate::settings::Setting;
use crate::shelf::{self, Fit, Hit, Known, Place, Sample, Shelf};
use crate::spots::Spot;
use crate::theme::{self, Color};
use crate::trial::Attempt;
use crate::ui::{Area, Side, id, text};
use ecad_compute::Compute;
use ecad_geom::{Pt, pt};
use ecad_library::Symbol;
use ecad_library::passive::Passive;
use ecad_parts::sheet;
use ecad_render::View;
use ecad_schematic::{Design, Edit, EditAll, EditError, Mirror, Pairing, Renumber, Turn};
use ecad_sexpr::NodeId;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

const ROW: f32 = 42.0;

/// What the window lets one choose.
enum Kind {
    Part,
    Power,
    /// A footprint for what is selected.
    Footprint(Fit),
}

/// The window to choose something from the libraries.
pub(crate) struct Chooser {
    kind: Kind,
    /// Only one is wanted.
    once: bool,
    query: Line,
    used: Vec<Known>,
    found: Vec<Hit>,
    /// Blocks that go with what is typed. They stand above the parts.
    blocks: Vec<Deed>,
    /// Those that are kept for all projects.
    kept: Vec<ecad_blocks::Kept>,
    /// Where a block goes.
    near: Option<Pt>,
    /// Counts the blocks first, then the parts.
    chosen: usize,
    /// The last one that was asked for, and what came of it.
    pictured: Option<(Place, Result<Arc<Sample>, String>)>,
    asked: Option<(Place, Receiver<Result<Sample, String>>)>,
    /// The picture has changed.
    pub fresh: bool,
    /// Where the picture is on screen, in points.
    pub frame: Area,
    pointer: Option<[f32; 2]>,
    /// This one is taken without asking, once it is there.
    wanted: Option<String>,
    /// This one was taken and is still on its way, as it is in a pack elsewhere.
    waits: Option<Hit>,
    /// Enter was pressed before the libraries were read. Then it means what is found first.
    is_hasty: bool,
}

/// What the libraries have, once it was asked for.
#[derive(Default)]
pub(crate) struct Shelves {
    folder: PathBuf,
    symbols: Slot,
    footprints: Slot,
}

/// Something that is there, or still being read.
#[derive(Default)]
struct Slot {
    ready: Option<Arc<Shelf>>,
    coming: Option<Receiver<Shelf>>,
}

/// A part that hangs on the pointer.
pub(crate) struct Held {
    sample: Arc<Sample>,
    value: Option<String>,
    footprint: Option<String>,
    /// More fields with their values.
    fields: Vec<(String, String)>,
    unit: u32,
    steps: Vec<Step>,
    /// The reference on each sheet that shows the page.
    names: Vec<(String, String)>,
}

/// A symbol at its place.
struct NewSymbol {
    symbol: Arc<Sample>,
    at: Pt,
    unit: u32,
    value: Option<String>,
    footprint: Option<String>,
    fields: Vec<(String, String)>,
    steps: Vec<Step>,
    names: Vec<(String, String)>,
}

impl Attempt for NewSymbol {
    fn apply(&self, e: &mut Edit) -> Result<Vec<NodeId>, EditError> {
        let Some(Symbol { doc, id, .. }) = &self.symbol.symbol else { return Ok(Vec::new()) };
        let node = e.add_symbol(doc, id, self.at, self.unit)?;
        let mut turn = Turn::NONE;
        for step in &self.steps {
            match *step {
                Step::Turn(n) => {
                    for _ in 0..n.rem_euclid(4) {
                        e.rotate(&[node], self.at, true)?;
                        turn = turn.then(Turn::new(90, None));
                    }
                }
                Step::Flip | Step::Over => {
                    let way = match step {
                        Step::Flip => Mirror::LeftRight,
                        _ => Mirror::UpsideDown,
                    };
                    e.mirror(&[node], self.at, way)?;
                    turn = turn.then(Turn::new(0, Some(way)));
                }
            }
        }
        if let Some(value) = &self.value {
            e.set_field(node, "Value", value)?;
        }
        if let Some(footprint) = &self.footprint {
            e.set_field(node, "Footprint", footprint)?;
        }
        for (name, value) in &self.fields {
            e.set_field(node, name, value)?;
        }
        for (path, name) in &self.names {
            // Files before KiCad 7 have no place for this. There it stays `R?`.
            let _ = e.set_reference(node, path, name);
        }
        let pins = self.symbol.pins.get(self.unit as usize - 1).map_or(&[][..], Vec::as_slice);
        if let [a, b] = *pins {
            open_wire(e, self.at + turn.apply(a), self.at + turn.apply(b))?;
        }
        e.tidy()?;
        Ok(vec![node])
    }

    fn settle(&self, all: &mut EditAll, page: usize, new: &[NodeId]) -> Result<(), EditError> {
        ecad_scene::place_fields(all, page, new, false)
    }

    fn is_wired(&self) -> bool {
        true
    }

    fn judge(&self, mut r: Rewired) -> Rewired {
        // A part that is put into a wire is meant to divide its net.
        r.cut.clear();
        only_named(r)
    }
}

/// Takes the piece between two pins out of a wire that both of them are on.
fn open_wire(e: &mut Edit, a: Pt, b: Pt) -> Result<(), EditError> {
    let between = |[from, to]: [Pt; 2], p: Pt| {
        let (d, q) = (to - from, p - from);
        let cross = d.x as i64 * q.y as i64 - d.y as i64 * q.x as i64;
        let along = |a: i32, b: i32, v: i32| (a.min(b)..=a.max(b)).contains(&v);
        cross == 0 && along(from.x, to.x, p.x) && along(from.y, to.y, p.y)
    };
    let under = e.page().lines.iter().find(|l| {
        let line = [l.from, l.to];
        !l.is_bus && a != b && between(line, a) && between(line, b)
    });
    let Some((node, from, to)) = under.map(|l| (l.node, l.from, l.to)) else { return Ok(()) };
    let (first, last) = if from.distance(a) <= from.distance(b) { (a, b) } else { (b, a) };
    e.delete(&[node])?;
    e.add_wire(&[from, first], false)?;
    e.add_wire(&[last, to], false)?;
    Ok(())
}

impl Held {
    fn new(sample: Arc<Sample>, value: Option<String>, footprint: Option<String>) -> Held {
        let (fields, steps, names) = (Vec::new(), Vec::new(), Vec::new());
        Held { sample, value, footprint, fields, unit: 1, steps, names }
    }

    pub fn at(&self, at: Pt) -> Box<dyn Attempt> {
        Box::new(NewSymbol {
            symbol: self.sample.clone(),
            at,
            unit: self.unit,
            value: self.value.clone(),
            footprint: self.footprint.clone(),
            fields: self.fields.clone(),
            steps: self.steps.clone(),
            names: self.names.clone(),
        })
    }

    pub fn id(&self) -> &str {
        self.sample.symbol.as_ref().map_or("", |s| &s.id)
    }

    pub fn is_power(&self) -> bool {
        self.sample.info.is_power
    }

    pub fn turn(&mut self, step: Step) {
        self.steps.push(step);
    }

    /// Finds a reference that is free. The next unit goes to a part that still lacks it, unless
    /// the unit before was taken back.
    pub fn name(&mut self, design: &Design, page: usize) {
        let has = |(path, name): &(String, String)| {
            let is = |p: &ecad_schematic::Part| {
                p.reference == *name && design.sheets[p.sheet].path == *path
            };
            design.parts.iter().any(is)
        };
        if !self.names.iter().all(has) {
            self.unit = 1;
        }
        let new = |e: &mut Edit| {
            let Some(Symbol { doc, id, .. }) = &self.sample.symbol else { return Ok(Vec::new()) };
            let node = e.add_symbol(doc, id, pt(0, 0), self.unit)?;
            // Units only go together if they have the same value.
            if let Some(value) = &self.value {
                e.set_field(node, "Value", value)?;
            }
            Ok(vec![node])
        };
        let names = numbered(design, page, Renumber::New, new);
        self.names = names.into_iter().map(|(_, path, name)| (path, name)).collect();
    }

    fn next(&mut self) {
        self.unit = if self.unit < self.sample.info.units { self.unit + 1 } else { 1 };
    }

    /// What it is, in a word for the status line.
    fn title(&self) -> String {
        let name = &self.sample.info.name;
        let what = match &self.value {
            Some(value) => format!("{name} {value}"),
            None => name.clone(),
        };
        match (self.sample.info.units, self.names.first()) {
            (2.., Some((_, reference))) => {
                format!("{what}, unit {} of {reference}", self.unit)
            }
            (_, Some((_, reference))) if !self.is_power() => format!("{reference}  {what}"),
            _ => what,
        }
    }
}

impl Slot {
    fn want(
        &mut self,
        compute: &Compute,
        wake: &Wake,
        read: impl FnOnce() -> Shelf + Send + 'static,
    ) {
        if self.ready.is_some() || self.coming.is_some() {
            return;
        }
        let (send, coming) = channel();
        let wake = wake.clone();
        compute.pool.spawn(move || {
            if send.send(read()).is_ok() {
                wake();
            }
        });
        self.coming = Some(coming);
    }

    /// Gives `true` when it has just come.
    fn arrive(&mut self) -> bool {
        let Some(shelf) = self.coming.as_ref().and_then(|c| c.try_recv().ok()) else {
            return false;
        };
        (self.ready, self.coming) = (Some(Arc::new(shelf)), None);
        true
    }
}

impl Shelves {
    /// The footprints, once they have been read.
    pub(crate) fn footprint_shelf(&mut self) -> Option<Arc<Shelf>> {
        self.arrive();
        self.footprints.ready.clone()
    }

    /// Starts to read the libraries for a project, if that is not done yet.
    pub(crate) fn want(
        &mut self,
        folder: &Path,
        own: Option<&Path>,
        footprints: bool,
        compute: &Compute,
        wake: &Wake,
    ) {
        if self.folder != folder {
            *self = Shelves { folder: folder.to_owned(), ..Shelves::default() };
        }
        let (folder, own) = (folder.to_owned(), own.map(Path::to_owned));
        let all = move || shelf::libraries(&folder, own.as_deref());
        match footprints {
            true => self.footprints.want(compute, wake, move || Shelf::read_footprints(all())),
            false => self.symbols.want(compute, wake, move || Shelf::read(all())),
        }
        self.arrive();
    }

    /// Reads everything again next time.
    pub fn forget(&mut self) {
        *self = Shelves::default();
    }

    fn arrive(&mut self) -> bool {
        self.symbols.arrive() | self.footprints.arrive()
    }

    fn slot(&self, kind: &Kind) -> &Slot {
        match kind {
            Kind::Footprint(_) => &self.footprints,
            _ => &self.symbols,
        }
    }

    fn shelf(&self, kind: &Kind) -> Arc<Shelf> {
        self.slot(kind).ready.clone().unwrap_or_default()
    }
}

impl Chooser {
    pub fn query_mut(&mut self) -> &mut Line {
        &mut self.query
    }

    pub fn sample(&self) -> Option<&Sample> {
        self.pictured.as_ref().and_then(|(_, s)| s.as_ref().ok()).map(|s| &**s)
    }

    /// How the pins of the chosen one go with its footprint, once that is known.
    fn fit(&self) -> Option<&Pairing> {
        let at = self.hit()?.at;
        let (_, sample) = self.pictured.as_ref().filter(|p| p.0 == at)?;
        sample.as_ref().ok()?.fit.as_ref().filter(|f| f.joined + f.pins.len() > 0)
    }

    /// The chosen part, if it is not a block.
    fn hit(&self) -> Option<&Hit> {
        self.found.get(self.chosen.checked_sub(self.blocks.len())?)
    }

    /// Whether this one has been read.
    fn is_here(&self, hit: &Hit) -> bool {
        self.pictured.as_ref().is_some_and(|(at, sample)| *at == hit.at && sample.is_ok())
    }

    /// Takes this one as soon as it has been loaded.
    fn wait_for(&mut self, hit: Hit) {
        // A click takes the part under the pointer, so that is the one to show.
        let at = self.found.iter().position(|h| h.at == hit.at);
        self.chosen = at.map_or(self.chosen, |i| self.blocks.len() + i);
        // Asks once more where it failed before, as the network may be back.
        self.pictured = None;
        self.waits = Some(hit);
    }

    fn search(&mut self, shelf: &Shelf, doc: Option<&Document>) {
        let query = self.query.text();
        self.found = match &self.kind {
            Kind::Footprint(fit) => shelf.find_footprints(&self.used, query, fit),
            kind => shelf.find(&self.used, query, matches!(kind, Kind::Power)),
        };
        let pages = doc.and_then(|d| d.pages.as_ref()).filter(|_| matches!(self.kind, Kind::Part));
        self.blocks = match pages {
            Some(pages) if query.trim().len() > 1 => to_use(pages, &self.kept, query),
            _ => Vec::new(),
        };
        // Enter takes the first part, unless a block is what was meant.
        let is_meant = |b: &Deed| b.is_meant(query);
        self.chosen = match self.blocks.iter().position(is_meant) {
            Some(i) => i,
            None if self.found.is_empty() => 0,
            None => self.blocks.len(),
        };
    }

    /// Has the chosen one pictured in the background.
    fn picture(
        &mut self,
        shelf: &Arc<Shelf>,
        doc: Option<&Document>,
        compute: &Compute,
        wake: &Wake,
    ) {
        if let Some((at, answer)) = &self.asked
            && let Ok(sample) = answer.try_recv()
        {
            self.pictured = Some((*at, sample.map(Arc::new)));
            self.asked = None;
            self.fresh = true;
        }
        let Some(at) = self.hit().map(|h| h.at) else { return };
        // One at a time: while one is made, the choice may go on.
        if self.asked.is_some() || self.pictured.as_ref().is_some_and(|p| p.0 == at) {
            return;
        }
        let known = shelf.known(&self.used, at).clone();
        let footprint = self.hit().and_then(|h| h.passive.as_ref()?.footprint.clone());
        let footprint = footprint.unwrap_or_else(|| known.info.footprint.clone());
        // What is on a page is quickly taken from there.
        let is_symbol = !matches!(self.kind, Kind::Footprint(_));
        let here = is_symbol && matches!(at, Place::Used(_));
        let here = here.then(|| shelf.symbol(&known, design_of(doc)));
        let (send, answer) = channel();
        let (shelf, wake) = (shelf.clone(), wake.clone());
        let is_elsewhere = shelf.is_elsewhere(&known);
        compute.pool.spawn(move || {
            if is_elsewhere {
                ecad_library::outside::try_again();
            }
            let mut sample = match here {
                Some(symbol) => symbol.and_then(|s| Sample::symbol(s, known.info)),
                None => shelf.sample(&known),
            };
            if let Ok(sample) = &mut sample
                && let Some(symbol) = &sample.symbol
            {
                sample.fit = shelf.fit(symbol, &footprint);
            }
            if send.send(sample).is_ok() {
                wake();
            }
        });
        self.asked = Some((at, answer));
    }

    /// The chosen one, ready to be placed.
    fn take(
        &mut self,
        shelf: &Shelf,
        doc: Option<&Document>,
        hit: &Hit,
    ) -> Result<Arc<Sample>, String> {
        if let Some((_, sample)) = self.pictured.take_if(|p| p.0 == hit.at) {
            return sample;
        }
        let known = shelf.known(&self.used, hit.at);
        let symbol = shelf.symbol(known, design_of(doc))?;
        Sample::symbol(symbol, known.info.clone()).map(Arc::new)
    }
}

/// What is written into the symbol.
fn fields_of(passive: &Passive) -> Vec<(String, String)> {
    let mut all: Vec<_> =
        passive.fields.iter().map(|(name, value)| ((*name).to_owned(), value.clone())).collect();
    if let Some(order) = &passive.order {
        all.push(("Manufacturer".to_owned(), order.maker.to_owned()));
        all.push(("MPN".to_owned(), order.number.clone()));
        all.push(("Datasheet".to_owned(), order.datasheet.to_owned()));
    }
    all
}

/// Says which pins have no pad.
fn lost_pins(pins: &[String]) -> String {
    let shown = pins[..pins.len().min(4)].join(", ");
    match pins.len() {
        1 => format!("Pin {shown} has no pad in this footprint. Choose another footprint."),
        n @ 2..=4 => {
            format!("{n} pins have no pad in this footprint: {shown}. Choose another one.")
        }
        n => {
            format!("{n} pins have no pad in this footprint: {shown} and more. Choose another one.")
        }
    }
}

fn design_of(doc: Option<&Document>) -> Option<&Design> {
    doc.and_then(|d| d.pages.as_ref()).map(|p| &p.design)
}

impl App {
    /// Opens the window to choose a part or a power symbol.
    pub(crate) fn choose_part(&mut self, power: bool) {
        self.drop_tool();
        let Some(doc) = &self.doc else { return };
        let folder = doc.path.parent().map(Path::to_owned).unwrap_or_default();
        self.shelves.want(&folder, self.own_parts.as_deref(), false, &self.compute, &self.wake);
        let used = design_of(Some(doc)).map(shelf::used).unwrap_or_default();
        self.choose(if power { Kind::Power } else { Kind::Part }, used);
    }

    /// Hangs a part on the pointer as soon as the libraries have been read.
    pub(crate) fn take_part(&mut self, id: &str) {
        if self.refuses() {
            return;
        }
        self.ui.unfocus();
        self.choose_part(id.starts_with("power:"));
        if let Some(c) = &mut self.chooser {
            c.wanted = Some(id.to_owned());
        }
        self.take_wanted();
    }

    fn take_wanted(&mut self) {
        let Some(id) = self.chooser.as_ref().and_then(|c| c.wanted.clone()) else { return };
        let Some(mut c) = self.chooser.take() else { return };
        let shelf = self.shelves.shelf(&c.kind);
        let hit = c.found.iter().find(|h| shelf.known(&c.used, h.at).id == id).cloned();
        match hit {
            Some(hit) if shelf.is_elsewhere(shelf.known(&c.used, hit.at)) && !c.is_here(&hit) => {
                c.wanted = None;
                c.wait_for(hit);
                self.chooser = Some(c);
            }
            Some(hit) => self.hold(&mut c, &hit),
            None if self.is_reading_libraries() => self.chooser = Some(c),
            None => {
                let name = id.split_once(':').map_or(&*id, |(_, name)| name);
                c.wanted = None;
                c.query.insert(name);
                c.search(&shelf, self.doc.as_ref());
                self.chooser = Some(c);
            }
        }
    }

    /// The same, looking for something already.
    pub(crate) fn choose_named(&mut self, power: bool, name: &str) {
        self.choose_part(power);
        let Some(c) = &mut self.chooser else { return };
        c.query.insert(name);
        c.search(&self.shelves.shelf(&c.kind), self.doc.as_ref());
    }

    /// The part that is chosen now is put down once, and the pointer is free again.
    pub(crate) fn choose_only_one(&mut self) {
        if let Some(c) = &mut self.chooser {
            c.once = true;
        }
    }

    /// Opens the window to choose a footprint for the selected parts.
    pub(crate) fn choose_footprint(&mut self) {
        self.cancel_move();
        let Some(doc) = &self.doc else { return };
        let folder = doc.path.parent().map(Path::to_owned).unwrap_or_default();
        let Some(pages) = &doc.pages else {
            let parts = doc.chosen_parts();
            if parts.is_empty() {
                return self.tell("Select a part first".to_owned(), false);
            }
            let kind = Kind::Footprint(exchange::fit(&doc.board, &parts));
            let counts = exchange::used(&doc.board);
            self.shelves.want(&folder, self.own_parts.as_deref(), true, &self.compute, &self.wake);
            self.drop_tool();
            self.select(parts.into_iter().map(Target::Part).collect());
            let used = self.shelves.shelf(&kind).named(&counts);
            return self.choose(kind, used);
        };
        let owner = |t: &Target| match *t {
            Target::Part(p) => Some(p),
            Target::Item(i) => doc.part_of(i),
            Target::Net(_) => None,
        };
        let symbol = |p: u32| match pages.owner(p) {
            Owner::Symbol(i) => Some((p, pages.page().symbols[i as usize].node)),
            _ => None,
        };
        let parts: Vec<(u32, NodeId)> =
            doc.selection.iter().filter_map(owner).filter_map(symbol).collect();
        if parts.is_empty() {
            return self.tell("Select a part first".to_owned(), false);
        }
        let nodes: Vec<NodeId> = parts.iter().map(|p| p.1).collect();
        let fit = Fit::new(&pages.design, pages.design.sheets[pages.sheet].page, &nodes);
        let counts = shelf::footprints(&pages.design, None);
        self.shelves.want(&folder, self.own_parts.as_deref(), true, &self.compute, &self.wake);
        self.drop_tool();
        self.select(parts.into_iter().map(|p| Target::Part(p.0)).collect());
        let kind = Kind::Footprint(fit);
        let used = self.shelves.shelf(&kind).named(&counts);
        self.choose(kind, used);
    }

    fn choose(&mut self, kind: Kind, used: Vec<Known>) {
        let is_part = matches!(kind, Kind::Part);
        let kept =
            is_part.then(ecad_blocks::Shelf::usual).flatten().map_or(Vec::new(), |s| s.list());
        let near = self.pointer.filter(|_| !self.over_ui()).map(|p| self.board_point(p));
        let mut chooser = Chooser {
            kind,
            once: false,
            query: Line::default(),
            used,
            found: Vec::new(),
            blocks: Vec::new(),
            kept,
            near,
            chosen: 0,
            pictured: None,
            asked: None,
            fresh: true,
            frame: Area::default(),
            pointer: None,
            wanted: None,
            waits: None,
            is_hasty: false,
        };
        chooser.search(&self.shelves.shelf(&chooser.kind), self.doc.as_ref());
        self.chooser = Some(chooser);
        self.hover(None);
    }

    /// Whether a part or a footprint is being chosen.
    pub fn is_choosing_part(&self) -> bool {
        self.chooser.is_some()
    }

    /// Whether the libraries are still being read.
    pub fn is_reading_libraries(&self) -> bool {
        self.shelves.symbols.coming.is_some() || self.shelves.footprints.coming.is_some()
    }

    /// The names of what the window to choose a part offers, blocks first, with their values.
    pub fn offered_parts(&self) -> Vec<String> {
        let Some(c) = &self.chooser else { return Vec::new() };
        let shelf = self.shelves.shelf(&c.kind);
        let name = |h: &Hit| {
            let id = &shelf.known(&c.used, h.at).id;
            h.value.as_ref().map_or(id.clone(), |v| format!("{id} {v}"))
        };
        let blocks = c.blocks.iter().map(|b| b.words().0);
        blocks.chain(c.found.iter().map(name)).collect()
    }

    /// The pins of the chosen part that have no pad in its footprint. `None` while that is not
    /// known, or if it names no footprint.
    pub fn pins_without_pad(&self) -> Option<Vec<String>> {
        Some(self.chooser.as_ref()?.fit()?.pins.clone())
    }

    /// Hangs a part on the pointer.
    fn hold(&mut self, chooser: &mut Chooser, hit: &Hit) {
        let shelf = self.shelves.shelf(&chooser.kind);
        let known = shelf.known(&chooser.used, hit.at);
        // A part like others in the design gets the footprint that they have.
        let footprint = matches!(hit.at, Place::Used(_)).then(|| known.info.footprint.clone());
        let footprint = footprint.filter(|f| !f.is_empty());
        let taken = chooser.take(&shelf, self.doc.as_ref(), hit);
        match taken {
            Err(e) => self.tell(format!("This part cannot be used: {e}"), true),
            Ok(sample) => {
                let tool =
                    if matches!(chooser.kind, Kind::Power) { Tool::Power } else { Tool::Part };
                let mut held = Held::new(sample, hit.value.clone(), footprint);
                if let Some(p) = &hit.passive {
                    held.footprint = p.footprint.clone().or(held.footprint);
                    held.fields = fields_of(p);
                }
                self.take_up(tool, held);
                if let Some(d) = &mut self.drawing {
                    d.once = chooser.once;
                }
            }
        }
    }

    /// Hangs a part on the pointer that was not chosen from the libraries.
    pub(crate) fn hang(&mut self, sample: Sample) {
        self.drop_tool();
        self.take_up(Tool::Part, Held::new(Arc::new(sample), None, None));
    }

    fn take_up(&mut self, tool: Tool, held: Held) {
        self.select(Vec::new());
        self.drag = None;
        self.drawing = Some(Drawing::holding(tool, held));
        self.show_in_hand();
        if let Some(p) = self.pointer {
            self.draw_to(p);
        }
    }

    /// Puts down the part that hangs on the pointer, and holds the next one.
    pub(crate) fn put_part(&mut self, at: Spot) {
        let Some(held) = self.drawing.as_ref().and_then(|d| d.part.as_ref()) else { return };
        let (what, label) = (held.at(at.at), format!("Place {}", held.sample.info.name));
        let mut new = None;
        self.commit(&label, &*what, |nodes| {
            new = nodes.first().copied();
            Some(Vec::new())
        });
        self.has_put(new);
        if self.drawing.as_ref().is_some_and(|d| d.once) {
            self.drop_tool();
        }
        let pages = self.doc.as_ref().and_then(|d| d.pages.as_ref());
        if let (Some(d), Some(pages)) = (&mut self.drawing, pages) {
            // The next one is shown once the pointer goes on.
            d.trial = None;
            if let Some(held) = &mut d.part {
                held.next();
                held.name(&pages.design, pages.design.sheets[pages.sheet].page);
            }
        }
        self.changed.all();
    }

    pub(crate) fn part_note(&self) -> Option<String> {
        let held = self.drawing.as_ref()?.part.as_ref()?;
        let [turn, flip] = [Command::Turn, Command::Swap].map(|c| self.keys_for(c));
        let title = held.title();
        Some(format!("{title}   Click to place it   {turn} turns, {flip} mirrors, Esc ends"))
    }

    pub(crate) fn show_chooser(&mut self, window: Area) {
        let Some(mut c) = self.chooser.take() else { return };
        if self.shelves.arrive() {
            let chosen = c.hit().map(|h| h.at);
            let shelf = self.shelves.shelf(&c.kind);
            if let (Kind::Footprint(_), Some(doc)) = (&c.kind, &self.doc) {
                let counts = match &doc.pages {
                    Some(pages) => shelf::footprints(&pages.design, None),
                    None => exchange::used(&doc.board),
                };
                c.used = shelf.named(&counts);
            }
            c.search(&shelf, self.doc.as_ref());
            // It may have been missing only until now.
            (c.pictured, c.asked, c.fresh) = (None, None, true);
            // What the design has keeps its place.
            if let Some(Place::Used(_)) = chosen {
                let same = c.found.iter().position(|h| Some(h.at) == chosen);
                c.chosen = same.map_or(c.chosen, |i| c.blocks.len() + i);
            }
        }
        if c.wanted.is_some() {
            self.chooser = Some(c);
            return self.take_wanted();
        }
        let shelf = self.shelves.shelf(&c.kind);
        self.ui.covered = true;
        self.ui.fill(window, 0.0, Color::hex(0).fade(0.35));
        let (mut go, mut close, mut make, mut find) = (None, false, false, false);
        let (mut block, mut entered) = (None, false);
        let typed = std::mem::take(&mut self.ui.input.text);
        let before = c.query.text().to_owned();
        c.query.insert(&typed);
        c.is_hasty &= typed.is_empty();
        let mods = self.ui.input.mods;
        let w = 880.0f32.min(window.w - 24.0);
        let h = 560.0f32.min(window.h - 24.0);
        let area = Area::new((window.w - w) / 2.0, ((window.h - h) * 0.4).max(12.0), w, h);
        let foot = if matches!(c.kind, Kind::Part) { 34.0 } else { 0.0 };
        let view = h - 52.0 - 12.0 - foot;
        for key in std::mem::take(&mut self.ui.input.keys) {
            let last = (c.blocks.len() + c.found.len()).saturating_sub(1);
            match key {
                Key::Escape => close = true,
                Key::Enter => {
                    entered = true;
                    go = c.hit().cloned();
                    block = c.blocks.get(c.chosen).cloned();
                    if go.is_none() && self.is_reading_libraries() {
                        // A block that only looks alike is not what was meant.
                        block = block.filter(|b| b.is_meant(c.query.text()));
                        c.is_hasty = block.is_none();
                    }
                }
                Key::Down | Key::Tab => c.chosen = (c.chosen + 1).min(last),
                Key::Up => c.chosen = c.chosen.saturating_sub(1),
                Key::PageDown => c.chosen = (c.chosen + 8).min(last),
                Key::PageUp => c.chosen = c.chosen.saturating_sub(8),
                key => {
                    c.is_hasty = false;
                    c.query.key(key, mods);
                }
            }
            let top = c.chosen as f32 * ROW;
            self.ui.reveal("parts", view, top, top + ROW);
        }
        if c.query.text() != before {
            c.search(&shelf, self.doc.as_ref());
            let top = c.chosen as f32 * ROW;
            self.ui.reveal("parts", view, top, top + ROW);
            // Enter in the same moment means what is found now.
            if go.is_some() || block.is_some() {
                (go, block) = (c.hit().cloned(), c.blocks.get(c.chosen).cloned());
            }
        }

        if c.is_hasty && !self.is_reading_libraries() {
            c.is_hasty = false;
            (go, block) = (c.hit().cloned(), c.blocks.get(c.chosen).cloned());
        }

        // Whoever goes on to something else doesn't wait any more.
        c.waits = c.waits.take().filter(|w| c.hit().is_some_and(|h| h.at == w.at));
        let came =
            c.waits.as_ref().is_some_and(|w| c.pictured.as_ref().is_some_and(|p| p.0 == w.at));
        let came = came.then(|| c.waits.take()).flatten();

        let is_address =
            matches!(c.kind, Kind::Part) && crate::add_parts::is_address(c.query.text());
        let mut fetch = entered && is_address;
        let is_order =
            matches!(c.kind, Kind::Part) && !is_address && sheet::is_order(c.query.text());
        let is_nowhere = c.found.is_empty() && c.blocks.is_empty() && !self.is_reading_libraries();
        find |= entered && is_order && is_nowhere;

        self.ui.panel(area);
        let mut rest = area;
        let mut field = rest.cut_top(52.0);
        let (icon, hint) = match c.kind {
            Kind::Part => {
                (Icon::Part, "Find a part or a block, such as LM358, 10k 0603 or 12V to 3.3V 1A")
            }
            Kind::Power => (Icon::Power, "Find a power symbol, such as GND or +3V3"),
            Kind::Footprint(_) => (Icon::Part, "Find a footprint, such as 0603 or SOIC-8"),
        };
        self.ui.icon(field.cut_left(48.0), icon, 18.0, theme::QUIET);
        field.cut_right(16.0);
        if c.query.text().is_empty() {
            self.ui.text(field, Side::Left, hint, text(16.0, theme::FAINT));
        }
        let style = text(16.0, theme::TEXT);
        self.ui.typed(id("part query"), field, &mut c.query, field.h, style);
        self.ui.fill(Area::new(area.x + 1.0, rest.y, area.w - 2.0, 1.0), 0.0, theme::PANEL_EDGE);
        rest = rest.inset(0.0, 6.0);

        let side = rest.cut_right(if w > 620.0 { 340.0 } else { 0.0 });
        if matches!(c.kind, Kind::Part) {
            let mut foot = rest.cut_bottom(34.0);
            self.ui.fill(Area { h: 1.0, ..foot }, 0.0, theme::PANEL_EDGE);
            foot = foot.inset(12.0, 0.0);
            foot.cut_top(6.0);
            let more = foot.cut_right(150.0);
            if self.ui.side_button("make part", more, "Make by hand") {
                make = true;
            }
            foot.cut_right(8.0);
            let more = foot.cut_right(110.0);
            if self.ui.side_button("add parts", more, "Add from file") {
                self.choose_part_files();
            }
            let quiet = text(theme::SMALL, theme::QUIET);
            if let Some(coming) = self.adding.awaited() {
                let words = format!("Waiting for the datasheet of {coming}");
                self.ui.text(foot, Side::Left, &words, quiet);
            } else if is_order && !c.found.is_empty() {
                let more = foot.cut_left(150.0);
                find |= self.ui.side_button("get sheet", more, "Find its datasheet");
            } else {
                let words = "Not here? Drop its file on the window";
                self.ui.text(foot, Side::Left, words, quiet);
            }
        }
        let list = rest;
        if c.found.is_empty() && c.blocks.is_empty() {
            let place = Area { h: ROW, ..list };
            let what = match self.is_reading_libraries() {
                _ if is_address => "This is an address",
                true => "Reading the libraries",
                false if shelf.all.is_empty() => "No libraries on this computer",
                false => "Nothing found",
            };
            self.ui.text(place, Side::Center, what, text(theme::BODY, theme::QUIET));
            if is_address {
                let words = "If a pack of parts is there, all its parts can be found here. Only those that you take are loaded.";
                let w = 340.0f32.min(list.w - 24.0);
                let mut more = Area::new(list.x + (list.w - w) / 2.0, place.bottom(), w, 100.0);
                let style = text(theme::BODY, theme::QUIET);
                let used = self.ui.paragraph(more, words, 18.0, style);
                more.cut_top(used + 12.0);
                let button = Area { w: 130.0, h: 28.0, ..more };
                fetch |= self.ui.main_button("Add the pack", button);
            }
            if is_nowhere && !is_address && !is_order && matches!(c.kind, Kind::Part) {
                let words = "Drop a file with it on the window: a part, its datasheet or a pack of parts. Or paste the address of a pack above.";
                let w = 340.0f32.min(list.w - 24.0);
                let more = Area::new(list.x + (list.w - w) / 2.0, place.bottom(), w, 80.0);
                self.ui.paragraph(more, words, 18.0, text(theme::BODY, theme::QUIET));
            }
            if is_order && is_nowhere {
                let words = "Its datasheet is enough. Save the PDF, and the part is made from it: symbol, footprint and 3D body.";
                let w = 340.0f32.min(list.w - 24.0);
                let mut more = Area::new(list.x + (list.w - w) / 2.0, place.bottom(), w, 100.0);
                let style = text(theme::BODY, theme::QUIET);
                let used = self.ui.paragraph(more, words, 18.0, style);
                more.cut_top(used + 12.0);
                let button = Area { w: 170.0, h: 28.0, ..more };
                find |= self.ui.main_button("Find its datasheet", button);
            }
        }
        let mut chosen = c.chosen;
        let moved = self.ui.input.pointer != c.pointer && c.pointer.is_some();
        c.pointer = self.ui.input.pointer;
        self.ui.scrolled("parts", list, |ui, at| {
            let row_of = |i: usize| Area::new(at.x + 6.0, at.y + i as f32 * ROW, at.w - 12.0, ROW);
            for (i, deed) in c.blocks.iter().enumerate() {
                let row = row_of(i);
                let r = ui.sense(id(("block found", i)), row);
                if r.hovered && moved {
                    chosen = i;
                }
                if r.clicked {
                    block = Some(deed.clone());
                }
                if i == c.chosen {
                    ui.fill(row, theme::SMALL_RADIUS, theme::PRESSED);
                }
                let (title, note) = deed.words();
                let mut inner = row.inset(12.0, 4.0);
                let mut first = inner.cut_top(18.0);
                let faint = text(theme::SMALL, theme::FAINT);
                ui.text(first.cut_right(40.0), Side::Right, "Block", faint);
                ui.text(first, Side::Left, &title, text(theme::BODY, theme::TEXT).medium());
                let quiet = text(theme::SMALL, theme::QUIET);
                ui.text(inner.cut_top(16.0), Side::Left, &note, quiet);
            }
            for (i, hit) in (c.blocks.len()..).zip(&c.found) {
                let row = row_of(i);
                if row.bottom() < list.y || row.y > list.bottom() {
                    continue;
                }
                let r = ui.sense(id(("part", i)), row);
                if r.hovered && moved {
                    chosen = i;
                }
                if r.clicked {
                    go = Some(hit.clone());
                }
                if i == c.chosen {
                    ui.fill(row, theme::SMALL_RADIUS, theme::PRESSED);
                }
                let known = shelf.known(&c.used, hit.at);
                let bare = known.info.description.is_empty();
                let mut inner = row.inset(12.0, if bare { 12.0 } else { 4.0 });
                let mut first = inner.cut_top(18.0);
                let note = match known.used {
                    0 => known.id.split_once(':').map_or(String::new(), |(l, _)| l.to_owned()),
                    n => format!("{n} in this design"),
                };
                let used = ui.width(&note, text(theme::SMALL, theme::FAINT));
                let place = first.cut_right(used.min(first.w * 0.5) + 1.0);
                ui.text(place, Side::Right, &note, text(theme::SMALL, theme::FAINT));
                first.cut_right(12.0);
                let title = text(theme::BODY, theme::TEXT).medium();
                let wide = ui.text(first, Side::Left, &known.info.name, title);
                if let Some(value) = &hit.value {
                    first.cut_left(wide + 8.0);
                    let more = hit.passive.as_ref().map_or(String::new(), |p| p.summary());
                    let value = format!("{value} {more}");
                    let style = text(theme::BODY, ui.light).medium();
                    ui.text(first, Side::Left, value.trim_end(), style);
                }
                let quiet = text(theme::SMALL, theme::QUIET);
                ui.text(inner.cut_top(16.0), Side::Left, &known.info.description, quiet);
            }
            (c.blocks.len() + c.found.len()) as f32 * ROW
        });
        c.chosen = chosen;
        c.picture(&shelf, self.doc.as_ref(), &self.compute, &self.wake);
        self.show_sample(&mut c, &shelf, side);

        if self.ui.input.pressed.is_some() && !self.ui.hovers(area) {
            close = true;
        }
        if let Some(hit) =
            go.take_if(|h| shelf.is_elsewhere(shelf.known(&c.used, h.at)) && !c.is_here(h))
        {
            c.wait_for(hit);
        }
        if let Some(hit) = came.filter(|_| !close) {
            match &c.pictured {
                Some((_, Err(e))) => self.tell(format!("This part cannot be loaded: {e}"), true),
                _ => go = go.or(Some(hit)),
            }
        }
        if fetch {
            self.adding.fetch(c.query.text());
            self.tell("Looking for the pack".to_owned(), false);
        } else if find {
            self.get_sheet(c.query.text().trim());
        } else if make {
            let query = c.query.text().trim().to_owned();
            self.make_part_named(&query);
        } else if let Some(deed) = block {
            self.use_block(&deed, c.query.text(), c.near);
        } else if let Some(hit) = go {
            if let Kind::Footprint(_) = c.kind {
                let id = shelf.known(&c.used, hit.at).id.clone();
                match self.on_schematic() {
                    true => drop(self.set(&Setting::Field("Footprint".to_owned()), &id)),
                    false => self.exchange_footprints(&id),
                }
            } else {
                self.hold(&mut c, &hit);
            }
        } else if !close {
            self.chooser = Some(c);
        }
    }

    /// The picture of the chosen part, and what there is to know about it.
    fn show_sample(&mut self, c: &mut Chooser, shelf: &Shelf, area: Area) {
        c.frame = Area::default();
        if area.w < 1.0 {
            return;
        }
        let mut rest = area.inset(12.0, 6.0);
        rest.cut_left(-6.0);
        let picture = rest.cut_top(rest.h * 0.56);
        if let Some(deed) = c.blocks.get(c.chosen).cloned() {
            return self.show_block(&deed, area.inset(12.0, 6.0));
        }
        let is_symbol = c.sample().is_none_or(|s| s.symbol.is_some());
        let back = if is_symbol { theme::PAGE } else { theme::BOARD };
        self.ui.frame(picture, theme::SMALL_RADIUS, back, theme::PANEL_EDGE);
        let Some(hit) = c.hit().cloned() else { return };
        let known = shelf.known(&c.used, hit.at);
        match &c.pictured {
            // Never the picture of another part under this name.
            Some((at, Ok(_))) if *at == hit.at => c.frame = picture.inset(10.0, 10.0),
            Some((at, Err(e))) if *at == hit.at => {
                let quiet = text(theme::SMALL, theme::QUIET);
                self.ui.paragraph(picture.inset(16.0, 16.0), e, 16.0, quiet);
            }
            _ if shelf.is_elsewhere(known) => {
                let words = if c.waits.is_some() { "Loading, then it is yours" } else { "Loading" };
                let quiet = text(theme::SMALL, theme::QUIET);
                self.ui.text(picture, Side::Center, words, quiet);
            }
            _ => {}
        }
        rest.cut_top(12.0);
        let title = text(theme::TITLE, theme::TEXT).semibold();
        self.ui.text(rest.cut_top(22.0), Side::Left, &known.info.name, title);
        let quiet = text(theme::BODY, theme::QUIET);
        let mut words = rest;
        words.h = 54.0;
        let used = self.ui.paragraph(words, &known.info.description, 18.0, quiet);
        rest.cut_top(used + 8.0);
        let info = &known.info;
        let pins = match (info.pins, info.units) {
            (n, 1) => n.to_string(),
            (n, units) => format!("{n} in {units} units, placed one after the other"),
        };
        let count = if matches!(c.kind, Kind::Footprint(_)) { "Pads" } else { "Pins" };
        let shown = |s: &str| (!s.is_empty()).then(|| s.to_owned());
        let library = known.id.split_once(':').map(|(l, _)| l.to_owned());
        let passive = hit.passive.as_deref();
        let footprint = passive.and_then(|p| p.footprint.clone());
        let order = passive.and_then(|p| p.order.as_ref());
        let fit = c.fit();
        let lost = fit.filter(|f| !f.pins.is_empty()).map(|f| lost_pins(&f.pins));
        for (label, value) in [
            (count, (!info.is_power).then_some(pins)),
            ("Library", library),
            ("Source", shelf.source(known).map(str::to_owned)),
            ("Footprint", footprint.or_else(|| shown(&info.footprint))),
            (
                "Checked",
                fit.filter(|f| f.pins.is_empty()).map(|_| "Every pin has a pad".to_owned()),
            ),
            ("Order as", order.map(|o| format!("{} {}", o.maker, o.number))),
            ("Datasheet", shown(order.map_or(&*info.datasheet, |o| o.datasheet))),
        ] {
            let Some(value) = value else { continue };
            let mut row = rest.cut_top(20.0);
            if row.bottom() > area.bottom() {
                break;
            }
            let name = text(theme::SMALL, theme::FAINT);
            self.ui.text(row.cut_left(70.0), Side::Left, label, name);
            self.ui.text(row, Side::Left, &value, text(theme::SMALL, theme::TEXT));
        }
        if let Some(note) = &lost {
            rest.cut_top(8.0);
            let warning = text(theme::SMALL, theme::WARNING);
            let used = self.ui.paragraph(rest, note, 16.0, warning);
            rest.cut_top(used);
        }
        if let Some(note) = passive.and_then(|p| p.note.as_ref()) {
            rest.cut_top(8.0);
            self.ui.paragraph(rest, note, 16.0, text(theme::SMALL, theme::WARNING));
        }
        if shelf.all.is_empty() && !self.is_reading_libraries() {
            let words = "KiCad's libraries were not found on this computer, so only the \
                         ones that this design has are listed.";
            rest.cut_top(8.0);
            self.ui.paragraph(rest, words, 16.0, text(theme::SMALL, theme::WARNING));
        }
    }

    /// What there is to know about a block.
    fn show_block(&mut self, deed: &Deed, area: Area) {
        let mut rest = area;
        let (title, note) = deed.words();
        self.ui.text(
            rest.cut_top(22.0),
            Side::Left,
            &title,
            text(theme::TITLE, theme::TEXT).semibold(),
        );
        let used = self.ui.paragraph(rest, &note, 18.0, text(theme::BODY, theme::QUIET));
        rest.cut_top(used + 12.0);
        for (name, line) in self.block_details(Some(deed), rest.w) {
            if rest.h < 18.0 {
                break;
            }
            let mut row = rest.cut_top(18.0);
            self.ui.text(row.cut_left(120.0), Side::Left, &name, text(theme::SMALL, theme::QUIET));
            self.ui.text(row, Side::Left, &line, text(theme::SMALL, theme::TEXT));
        }
    }

    /// The part that a window shows, and where.
    pub(crate) fn shown_sample(&self) -> Option<(&Sample, Area)> {
        if let Some(frame) = self.new_part.frame() {
            return Some((self.new_part.sample()?, frame));
        }
        let c = self.chooser.as_ref().filter(|c| c.frame.w > 0.0)?;
        Some((c.sample()?, c.frame))
    }

    /// How the picture of the chosen part is drawn, and its corner in pixels.
    pub(crate) fn sample_view(&self) -> Option<(View, [f32; 2])> {
        let (sample, frame) = self.shown_sample()?;
        let k = self.ui.scale;
        let corner = [(frame.x * k).round(), (frame.y * k).round()];
        let size = [(frame.w * k) as u32, (frame.h * k) as u32];
        let mut view = View::fit(sample.bounds, size[0], size[1]);
        // Small ones do not fill it.
        let most = if sample.symbol.is_some() { 12e-6 } else { 60e-6 };
        view.scale = view.scale.min(most * k as f64);
        view.thinnest = if sample.symbol.is_some() { k } else { 0.0 };
        Some((view, corner))
    }
}
