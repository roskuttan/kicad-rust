//! An open board or schematic with everything the window needs to show it and find things on it.

use crate::change::{Stamp, Versions, nearest};
use crate::filling::Filling;
use crate::index::{Hit, Index};
use crate::loose::{Loose, Search};
use crate::pages::{Pages, is_fill};
use crate::project::new_name;
use crate::theme::{self, Color};
use ecad_board::{Board, Layer, NetId, PadKind};
use ecad_geom::{Pt, Rect};
use ecad_render::{Paint, look};
use ecad_scene::{Item, Memory, Scene, Sheet, Source, Surface};
use ecad_schematic::{Design, Others};
use ecad_sexpr::markup::unescape;
use rayon::prelude::*;
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Something that can be selected.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Target {
    /// Index into [`Scene::items`].
    Item(u32),
    /// A footprint, or a symbol, sheet or label with all that belongs to it.
    Part(u32),
    Net(NetId),
}

/// Something to go to, which may be on another sheet of a schematic.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Goal {
    Here(Target),
    /// What was drawn for this on a sheet.
    There(usize, Source),
    Sheet(usize),
}

/// One row of the layer list, and one sheet of the picture.
#[derive(Clone, Debug)]
pub struct LayerRow {
    pub surface: Surface,
    pub name: String,
    pub visible: bool,
}

impl LayerRow {
    pub fn color(&self) -> Color {
        theme::surface(self.surface)
    }

    pub fn layer(&self) -> Option<Layer> {
        match self.surface {
            Surface::Layer(l) => Some(l),
            _ => None,
        }
    }

    pub fn is_copper(&self) -> bool {
        self.layer().is_some_and(Layer::is_copper)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Preset {
    Front,
    Back,
    Copper,
    Default,
}

/// A pad or track that can carry a name.
#[derive(Clone, Copy, Debug)]
pub struct Nameable {
    /// The smaller of its two sides.
    pub width: ecad_geom::Nm,
    pub bounds: Rect,
    /// Footprint and pad, or the track twice.
    pub index: (u32, u32),
}

pub struct Document {
    pub path: PathBuf,
    /// Empty for a schematic.
    pub board: Arc<Board>,
    /// Of a schematic. The scene shows one of them.
    pub pages: Option<Pages>,
    pub scene: Scene,
    pub index: Index,
    /// Copper from the front to the back, then everything else. Holes are not listed.
    pub layers: Vec<LayerRow>,
    /// The layer drawn above the others.
    pub active: Option<Surface>,
    pub selection: Vec<Target>,
    pub hover: Option<Target>,
    /// Items of each part, which lie next to each other.
    parts: Vec<Range<u32>>,
    /// Box around each part without its texts, which may be far away.
    bodies: Vec<Rect>,
    nets: Vec<Vec<u32>>,
    /// The widest first, so that a far view need not look at the many small ones.
    pub wide_pads: Vec<Nameable>,
    pub wide_tracks: Vec<Nameable>,
    /// Item of the first track. The others follow in order.
    pub first_track: u32,
    /// The item of the first via.
    pub first_via: u32,
    /// As people read them. Files write some characters as `{slash}` and the like.
    net_names: Vec<String>,
    /// Also lists the layers that nothing is on, to draw on them.
    all_layers: bool,
    pub(crate) versions: Versions,
    /// Pages of a schematic that were changed since they were read or saved.
    pub(crate) touched: HashSet<usize>,
    /// Makes drawing the board again fast.
    memory: Memory,
    /// What was not connected when it was last looked at.
    pub loose: Option<Loose>,
    pub(crate) search: Search,
    pub(crate) filling: Filling,
    pub(crate) laid: crate::clip::Laid,
    /// Those there are.
    pub(crate) variants: Vec<ecad_schematic::Variant>,
    /// Their names are not in the project file yet.
    pub(crate) names_changed: bool,
}

const FRONT: [Layer; 6] = [
    Layer::F_SILK,
    Layer::F_MASK,
    Layer::F_PASTE,
    Layer::F_ADHES,
    Layer::F_FAB,
    Layer::F_COURTYARD,
];
const BACK: [Layer; 6] = [
    Layer::B_SILK,
    Layer::B_MASK,
    Layer::B_PASTE,
    Layer::B_ADHES,
    Layer::B_FAB,
    Layer::B_COURTYARD,
];

/// What follows from the board or the page alone.
struct Drawn {
    scene: Scene,
    index: Index,
    parts: Vec<Range<u32>>,
    bodies: Vec<Rect>,
    nets: Vec<Vec<u32>>,
}

impl Drawn {
    /// Goes faster with what is left of the time before a change.
    fn new(
        board: &Board,
        pages: Option<&mut Pages>,
        memory: &mut Memory,
        before: Option<(&Scene, Index)>,
    ) -> Drawn {
        let shapes = |scene: &Scene| match before {
            Some((old, index)) => Index::again(scene, &old.sheets, index),
            None => Index::new(scene),
        };
        if let Some(pages) = pages {
            let scene = pages.build();
            let index = shapes(&scene);
            let count = [pages.part_count(), pages.nets.all.len() + 1];
            let is_text = |s| pages.is_field(s);
            return Drawn::sort(scene, index, count, |s| pages.part_of(s), is_text);
        }
        let mut scene = ecad_scene::build_again(board, memory);
        crate::edges::add(board, &mut scene);
        let index = shapes(&scene);
        let count = [board.footprints.len(), board.nets.len()];
        let is_text = |s| matches!(s, Source::FootprintText { .. });
        Drawn::sort(scene, index, count, footprint_of, is_text)
    }

    /// Finds the items of each part and net, of which there are `count`.
    fn sort(
        scene: Scene,
        index: Index,
        count: [usize; 2],
        part_of: impl Fn(Source) -> Option<u32>,
        is_text: impl Fn(Source) -> bool,
    ) -> Drawn {
        let mut parts = vec![0..0; count[0]];
        let mut nets = vec![Vec::new(); count[1]];
        for (i, item) in scene.items.iter().enumerate() {
            let i = i as u32;
            if let Some(f) = part_of(item.source) {
                let part: &mut Range<u32> = &mut parts[f as usize];
                *part = if part.start == part.end { i..i + 1 } else { part.start..i + 1 };
            }
            if item.net != NetId::NONE
                && let Some(net) = nets.get_mut(item.net.0 as usize)
            {
                net.push(i);
            }
        }
        let bodies = parts.iter().map(|part| {
            part.clone()
                .filter(|&i| !is_text(scene.items[i as usize].source))
                .fold(Rect::EMPTY, |r, i| r.union(index.boxes[i as usize]))
        });
        let bodies = bodies.collect();
        Drawn { scene, index, parts, bodies, nets }
    }
}

impl Document {
    /// Says in words what is wrong if it cannot.
    pub fn open(path: &Path) -> Result<Document, String> {
        let is_old = ecad_schematic::is_old(path);
        if is_old || path.extension().is_some_and(|e| e == "kicad_sch") {
            let design = Design::load(path).map_err(|e| e.to_string())?;
            let pages = design.pages.len();
            let mut doc = Document::schematic(new_name(path), design);
            if is_old {
                // Nothing is on disk yet, so the first time all of it is written.
                doc.touched.extend(0..pages);
                doc.versions.page_stamps = vec![None; pages];
            } else {
                doc.versions.page_stamps = doc.page_stamps();
            }
            return Ok(doc);
        }
        let stamp = Stamp::of(path);
        let board = Board::open(path).map_err(|e| e.to_string())?;
        let mut doc = Document::new(path.to_owned(), board);
        doc.versions.stamp = stamp;
        Ok(doc)
    }

    pub fn new(path: PathBuf, board: Board) -> Document {
        Document::of(path, board, None)
    }

    pub fn schematic(path: PathBuf, design: Design) -> Document {
        let nothing =
            Board::parse("(kicad_pcb (version 20240108))").expect("an empty board is a board");
        Document::of(path, nothing, Some(Pages::new(design)))
    }

    fn of(path: PathBuf, board: Board, pages: Option<Pages>) -> Document {
        let mut doc = Document {
            path,
            board: Arc::new(board),
            pages,
            scene: Scene {
                sheets: Vec::new(),
                tiles: Vec::new(),
                items: Vec::new(),
                bounds: Rect::EMPTY,
                bad_outlines: Vec::new(),
            },
            index: Index::default(),
            layers: Vec::new(),
            active: None,
            selection: Vec::new(),
            hover: None,
            parts: Vec::new(),
            bodies: Vec::new(),
            nets: Vec::new(),
            wide_pads: Vec::new(),
            wide_tracks: Vec::new(),
            first_track: 0,
            first_via: 0,
            net_names: Vec::new(),
            all_layers: false,
            versions: Versions::default(),
            touched: HashSet::new(),
            memory: Memory::default(),
            loose: None,
            search: Search::Due,
            filling: Filling::default(),
            laid: Default::default(),
            variants: Vec::new(),
            names_changed: false,
        };
        doc.redraw();
        doc
    }

    pub fn is_schematic(&self) -> bool {
        self.pages.is_some()
    }

    /// Shows another sheet of a schematic. Nets go through all sheets, so they stay selected.
    pub fn show_sheet(&mut self, sheet: usize) {
        let Some(pages) = self.pages.as_mut().filter(|p| p.sheet != sheet) else { return };
        pages.sheet = sheet;
        let nets = self.selection.iter().filter(|t| matches!(t, Target::Net(_)));
        let nets = nets.copied().collect();
        self.redraw();
        self.selection = nets;
    }

    /// The target that a goal is, if it can be seen without going to another sheet.
    pub fn here(&self, goal: Goal) -> Option<Target> {
        match goal {
            Goal::Here(t) => Some(t).filter(|t| self.has(*t)),
            Goal::There(sheet, s) => {
                let pages = self.pages.as_ref().filter(|p| p.sheet == sheet)?;
                let i = self.scene.items.iter().position(|i| i.source == s)? as u32;
                Some(pages.target(s, i))
            }
            Goal::Sheet(_) => None,
        }
    }

    /// The sheet that one has to be on to see this.
    pub fn sheet_of(&self, goal: Goal) -> Option<usize> {
        let pages = self.pages.as_ref()?;
        match goal {
            Goal::There(sheet, _) | Goal::Sheet(sheet) => Some(sheet),
            Goal::Here(Target::Net(n)) if self.net_items(n).is_empty() => {
                let net = pages.nets.all.get((n.0 as usize).checked_sub(1)?)?;
                net.items.first().map(|i| i.0)
            }
            Goal::Here(_) => Some(pages.sheet),
        }
    }

    /// Brings everything up to date after the board has changed. Lets go of the selection, as
    /// items may have other numbers now.
    pub(crate) fn redraw(&mut self) {
        let before = Some((&self.scene, std::mem::take(&mut self.index)));
        let Drawn { scene, index, parts, bodies, nets } =
            Drawn::new(&self.board, self.pages.as_mut(), &mut self.memory, before);
        (self.wide_pads, self.wide_tracks) = nameable(&self.board);
        let first = |s: Source| scene.items.iter().position(|i| i.source == s).unwrap_or(0) as u32;
        (self.first_track, self.first_via) = (first(Source::Track(0)), first(Source::Via(0)));
        self.net_names = match &self.pages {
            Some(p) => p.net_names(),
            None => self.board.nets.iter().map(|n| unescape(n)).collect(),
        };
        let layers = rows(&self.board, &scene, self.all_layers);
        let before = std::mem::replace(&mut self.layers, layers);
        self.keep_look(&before, self.active);
        self.scene = scene;
        self.index = index;
        self.parts = parts;
        self.bodies = bodies;
        self.nets = nets;
        self.selection.clear();
        self.hover = None;
        self.search = Search::Due;
        self.variants = self.find_variants();
    }

    /// Shows the same layers or the same sheet as an earlier reading of the file.
    pub fn look_like(&mut self, old: &Document) {
        self.choose_variant(old.variant());
        self.keep_look(&old.layers, old.active);
        if let (Some(old), Some(new)) = (&old.pages, &self.pages) {
            let same = new.design.sheets.iter().position(|s| s.path == old.path());
            self.show_sheet(same.unwrap_or(0));
        }
    }

    /// Lists all layers that the board has, or only those with something on them.
    pub(crate) fn list_all_layers(&mut self, all: bool) {
        self.all_layers = all;
        let layers = rows(&self.board, &self.scene, all);
        let before = std::mem::replace(&mut self.layers, layers);
        self.keep_look(&before, self.active);
    }

    /// Shows the same layers as before.
    pub fn keep_look(&mut self, before: &[LayerRow], active: Option<Surface>) {
        for r in &mut self.layers {
            if let Some(o) = before.iter().find(|o| o.surface == r.surface) {
                r.visible = o.visible;
            }
        }
        self.active = active.filter(|s| self.layers.iter().any(|r| r.surface == *s));
    }

    /// The file's name without its ending.
    pub fn name(&self) -> String {
        self.path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
    }

    /// Box around the board's edge, on the middle of its lines. Empty if it has none.
    pub fn edge(&self) -> Rect {
        let lines = self.board.shapes.iter().filter(|s| s.layers.contains(Layer::EDGE));
        let half = lines.map(|s| s.width / 2).max().unwrap_or(0);
        let drawn = self.drawn_edge();
        if drawn.is_empty() {
            return drawn;
        }
        // Drawings are a hair larger than what they show.
        let round = |p: Pt| ecad_geom::pt(nearest(p.x as f64, 1e3), nearest(p.y as f64, 1e3));
        let inner = drawn.grown(-half);
        Rect::of([round(inner.min), round(inner.max)])
    }

    fn drawn_edge(&self) -> Rect {
        self.scene.sheet(Surface::Layer(Layer::EDGE)).map_or(Rect::EMPTY, |s| {
            let corners = s.vertices.iter().map(|v| ecad_geom::pt(v.at[0], v.at[1]));
            s.bars.iter().fold(Rect::of(corners), |r, b| r.union(b.bounds()))
        })
    }

    /// The board's edge, or everything if it has none. For schematics the page.
    pub fn outline(&self) -> Rect {
        let edge = self.drawn_edge();
        match (edge.is_empty(), self.scene.bounds.is_empty()) {
            (false, _) => edge,
            (_, false) => self.scene.bounds,
            // Nothing is there yet: a place in the middle of an A4 page.
            _ => Rect::of([
                ecad_geom::pt(98_500_000, 65_000_000),
                ecad_geom::pt(198_500_000, 145_000_000),
            ]),
        }
    }

    /// What one sees first. On an empty page that is its middle, close enough to work on.
    pub fn first_view(&self) -> Rect {
        let all = self.outline();
        if !self.is_schematic() || !self.parts.is_empty() {
            return all;
        }
        let middle = crate::change::middle(all);
        let half = ecad_geom::pt(42_000_000, 29_000_000);
        Rect::of([middle - half, middle + half])
    }

    /// What a new wire on this page could run into.
    pub(crate) fn others(&self) -> Option<Others> {
        let pages = self.pages.as_ref()?;
        let page = pages.page();
        let lines = page.lines.iter().map(|l| [l.from, l.to]).collect();
        let places = crate::spots::ends(pages).iter().map(|s| s.at).collect();
        let symbols = page.symbols.iter().map(|s| s.node).chain(page.sheets.iter().map(|s| s.node));
        let bodies = symbols.filter_map(|n| {
            let b = self.body(pages.part_of(Source::Node(n))?);
            // The pins end on the edge.
            let rim = ecad_geom::pt(400_000, 400_000);
            Some(Rect { min: b.min + rim, max: b.max - rim })
        });
        Some(Others::new(lines, places, bodies.collect()))
    }

    /// Box around a part without its texts.
    pub fn body(&self, part: u32) -> Rect {
        self.bodies[part as usize]
    }

    pub fn item(&self, i: u32) -> &Item {
        &self.scene.items[i as usize]
    }

    /// What belongs to a part, as places among all items.
    pub fn part_items(&self, part: u32) -> Range<u32> {
        self.parts[part as usize].clone()
    }

    /// The part that an item belongs to.
    pub fn part_of(&self, item: u32) -> Option<u32> {
        let source = self.item(item).source;
        self.pages.as_ref().map_or_else(|| footprint_of(source), |p| p.part_of(source))
    }

    /// What a click on this item selects. Drawings and texts stand for their footprint.
    fn target(&self, item: u32) -> Target {
        let source = self.item(item).source;
        if let Some(pages) = &self.pages {
            return pages.target(source, item);
        }
        match source {
            Source::Pad { .. } | Source::FootprintZone { .. } => Target::Item(item),
            s => footprint_of(s).map_or(Target::Item(item), Target::Part),
        }
    }

    pub fn net_of(&self, t: Target) -> NetId {
        match t {
            Target::Net(n) => n,
            Target::Item(i) => self.item(i).net,
            // A label or a power symbol stands for its net.
            Target::Part(p) if self.is_schematic() => {
                let items = self.parts[p as usize].clone();
                items.map(|i| self.item(i)).next().map_or(NetId::NONE, |i| i.net)
            }
            Target::Part(_) => NetId::NONE,
        }
    }

    pub fn net_name(&self, n: NetId) -> &str {
        self.net_names.get(n.0 as usize).map_or("", String::as_str)
    }

    /// The net with this name, as it is read.
    pub(crate) fn net_named(&self, name: &str) -> Option<NetId> {
        let i = self.net_names.iter().position(|n| n == name).filter(|&i| i > 0)?;
        Some(NetId(i as u32))
    }

    pub fn net_items(&self, n: NetId) -> &[u32] {
        self.nets.get(n.0 as usize).map_or(&[], Vec::as_slice)
    }

    pub fn pad_item(&self, footprint: u32, pad: u32) -> Option<u32> {
        let wanted = Source::Pad { footprint, pad };
        self.parts[footprint as usize].clone().find(|&i| self.item(i).source == wanted)
    }

    /// The items of some targets, in order and each once.
    pub fn items_of(&self, targets: &[Target]) -> Vec<u32> {
        let mut out = Vec::new();
        for t in targets {
            match *t {
                Target::Item(i) => out.push(i),
                Target::Part(f) => out.extend(self.parts[f as usize].clone()),
                Target::Net(n) => out.extend(self.net_items(n)),
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    pub fn bounds_of(&self, targets: &[Target]) -> Rect {
        let boxes = &self.index.boxes;
        self.items_of(targets).iter().fold(Rect::EMPTY, |r, &i| r.union(boxes[i as usize]))
    }

    /// Where an item has shapes.
    pub fn surfaces_of(&self, item: u32) -> Vec<Surface> {
        let has = |s: &&Sheet| {
            let bar = s.bars.partition_point(|b| b.item < item);
            let vertex = s.vertices.partition_point(|v| v.item < item);
            s.bars.get(bar).is_some_and(|b| b.item == item)
                || s.vertices.get(vertex).is_some_and(|v| v.item == item)
        };
        self.scene.sheets.iter().filter(has).map(|s| s.surface).collect()
    }

    /// Visible sheets from the bottom up with their colours.
    pub fn paints(&self, flipped: bool) -> Vec<Paint> {
        if let Some(pages) = &self.pages {
            return pages.paints(&self.scene);
        }
        let (near, far) = if flipped { (BACK, FRONT) } else { (FRONT, BACK) };
        let layer = |l: &Layer| Surface::Layer(*l);
        let mut order: Vec<Surface> = far.iter().rev().map(layer).collect();
        let copper = self.layers.iter().filter(|r| r.is_copper()).map(|r| r.surface);
        if flipped {
            order.extend(copper);
        } else {
            order.extend(copper.rev());
        }
        order.extend(near[1..].iter().map(layer));
        order.push(layer(&near[0]));
        for r in &self.layers {
            if !order.contains(&r.surface) && r.layer() != Some(Layer::EDGE) {
                order.push(r.surface);
            }
        }
        order.push(Surface::Layer(Layer::EDGE));
        if let Some(active) = self.active {
            order.retain(|s| *s != active);
            order.push(active);
        }
        // Holes go through all copper but leave the drawings above it alone.
        let is_copper = |s: &Surface| matches!(s, Surface::Layer(l) if l.is_copper());
        let above = order.iter().rposition(is_copper).map_or(order.len(), |i| i + 1);
        order.splice(above..above, [Surface::PlatedHoles, Surface::BareHoles]);
        order.retain(|s| self.is_visible(*s));
        let top = order.iter().rfind(|s| is_copper(s)).copied();
        order.into_iter().map(|s| self.paint(s, top)).collect()
    }

    fn paint(&self, surface: Surface, top: Option<Surface>) -> Paint {
        let row = self.layers.iter().find(|r| r.surface == surface);
        let mut color = theme::paint(surface);
        if self.active == Some(surface) {
            color[3] = color[3].max(0.95);
        } else if row.is_some_and(LayerRow::is_copper) && top != Some(surface) {
            // Copper further down steps back, so that the top layer can be read.
            color[3] *= if self.active.is_some() { 0.5 } else { 0.75 };
        }
        Paint { surface, color }
    }

    pub fn is_visible(&self, s: Surface) -> bool {
        match self.layers.iter().find(|r| r.surface == s) {
            Some(r) => r.visible,
            None => !matches!(s, Surface::Layer(_)),
        }
    }

    pub fn show(&mut self, preset: Preset) {
        let front = |l: Layer| l == Layer::F_CU || l == Layer::F_SILK;
        let back = |l: Layer| l == Layer::B_CU || l == Layer::B_SILK;
        for r in &mut self.layers {
            let Some(l) = r.layer() else { continue };
            r.visible = l == Layer::EDGE
                || match preset {
                    Preset::Front => front(l),
                    Preset::Back => back(l),
                    Preset::Copper => l.is_copper(),
                    Preset::Default => l.is_copper() || front(l) || back(l),
                };
        }
        if self.active.is_some_and(|s| !self.is_visible(s)) {
            self.active = None;
        }
    }

    /// Shows only this layer and the board's edge.
    pub fn solo(&mut self, surface: Surface) {
        for r in &mut self.layers {
            r.visible = r.surface == surface || r.layer() == Some(Layer::EDGE);
        }
        self.active = Some(surface);
    }

    /// Brings a layer to the top, or puts it back if it is there already.
    pub fn activate(&mut self, surface: Surface) {
        if self.active == Some(surface) {
            self.active = None;
            return;
        }
        if let Some(r) = self.layers.iter_mut().find(|r| r.surface == surface) {
            r.visible = true;
            self.active = Some(surface);
        }
    }

    pub fn toggle(&mut self, surface: Surface) {
        if let Some(r) = self.layers.iter_mut().find(|r| r.surface == surface) {
            r.visible = !r.visible;
            if !r.visible && self.active == Some(surface) {
                self.active = None;
            }
        }
    }

    /// Everything selectable at a point, the likeliest first.
    pub fn pick(&self, at: Pt, reach: f64, flipped: bool) -> Vec<Target> {
        let paints = self.paints(flipped);
        if let Some(pages) = &self.pages {
            return self.pick_on(pages, &paints, at, reach);
        }
        // What decides: a real hit, then the kind, then the layer, then the size.
        let mut found: Vec<((bool, u8, usize, i128), Target)> = Vec::new();
        let hidden = if flipped { FRONT } else { BACK }.map(Surface::Layer);
        for (depth, p) in paints.iter().rev().enumerate() {
            self.index.near(&self.scene, p.surface, at, reach, |Hit { item, distance }| {
                let kind = match self.item(item).source {
                    s if is_zone(s) => 4,
                    // Seen through the board, so what is on this side comes first.
                    _ if hidden.contains(&p.surface) => 3,
                    Source::Pad { .. } => 0,
                    s if footprint_of(s).is_some() => 1,
                    _ => 0,
                };
                let size = area(self.index.boxes[item as usize]);
                found.push(((distance > 0.0, kind, depth, size), self.target(item)));
            });
        }
        let sides = [Layer::F_CU, Layer::B_CU].map(|l| self.is_visible(Surface::Layer(l)));
        for (f, footprint) in self.board.footprints.iter().enumerate() {
            let shown = if footprint.side == Layer::B_CU { sides[1] } else { sides[0] };
            let body = self.bodies[f];
            if shown && body.contains(at) {
                found.push(((false, 2, 0, area(body)), Target::Part(f as u32)));
            }
        }
        // Between the letters of a text.
        for (i, r) in (0u32..).zip(&self.index.boxes).filter(|(_, r)| r.contains(at)) {
            let Source::Text(t) = self.item(i).source else { continue };
            let on = Surface::Layer(self.board.texts[t as usize].layer);
            if self.is_visible(on) && !hidden.contains(&on) {
                found.push(((false, 2, 0, area(*r)), self.target(i)));
            }
        }
        in_order(found)
    }

    /// The same on a schematic, where lines are so thin that being near one is enough.
    fn pick_on(&self, pages: &Pages, paints: &[Paint], at: Pt, reach: f64) -> Vec<Target> {
        // What decides: how near, with areas last, then what is drawn above, then the size.
        let mut found: Vec<((u8, usize, i128), Target)> = Vec::new();
        let size = |i: u32| area(self.index.boxes[i as usize]);
        // A field on the body of its part comes after the part, which is what people mean.
        let on_body = |i: u32| {
            pages.is_field(self.item(i).source)
                && self.part_of(i).is_some_and(|p| self.bodies[p as usize].contains(at))
        };
        for (depth, p) in paints.iter().rev().enumerate() {
            self.index.near(&self.scene, p.surface, at, reach, |Hit { item, distance }| {
                let near = match is_fill(p.surface) {
                    true => 9,
                    false if on_body(item) => 10,
                    false => (distance / reach * 4.0) as u8,
                };
                found.push(((near, depth, size(item)), self.target(item)));
            });
        }
        for (i, r) in (0u32..).zip(&self.index.boxes) {
            if r.contains(at) && pages.is_text(self.item(i).source) {
                found.push(((if on_body(i) { 10 } else { 1 }, 0, area(*r)), self.target(i)));
            }
        }
        for (part, body) in (0u32..).zip(&self.bodies) {
            if body.contains(at) {
                found.push(((8, 0, area(*body)), Target::Part(part)));
            }
        }
        found.retain(|f| self.is_selectable(f.1));
        in_order(found)
    }

    /// The frame around a page belongs to no one.
    fn is_selectable(&self, t: Target) -> bool {
        !matches!(t, Target::Item(i) if matches!(self.item(i).source, Source::Frame(_)))
    }

    /// What a selection box takes: all it touches, or only what is wholly inside.
    pub fn pick_box(&self, area: Rect, touching: bool, flipped: bool) -> Vec<Target> {
        let mut items = HashSet::new();
        for p in self.paints(flipped) {
            self.index.touching(&self.scene, p.surface, area, |i| {
                items.insert(i);
            });
        }
        let inside = |r: Rect| area.contains(r.min) && area.contains(r.max);
        let mut out: Vec<Target> = items
            .into_iter()
            .map(|i| self.part_of(i).map_or(Target::Item(i), Target::Part))
            .filter(|t| self.is_selectable(*t))
            .collect::<HashSet<_>>()
            .into_iter()
            .filter(|t| match *t {
                // Almost any box touches a zone, so those must be wholly inside.
                Target::Item(i) if is_zone(self.item(i).source) => {
                    inside(self.index.boxes[i as usize])
                }
                _ if touching => true,
                Target::Part(f) => inside(self.bodies[f as usize]),
                Target::Item(i) => inside(self.index.boxes[i as usize]),
                Target::Net(_) => false,
            })
            .collect();
        out.sort_unstable_by_key(|t| match *t {
            Target::Part(f) => (0, f),
            Target::Item(i) => (1, i),
            Target::Net(n) => (2, n.0),
        });
        out
    }

    /// Only the shapes of some targets, to be drawn over the board.
    pub fn extract(&self, targets: &[Target]) -> Scene {
        only(&self.scene, &self.items_of(targets))
    }

    /// Whether there is such a thing here.
    pub fn has(&self, t: Target) -> bool {
        let has = |i: u32, count: usize| (i as usize) < count;
        match t {
            Target::Part(p) => match &self.pages {
                Some(pages) => {
                    let page = pages.page();
                    has(p, page.sheets.len() + page.symbols.len() + page.labels.len() + page.directives.len())
                }
                None => has(p, self.board.footprints.len()),
            },
            Target::Item(i) => has(i, self.scene.items.len()),
            Target::Net(n) => has(n.0, self.net_names.len()),
        }
    }

    /// What lights up under the pointer. A zone would light up half the board, so it does not,
    /// and what is selected is lit already.
    pub fn lit(&self) -> Option<Target> {
        self.hover.filter(|t| match *t {
            _ if self.selection.contains(t) => false,
            Target::Item(i) => {
                let part = self.part_of(i).map(Target::Part);
                let is_zone = is_zone(self.item(i).source);
                !is_zone && !part.is_some_and(|p| self.selection.contains(&p))
            }
            _ => true,
        })
    }

    /// Whether the selection has a zone that would hide what is above it.
    pub fn has_zone(&self) -> bool {
        self.selection.iter().any(|t| match *t {
            Target::Item(i) => is_zone(self.item(i).source),
            _ => false,
        })
    }

    /// Length of all tracks of a net, in nanometres.
    pub fn net_length(&self, n: NetId) -> f64 {
        let tracks = self.board.tracks.iter().filter(|t| t.net == n);
        tracks.map(track_length).sum()
    }
}

fn area(r: Rect) -> i128 {
    let (w, h) = r.size();
    w as i128 * h as i128
}

/// What was found, the best first and each thing once.
fn in_order<K: Ord>(mut found: Vec<(K, Target)>) -> Vec<Target> {
    found.sort_by(|a, b| a.0.cmp(&b.0));
    let mut seen = HashSet::new();
    found.into_iter().map(|f| f.1).filter(|t| seen.insert(*t)).collect()
}

pub fn track_length(t: &ecad_board::Track) -> f64 {
    match t.arc().and_then(|a| a.circle()) {
        Some(c) => c.radius * c.sweep.abs(),
        None => t.start.distance(t.end),
    }
}

fn nameable(board: &Board) -> (Vec<Nameable>, Vec<Nameable>) {
    let mut pads = Vec::new();
    for (f, fp) in board.footprints.iter().enumerate() {
        for (i, p) in fp.pads.iter().enumerate() {
            if p.kind == PadKind::Mechanical || p.number.is_empty() {
                continue;
            }
            let sizes = [Layer::F_CU, Layer::B_CU].map(|l| p.stack.on(l).size);
            let side = |s: Pt| s.x.min(s.y);
            pads.push(Nameable {
                width: side(sizes[0]).max(side(sizes[1])),
                bounds: Rect::of([p.position]),
                index: (f as u32, i as u32),
            });
        }
    }
    let mut tracks: Vec<Nameable> = (0u32..)
        .zip(&board.tracks)
        .filter(|(_, t)| t.mid.is_none() && t.net != NetId::NONE)
        .map(|(i, t)| Nameable {
            width: t.width,
            bounds: Rect::of([t.start, t.end]),
            index: (i, i),
        })
        .collect();
    pads.sort_by_key(|n| std::cmp::Reverse(n.width));
    tracks.sort_by_key(|n| std::cmp::Reverse(n.width));
    (pads, tracks)
}

pub fn is_zone(s: Source) -> bool {
    matches!(s, Source::Zone(_) | Source::FootprintZone { .. })
}

pub fn footprint_of(s: Source) -> Option<u32> {
    match s {
        Source::Pad { footprint, .. }
        | Source::FootprintShape { footprint, .. }
        | Source::FootprintText { footprint, .. }
        | Source::FootprintZone { footprint, .. }
        | Source::FootprintTextBox { footprint, .. }
        | Source::FootprintTable { footprint, .. }
        | Source::FootprintDimension { footprint, .. }
        | Source::FootprintBarcode { footprint, .. } => Some(footprint),
        Source::Track(_)
        | Source::Via(_)
        | Source::Zone(_)
        | Source::Shape(_)
        | Source::Text(_)
        | Source::TextBox(_)
        | Source::Table(_)
        | Source::Dimension(_)
        | Source::Target(_)
        | Source::Barcode(_)
        | Source::Node(_)
        | Source::Pin { .. }
        | Source::Frame(_) => None,
    }
}

/// The shapes of some items, which are in order.
pub(crate) fn only(scene: &Scene, items: &[u32]) -> Scene {
    let sheets = scene.sheets.par_iter().map(|s| extract(s, items)).collect();
    Scene {
        sheets,
        tiles: Vec::new(),
        items: Vec::new(),
        bounds: Rect::EMPTY,
        bad_outlines: Vec::new(),
    }
}

/// Shapes lie in a sheet in the order of their items, so each item is one piece of it.
fn extract(s: &Sheet, items: &[u32]) -> Sheet {
    let mut out =
        Sheet { surface: s.surface, bars: Vec::new(), vertices: Vec::new(), indices: Vec::new() };
    for &item in items {
        out.bars.extend(&s.bars[s.bars_of(item)]);
        let from = s.vertices.partition_point(|v| v.item < item);
        let base = out.vertices.len();
        out.vertices.extend(s.vertices[from..].iter().take_while(|v| v.item == item));
        let triangles = s.triangles_of(item);
        let corners = &s.indices[triangles.start * 3..triangles.end * 3];
        out.indices.extend(corners.iter().map(|&i| (i as usize - from + base) as u32));
    }
    out
}

fn rows(board: &Board, scene: &Scene, all: bool) -> Vec<LayerRow> {
    let used = |s: &Sheet| !s.bars.is_empty() || !s.indices.is_empty();
    let start = look::layers(scene, false);
    let mut rows: Vec<LayerRow> = scene
        .sheets
        .iter()
        .filter_map(|s| match s.surface {
            Surface::Layer(l) if used(s) || l.is_copper() => {
                let def = board.layers.iter().find(|d| d.layer == l);
                Some(LayerRow {
                    surface: s.surface,
                    name: def.and_then(|d| d.user_name.clone()).unwrap_or_else(|| l.name()),
                    visible: start.iter().any(|p| p.surface == s.surface),
                })
            }
            _ => None,
        })
        .collect();
    if all {
        for def in &board.layers {
            let surface = Surface::Layer(def.layer);
            if !rows.iter().any(|r| r.surface == surface) {
                let name = def.user_name.clone().unwrap_or_else(|| def.layer.name());
                rows.push(LayerRow { surface, name, visible: true });
            }
        }
    }
    let place = |l: Layer| {
        let side = |set: &[Layer]| set.iter().position(|x| *x == l).map(|i| i as u32);
        match (l.copper_depth(), side(&FRONT), side(&BACK)) {
            (Some(d), ..) => d,
            _ if l == Layer::EDGE => 99,
            (_, Some(i), _) => 100 + 2 * i,
            (_, _, Some(i)) => 101 + 2 * i,
            _ => 200 + l.index() as u32,
        }
    };
    rows.sort_by_key(|r| r.layer().map(place));
    rows
}
