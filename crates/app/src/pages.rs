//! A schematic: its sheets, and what the window needs to know about the one that is shown.

use crate::document::{Goal, Target};
use ecad_board::NetId;
use ecad_geom::Color;
use ecad_render::{Paint, look};
use ecad_scene::{Ink, Scene, Source, Surface};
use ecad_schematic::{
    Classes, Design, DrawingKind, EditAll, EditError, Field, Item, Nets, Page, Part, Power, Symbol,
    unescape,
};
use ecad_sexpr::NodeId;
use std::collections::HashMap;
use std::sync::Arc;

/// The ends of pins lie on this grid.
pub const PAGE_GRID: f64 = 1.27e6;

/// What a node on a page is. The numbers are indices into the page's lists.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    Drawing(u32),
    Line(u32),
    BusEntry(u32),
    Junction(u32),
    NoConnect(u32),
    /// Something with fields of its own.
    Whole(Owner),
    Field(Owner, u32),
    SheetPin(u32, u32),
}

/// What a [`Target::Part`] is on a schematic.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Owner {
    Sheet(u32),
    Symbol(u32),
    Label(u32),
    Directive(u32),
}

#[derive(Clone)]
pub struct Pages {
    pub design: Design,
    /// The one that is shown, an index into `design.sheets`.
    pub sheet: usize,
    /// Net 1 is the first of these. 0 stands for none.
    pub nets: Arc<Nets>,
    classes: Arc<Classes>,
    whats: HashMap<NodeId, What>,
}

impl Pages {
    pub fn new(design: Design) -> Pages {
        let (nets, classes) = connect(&design);
        Pages { design, sheet: 0, nets, classes, whats: HashMap::new() }
    }

    /// Changes the design and works out the nets again.
    pub(crate) fn edit<R>(
        &mut self,
        label: &str,
        f: impl FnOnce(&mut EditAll) -> Result<R, EditError>,
    ) -> Result<R, EditError> {
        let path = self.path().to_owned();
        let result = self.design.edit_all(label, f)?;
        self.show_again(&path);
        (self.nets, self.classes) = connect(&self.design);
        Ok(result)
    }

    /// Shows the design as it is in a variant. Tells whether there is such a one.
    pub(crate) fn choose_variant(&mut self, name: &str) -> bool {
        let path = self.path().to_owned();
        if !self.design.choose_variant(name) {
            return false;
        }
        self.show_again(&path);
        (self.nets, self.classes) = connect(&self.design);
        true
    }

    /// Goes on with another state of the same design.
    pub(crate) fn replace(&mut self, design: Design) {
        let path = self.path().to_owned();
        self.design = design;
        self.show_again(&path);
        (self.nets, self.classes) = connect(&self.design);
    }

    /// Takes a change back or makes it again, and shows a sheet with one of its pages. Gives the
    /// pages and the name of the change.
    pub(crate) fn step(&mut self, back: bool) -> Option<(Vec<usize>, String)> {
        let path = self.path().to_owned();
        let (pages, label) = if back { self.design.undo() } else { self.design.redo() }?;
        self.show_again(&path);
        if !pages.contains(&self.design.sheets[self.sheet].page) {
            let on = self.design.sheets.iter().position(|s| pages.contains(&s.page));
            self.sheet = on.unwrap_or(self.sheet);
        }
        (self.nets, self.classes) = connect(&self.design);
        Some((pages, label))
    }

    /// Says which sheet is shown in a way that outlives changes.
    pub fn path(&self) -> &str {
        &self.design.sheets[self.sheet].path
    }

    /// Goes to the sheet with this path. A change can add sheets and take them away.
    pub(crate) fn show_again(&mut self, path: &str) {
        self.sheet = self.design.sheets.iter().position(|s| s.path == path).unwrap_or(0);
    }

    pub fn page(&self) -> &Page {
        self.design.page(self.sheet)
    }

    /// Draws the page as it is, even while the nets are those from before a change.
    pub(crate) fn draw(&mut self) -> Scene {
        self.whats = whats(self.page());
        ecad_scene::build_page(&self.design, &self.classes, self.sheet)
    }

    /// Draws the page, and says which net each item is on.
    pub(crate) fn build(&mut self) -> Scene {
        let mut scene = self.draw();
        let page = self.page();
        let mut nodes: HashMap<NodeId, NetId> = HashMap::new();
        let mut pins: HashMap<(u32, u32), NetId> = HashMap::new();
        for (net, all) in (1..).map(NetId).zip(&self.nets.all) {
            for (_, item) in all.items.iter().filter(|(sheet, _)| *sheet == self.sheet) {
                let node = match *item {
                    Item::Pin { part, pin } => {
                        let symbol = self.design.parts[part as usize].symbol;
                        let s = &page.symbols[symbol];
                        pins.insert((symbol as u32, pin), net);
                        // The whole of a power symbol stands for its net.
                        if page.lib(s).is_some_and(|l| l.power != Power::No) {
                            nodes.insert(s.node, net);
                            nodes.extend(s.fields.iter().map(|f| (f.node, net)));
                        }
                        continue;
                    }
                    Item::SheetPin { sheet, pin } => {
                        page.sheets[sheet as usize].pins[pin as usize].node
                    }
                    Item::Label(i) => page.labels[i as usize].node,
                    Item::Directive(i) => page.directives[i as usize].node,
                    Item::Line(i) => page.lines[i as usize].node,
                    Item::BusEntry(i) => page.bus_entries[i as usize].node,
                    Item::Junction(i) => page.junctions[i as usize].node,
                    Item::NoConnect(i) => page.no_connects[i as usize].node,
                };
                nodes.insert(node, net);
            }
        }
        for item in &mut scene.items {
            let net = match item.source {
                Source::Node(n) => nodes.get(&n),
                Source::Pin { symbol, pin } => pins.get(&(symbol, pin)),
                _ => None,
            };
            item.net = net.copied().unwrap_or(NetId::NONE);
        }
        scene
    }

    pub fn what(&self, n: NodeId) -> Option<What> {
        self.whats.get(&n).copied()
    }

    /// Everything with fields on the page: sheets, then symbols, labels and directives.
    pub(crate) fn part_count(&self) -> usize {
        let p = self.page();
        p.sheets.len() + p.symbols.len() + p.labels.len() + p.directives.len()
    }

    pub(crate) fn part_number(&self, o: Owner) -> u32 {
        let p = self.page();
        let sheets = p.sheets.len() as u32;
        let symbols = sheets + p.symbols.len() as u32;
        match o {
            Owner::Sheet(i) => i,
            Owner::Symbol(i) => sheets + i,
            Owner::Label(i) => symbols + i,
            Owner::Directive(i) => symbols + p.labels.len() as u32 + i,
        }
    }

    /// The opposite of [`Pages::part_number`].
    pub fn owner(&self, part: u32) -> Owner {
        let p = self.page();
        let mut i = part;
        for (count, owner) in [
            (p.sheets.len(), Owner::Sheet as fn(u32) -> Owner),
            (p.symbols.len(), Owner::Symbol),
            (p.labels.len(), Owner::Label),
        ] {
            if i < count as u32 {
                return owner(i);
            }
            i -= count as u32;
        }
        Owner::Directive(i)
    }

    /// The node that a change of this item is about. Pins are not in the page's file.
    pub(crate) fn node(&self, s: Source) -> NodeId {
        match s {
            Source::Node(n) => n,
            Source::Pin { symbol, .. } => self.page().symbols[symbol as usize].node,
            _ => self.page().doc.root(),
        }
    }

    pub(crate) fn part_of(&self, s: Source) -> Option<u32> {
        let owner = match s {
            Source::Pin { symbol, .. } => Owner::Symbol(symbol),
            Source::Node(n) => match self.what(n)? {
                What::Whole(o) | What::Field(o, _) => o,
                What::SheetPin(sheet, _) => Owner::Sheet(sheet),
                _ => return None,
            },
            _ => return None,
        };
        Some(self.part_number(owner))
    }

    /// Whether a click on this item takes only it, and not all of the part that it belongs to.
    pub(crate) fn stands_alone(&self, s: Source) -> bool {
        match s {
            Source::Node(n) => !matches!(self.what(n), Some(What::Whole(_))),
            _ => true,
        }
    }

    /// Whether an item is words, which a click between the letters should meet too.
    pub(crate) fn is_text(&self, s: Source) -> bool {
        let Source::Node(n) = s else { return false };
        match self.what(n) {
            Some(What::Field(..) | What::SheetPin(..) | What::Whole(Owner::Label(_))) => true,
            Some(What::Drawing(i)) => {
                matches!(self.page().drawings[i as usize].kind, DrawingKind::Note(_))
            }
            _ => false,
        }
    }

    pub(crate) fn is_field(&self, s: Source) -> bool {
        matches!(s, Source::Node(n) if matches!(self.what(n), Some(What::Field(..))))
    }

    /// The node of a part itself, and its fields.
    pub fn parts_of(&self, o: Owner) -> (NodeId, &[Field]) {
        let page = self.page();
        match o {
            Owner::Sheet(i) => {
                let s = &page.sheets[i as usize];
                (s.node, &s.fields)
            }
            Owner::Symbol(i) => {
                let s = self.symbol(i);
                (s.node, &s.fields)
            }
            Owner::Label(i) => {
                let l = &page.labels[i as usize];
                (l.node, &l.fields)
            }
            Owner::Directive(i) => {
                let d = &page.directives[i as usize];
                (d.node, &d.fields)
            }
        }
    }

    /// The part that a symbol on this page is.
    pub fn part(&self, symbol: u32) -> &Part {
        &self.design.parts[self.design.sheets[self.sheet].parts.start + symbol as usize]
    }

    /// A symbol on this page as it is in the variant that is shown.
    pub fn symbol(&self, symbol: u32) -> &Symbol {
        self.design.symbol(self.part(symbol))
    }

    /// The sheet behind a sheet symbol on this page.
    pub fn below(&self, o: Owner) -> Option<usize> {
        match o {
            Owner::Sheet(i) => self.design.below(self.sheet, i as usize),
            _ => None,
        }
    }

    /// The sheet that this one is on.
    pub fn above(&self) -> Option<usize> {
        self.design.sheets[self.sheet].parent.map(|p| p.0)
    }

    pub fn sheet_name(&self, sheet: usize) -> &str {
        &self.design.sheets[sheet].own_name
    }

    /// Where a pin of a part is, on whatever sheet.
    pub(crate) fn pin_goal(&self, part: &Part, pin: u32) -> Goal {
        Goal::There(part.sheet, Source::Pin { symbol: part.symbol as u32, pin })
    }

    pub(crate) fn part_goal(&self, part: &Part) -> Goal {
        Goal::There(part.sheet, Source::Node(self.design.symbol(part).node))
    }

    /// What a node on this page is selected as. `item` is its first item.
    pub(crate) fn target(&self, s: Source, item: u32) -> Target {
        match self.part_of(s) {
            Some(part) if !self.stands_alone(s) => Target::Part(part),
            _ => Target::Item(item),
        }
    }

    /// Everything on the page from the bottom up.
    pub(crate) fn paints(&self, scene: &Scene) -> Vec<Paint> {
        let mut paints = look::inks(scene);
        for p in &mut paints {
            p.color = match p.surface {
                Surface::Ink(_, Some(c)) => on_dark(c),
                Surface::Ink(i, None) => ink(i),
                _ => p.color,
            };
        }
        paints
    }

    pub(crate) fn net_names(&self) -> Vec<String> {
        let names = self.nets.all.iter().map(|n| unescape(&n.name));
        std::iter::once(String::new()).chain(names).collect()
    }
}

fn connect(design: &Design) -> (Arc<Nets>, Arc<Classes>) {
    let nets = Nets::new(design);
    let classes = Classes::new(design, &nets);
    (Arc::new(nets), Arc::new(classes))
}

fn whats(page: &Page) -> HashMap<NodeId, What> {
    let mut all = HashMap::new();
    let mut whole = |node: NodeId, fields: &[Field], o: Owner| {
        all.insert(node, What::Whole(o));
        all.extend((0..).zip(fields).map(|(i, f)| (f.node, What::Field(o, i))));
    };
    for (i, s) in (0..).zip(&page.sheets) {
        whole(s.node, &s.fields, Owner::Sheet(i));
    }
    for (i, s) in (0..).zip(&page.symbols) {
        whole(s.node, &s.fields, Owner::Symbol(i));
    }
    for (i, l) in (0..).zip(&page.labels) {
        whole(l.node, &l.fields, Owner::Label(i));
    }
    for (i, d) in (0..).zip(&page.directives) {
        whole(d.node, &d.fields, Owner::Directive(i));
    }
    for (i, s) in (0..).zip(&page.sheets) {
        all.extend((0..).zip(&s.pins).map(|(k, p)| (p.node, What::SheetPin(i, k))));
    }
    all.extend((0..).zip(&page.drawings).map(|(i, d)| (d.node, What::Drawing(i))));
    all.extend((0..).zip(&page.lines).map(|(i, l)| (l.node, What::Line(i))));
    all.extend((0..).zip(&page.bus_entries).map(|(i, e)| (e.node, What::BusEntry(i))));
    all.extend((0..).zip(&page.junctions).map(|(i, m)| (m.node, What::Junction(i))));
    all.extend((0..).zip(&page.no_connects).map(|(i, m)| (m.node, What::NoConnect(i))));
    all
}

/// Whether a surface is an area that lies below lines.
pub(crate) fn is_fill(s: Surface) -> bool {
    matches!(s, Surface::Ink(i, _) if i.is_fill())
}

pub(crate) fn ink(i: Ink) -> [f32; 4] {
    let (rgb, alpha) = match i {
        Ink::Picture => (0xFFFFFF, 1.0),
        Ink::Frame => (0x5E5C55, 1.0),
        Ink::SheetFill => (0xB8B2A3, 0.05),
        Ink::BodyFill => (0x222120, 1.0),
        Ink::NoteFill => (0xFFFFFF, 0.0),
        Ink::RuleArea => (0xE0635C, 1.0),
        Ink::Note => (0x93A7BD, 1.0),
        Ink::Sheet => (0xBDB6A6, 1.0),
        Ink::Body | Ink::Pin => (0xBDB6A6, 1.0),
        Ink::SheetName | Ink::Reference => (0xF1EFE8, 1.0),
        Ink::Value => (0xD9B36C, 1.0),
        Ink::PinName => (0xD5D1C6, 1.0),
        Ink::SheetFile => (0x85827A, 1.0),
        Ink::SheetPin | Ink::SheetLabel => (0x9FE0BE, 1.0),
        Ink::SheetField | Ink::Field => (0x85827A, 1.0),
        Ink::Bus => (0x5AA0F2, 1.0),
        Ink::Wire | Ink::Junction => (0x58C48A, 1.0),
        Ink::PinNumber => (0x9A978E, 1.0),
        Ink::LocalLabel => (0x9FE0BE, 1.0),
        Ink::GlobalLabel => (0xFF9A7D, 1.0),
        Ink::Flag => (0x9A978E, 1.0),
        Ink::NoConnect => (0xFF9A7D, 1.0),
        Ink::NotFitted => (0xDC4B50, 0.8),
    };
    let [_, r, g, b] = u32::to_be_bytes(rgb);
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, alpha]
}

/// A colour that somebody chose for white paper, made light enough to be read on dark.
fn on_dark(c: Color) -> [f32; 4] {
    let [r, g, b, a] = c.0.map(|v| v as f32 / 255.0);
    let light = 0.3 * r + 0.59 * g + 0.11 * b;
    let up = ((0.5 - light) / (1.0 - light)).max(0.0);
    [r + (1.0 - r) * up, g + (1.0 - g) * up, b + (1.0 - b) * up, a]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_ink_becomes_readable_and_light_ink_stays() {
        let light = |c: [f32; 4]| 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
        assert!((light(on_dark(Color([0, 0, 0, 255]))) - 0.5).abs() < 0.01);
        assert!((light(on_dark(Color([0, 0, 200, 255]))) - 0.5).abs() < 0.01);
        assert_eq!(on_dark(Color([255, 255, 0, 255])), [1.0, 1.0, 0.0, 1.0]);
    }
}
