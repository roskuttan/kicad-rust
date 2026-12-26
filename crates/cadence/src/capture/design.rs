//! A whole design or library as OrCAD Capture keeps it.

use super::bytes::{Age, Bytes, Props};
use super::records::{Block, Entry, Graphic, Part, Wire, block, entry, graphic, part, wire};
use super::symbol::Parts;
use super::variants::{self, Variant};
use ecad_import::Compound;
use ecad_import::letters::latin;
use ecad_schematic::natural_order;
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct Font {
    /// Height in the units of the screen, negative without the space above the letters.
    pub height: i32,
    pub width: i32,
    /// Tenths of a degree.
    pub angle: i32,
    pub bold: bool,
    pub italic: bool,
    pub face: String,
}

/// Size and frame of a page.
#[derive(Clone, Debug, Default)]
pub struct Paper {
    /// In mil, or in µm if `metric`.
    pub width: u32,
    pub height: u32,
    pub pin_to_pin: u32,
    pub metric: bool,
    /// Zones along the edges, first those side by side.
    pub zones: (u16, u16),
    pub border: bool,
    pub zones_shown: bool,
    pub title_shown: bool,
    /// Seconds since 1970, or 0.
    pub created: u32,
    pub modified: u32,
}

/// What belongs to all of a file.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    pub version: (u16, u16),
    pub design: bool,
    pub created: u32,
    pub modified: u32,
    pub fonts: Vec<Font>,
    /// Numbers in the list of fonts for what has no font of its own.
    pub usual_fonts: Vec<u16>,
    pub strings: Vec<String>,
    /// The folder that is the top of the design.
    pub top: String,
}

#[derive(Clone, Debug, Default)]
pub struct Page {
    pub name: String,
    pub size: String,
    pub props: Props,
    pub paper: Paper,
    pub titles: Vec<Graphic>,
    /// Which nets a bus is made of.
    pub bundles: Vec<(u32, String, Vec<u32>)>,
    /// The names of nets. One can have several.
    pub nets: Vec<(u32, String)>,
    pub wires: Vec<Wire>,
    pub parts: Vec<Part>,
    pub blocks: Vec<Block>,
    pub ports: Vec<Graphic>,
    pub powers: Vec<Graphic>,
    pub links: Vec<Graphic>,
    pub markers: Vec<Graphic>,
    pub entries: Vec<Entry>,
    pub graphics: Vec<Graphic>,
}

/// Pages that belong together. Blocks stand for folders.
#[derive(Clone, Debug, Default)]
pub struct Folder {
    pub name: String,
    pub pages: Vec<Page>,
}

impl Page {
    /// The number of the page in the whole design, if it was numbered.
    pub fn number(&self) -> Option<u32> {
        let props = self.titles.iter().flat_map(|t| &t.props);
        let numbers =
            props.filter(|p| p.0 == "Page Number").filter_map(|p| p.1.trim().parse().ok());
        numbers.into_iter().find(|n| *n > 0)
    }
}

impl Folder {
    /// Capture shows the pages by their names. Their numbers count more if all have one.
    fn sort(&mut self) {
        let small = |p: &Page| p.name.to_lowercase();
        self.pages.sort_by(|a, b| natural_order(&small(a), &small(b)));
        if self.pages.iter().all(|p| p.number().is_some()) {
            self.pages.sort_by_key(Page::number);
        }
    }
}

/// One use of a folder: what its parts and nets are called there.
#[derive(Clone, Debug, Default)]
pub struct Scope {
    /// By the number of the part on its page.
    pub parts: HashMap<u32, Use>,
    pub nets: HashMap<u32, String>,
    /// Number of the block, name of its folder, and what is in it.
    pub blocks: Vec<(u32, String, Scope)>,
}

#[derive(Clone, Debug, Default)]
pub struct Use {
    pub id: u32,
    pub reference: String,
    pub unit: String,
    pub props: Props,
}

#[derive(Clone, Debug, Default)]
pub struct Design {
    pub settings: Settings,
    pub parts: Parts,
    pub folders: Vec<Folder>,
    /// Which of the folders is the top one.
    pub top: usize,
    pub scope: Scope,
    pub variants: Vec<Variant>,
    /// What could not be read, by the name of the stream, and how much of it.
    pub gaps: Vec<(String, usize)>,
}

fn paper(b: &mut Bytes) -> Option<Paper> {
    let mut out = Paper { created: b.u32()?, modified: b.u32()?, ..Paper::default() };
    b.skip(16)?;
    (out.width, out.height, out.pin_to_pin) = (b.u32()?, b.u32()?, b.u32()?);
    b.skip(2)?;
    out.zones = (b.u16()?, b.u16()?);
    // How wide the zones are, and which of them have letters.
    b.skip(2 + 8 + 48 + 24)?;
    let mut flags = [false; 8];
    for flag in &mut flags {
        *flag = b.u32()? != 0;
    }
    out.metric = flags[0];
    out.border = flags[1] || flags[2];
    out.zones_shown = flags[3] || flags[4];
    out.title_shown = flags[5] || flags[6];
    Some(out)
}

fn font(b: &mut Bytes) -> Option<Font> {
    let (height, width, angle) = (b.i32()?, b.i32()?, b.i32()?);
    b.skip(4)?;
    let bold = b.i32()? >= 600;
    let italic = b.u8()? != 0;
    b.skip(7)?;
    let face = b.bytes(32)?.split(|c| *c == 0).next().map(latin).unwrap_or_default();
    Some(Font { height, width, angle, bold, italic, face })
}

impl Settings {
    /// What the stream `Library` says.
    pub fn read(data: &[u8]) -> Option<Settings> {
        let mut b = Bytes::new(data, &[], Age::New);
        let design = data.starts_with(b"OrCAD Windows Design");
        b.seek(32)?;
        let version = (b.u16()?, b.u16()?);
        let mut out = Settings { version, design, ..Settings::default() };
        b.skip(12)?;
        for _ in 1..b.u16()? {
            out.fonts.push(font(&mut b)?);
        }
        let count = if version.0 >= 2 { b.u16()? } else { 17 };
        out.usual_fonts = (0..count).map(|_| b.u16()).collect::<Option<_>>()?;
        b.skip(8)?;
        for _ in 0..8 {
            b.text()?;
        }
        let paper = paper(&mut b)?;
        (out.created, out.modified) = (paper.created, paper.modified);
        let count = if version.0 < 3 { b.u16()? as usize } else { b.u32()? as usize };
        for _ in 0..count {
            out.strings.push(b.text()?);
        }
        if design {
            // The name of the top folder is not needed to read the rest.
            let _ = out.read_top(&mut b);
        }
        Some(out)
    }

    fn read_top(&mut self, b: &mut Bytes) -> Option<()> {
        for _ in 0..b.count()? {
            b.text()?;
            b.text()?;
        }
        b.skip(8)?;
        self.top = b.text()?;
        Some(())
    }

    fn age(&self) -> Age {
        match self.version.0 {
            0 | 1 => Age::First,
            2 => Age::Old,
            _ => Age::New,
        }
    }
}

impl Page {
    pub fn read(b: &mut Bytes) -> Option<Page> {
        let frame = b.frame()?;
        if frame.kind != 10 {
            return None;
        }
        let mut out = Page { name: b.text()?, size: b.text()?, ..Page::default() };
        out.props = frame.props;
        out.paper = paper(b)?;
        out.titles = b.list(graphic)?;
        if b.old() {
            for _ in 0..b.count()? {
                b.skip(4)?;
                b.text()?;
            }
            for _ in 0..b.count()? {
                let (id, name) = (b.u32()?, b.text()?);
                let count = b.count()?;
                let nets = (0..count).map(|_| b.u32()).collect::<Option<_>>()?;
                out.bundles.push((id, name, nets));
            }
        } else {
            for with_nets in [false, true] {
                for _ in 0..b.count()? {
                    b.skip(9)?;
                    let (id, name) = (b.u32()?, b.text()?);
                    b.skip(16)?;
                    let count = if with_nets { b.count()? } else { 0 };
                    let nets = (0..count).map(|_| b.u32()).collect::<Option<_>>()?;
                    out.bundles.push((id, name, nets));
                }
            }
        }
        for _ in 0..b.count()? {
            let name = b.text()?;
            out.nets.push((b.u32()?, name));
        }
        out.wires = b.list(wire)?;
        for _ in 0..b.count()? {
            b.record(|b, f| {
                if f.kind == 12 {
                    out.blocks.push(block(b, f)?);
                } else {
                    out.parts.push(part(b, f)?);
                }
                Some(())
            })?;
        }
        out.ports = b.list(graphic)?;
        for list in [&mut out.powers, &mut out.links] {
            for _ in 0..b.count()? {
                list.extend(b.record(graphic)?);
                b.skip(5)?;
            }
        }
        out.markers = b.list(graphic)?;
        out.entries = b.list(entry)?;
        out.graphics = b.list(graphic)?;
        Some(out)
    }
}

/// Frame of a record in the tree of uses, which always has one length.
fn of_use(b: &mut Bytes, kinds: &[u8]) -> Option<Props> {
    let frame = b.frame_of(1)?;
    kinds.contains(&frame.kind).then_some(frame.props)
}

/// Whether a pin of a use is given by its name instead of its number.
fn pin_is_named(b: &Bytes) -> bool {
    let begins = |at: usize| {
        matches!(b.peek(at), Some(0x43..=0x45)) && (5..9).all(|i| b.peek(at + i) == Some(0))
    };
    if begins(2) || begins(4) {
        return false;
    }
    let (Some(low), Some(high)) = (b.peek(0), b.peek(1)) else { return false };
    let len = usize::from(low) + 256 * usize::from(high);
    len > 0
        && b.peek(2 + len) == Some(0)
        && (0..len).all(|i| b.peek(2 + i).is_some_and(|c| c >= 0x20 && c != 0x7f))
}

impl Scope {
    fn read_use(&mut self, b: &mut Bytes, depth: usize) -> Option<()> {
        let props = of_use(b, &[0x42])?;
        let (id, owner) = (b.u32()?, b.u32()?);
        if !b.old() {
            b.byte_is(0x42)?;
            b.skip(8)?;
        }
        let (folder, reference, unit) = (b.text()?, b.text()?, b.shared()?);
        for _ in 0..b.count()? {
            of_use(b, &[0x44, 0x45])?;
            b.skip(4)?;
            if pin_is_named(b) {
                b.text()?;
            } else {
                b.skip(2)?;
            }
        }
        let inner = Scope::read(b, depth + 1)?;
        if folder.is_empty() {
            self.parts.insert(owner, Use { id, reference, unit, props });
        } else {
            self.blocks.push((owner, folder, inner));
        }
        Some(())
    }

    fn read(b: &mut Bytes, depth: usize) -> Option<Scope> {
        if depth > 32 {
            return None;
        }
        let mut out = Scope::default();
        for _ in 0..b.count()? {
            of_use(b, &[0x43])?;
            let id = b.u32()?;
            out.nets.insert(id, b.text()?);
        }
        for _ in 0..b.count()? {
            of_use(b, &[0x52])?;
            b.skip(8)?;
        }
        if !b.old() {
            for _ in 0..b.u32()? {
                of_use(b, &[0x5b])?;
                b.skip(8)?;
            }
            b.mark_if_there()?;
        }
        for _ in 0..b.count()? {
            out.read_use(b, depth)?;
        }
        Some(out)
    }

    fn read_tree(b: &mut Bytes) -> Option<Scope> {
        if !b.old() {
            b.byte_is(0x42)?;
            b.skip(8)?;
        }
        b.text()?;
        b.skip(if b.old() { 5 } else { 7 })?;
        for _ in 0..b.count()? {
            of_use(b, &[0x44])?;
            b.skip(4)?;
            b.text()?;
        }
        let out = Scope::read(b, 0)?;
        (b.left() == 0).then_some(out)
    }
}

/// Names of streams cannot have all letters that names of pages can.
fn called(stream: &str) -> String {
    stream.replace('\u{2}', "/").replace('\u{3}', ":")
}

fn folder_order(b: &mut Bytes) -> Option<Vec<String>> {
    b.skip(4)?;
    let mut names = Vec::new();
    for _ in 0..b.count()? {
        names.push(b.text()?);
        b.skip(22)?;
    }
    Some(names)
}

/// Puts what a list names first, in its order. The others follow.
fn sort_like(names: &mut [&str], order: &[String]) {
    let place = |n: &str| order.iter().position(|o| *o == called(n)).unwrap_or(order.len());
    names.sort_by_key(|n| place(n));
}

impl Design {
    /// Whether a file is one of Capture's: a design or a library.
    pub fn is_one(file: &Compound) -> bool {
        file.stream("Library").is_some_and(|s| s.starts_with(b"OrCAD Windows"))
    }

    /// Reads a design or a library, which has no folders.
    pub fn read(file: &Compound) -> Option<Design> {
        let mut out =
            Design { settings: Settings::read(file.stream("Library")?)?, ..Design::default() };
        let strings = std::mem::take(&mut out.settings.strings);
        let age = out.settings.age();
        let open = |path: &str| file.stream(path).map(|data| Bytes::new(data, &strings, age));

        if let Some(mut b) = open("Cache") {
            let done = out.parts.read_cache(&mut b).is_some();
            out.note("Cache", &b, done);
        }
        for kind in ["Symbols", "Packages"] {
            for name in file.list(kind).into_iter().filter(|n| !n.starts_with('$')) {
                let path = format!("{kind}/{name}");
                let Some(mut b) = open(&path) else { continue };
                // New files can hold parts in the old form.
                let framed = b.peek(2) == Some(6) && (7..11).all(|i| b.peek(i) == Some(0));
                if kind == "Packages" && age == Age::New && !framed {
                    b.age = Age::Old;
                }
                let mut parts = Parts::default();
                let done = match kind {
                    "Symbols" => parts.read_symbol(&mut b),
                    _ => parts.read_package(&mut b),
                };
                out.parts.symbols.append(&mut parts.symbols);
                out.parts.packages.append(&mut parts.packages);
                out.note(&path, &b, done.is_some());
            }
        }

        let mut folders = file.list("Views");
        let order = open("Views Directory").and_then(|mut b| folder_order(&mut b));
        sort_like(&mut folders, &order.unwrap_or_default());
        for name in &folders {
            let path = format!("Views/{name}");
            let mut folder = Folder { name: called(name), pages: Vec::new() };
            for page in file.list(&format!("{path}/Pages")) {
                let path = format!("{path}/Pages/{page}");
                let Some(mut b) = open(&path) else { continue };
                let page = Page::read(&mut b);
                out.note(&path, &b, page.is_some());
                folder.pages.extend(page);
            }
            folder.sort();
            out.folders.push(folder);
        }
        let is_top = |f: &Folder| f.name.eq_ignore_ascii_case(&out.settings.top);
        out.top = out.folders.iter().position(is_top).unwrap_or(0);
        if let Some(name) = folders.get(out.top) {
            let path = format!("Views/{name}/Hierarchy/Hierarchy");
            // Streams without the usual beginning only say what the pages say too.
            if let Some(mut b) = open(&path).filter(|b| b.old() || b.peek(0) == Some(0x42)) {
                let scope = Scope::read_tree(&mut b);
                out.note(&path, &b, scope.is_some());
                out.scope = scope.unwrap_or_default();
            }
        }
        let (variants, lost) = variants::read(file, &out.scope);
        out.variants = variants;
        let size = |path: &str| file.stream(path).map_or(0, <[u8]>::len);
        out.gaps.extend(lost.into_iter().map(|path| (called(&path), size(&path))));
        out.settings.strings = strings;
        Some(out)
    }

    /// Remembers what could not be read of a stream.
    fn note(&mut self, path: &str, b: &Bytes, done: bool) {
        let lost = b.gaps.1 + if done { 0 } else { b.left().max(1) };
        if lost > 0 {
            self.gaps.push((called(path), lost));
        }
    }
}
