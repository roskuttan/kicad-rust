//! Blocks: parts that got a page of their own, and are one box on the page they came from. One
//! list makes them out of what is selected, uses them once more, and keeps them for other
//! projects.

use crate::app::App;
use crate::around::first_large;
use crate::document::Target;
use crate::icons::Icon;
use crate::input::Key;
use crate::line::Line;
use crate::pages::{Owner, Pages};
use crate::theme::{self, Color};
use crate::ui::{Area, Side, id, text};
use ecad_blocks::ready::{self, Ready, Supply, UsbC};
use ecad_blocks::{Kept, Put, Refusal, Shelf};
use ecad_geom::{Pt, pt};
use ecad_schematic::Design;
use ecad_sexpr::NodeId;

const ROW: f32 = 44.0;
const FIELD: f32 = 52.0;
const MOST: usize = 7;
/// For the parts of a ready block.
const LINE: f32 = 18.0;
const NAMES: f32 = 120.0;

/// Something to do, one row of the list.
#[derive(Clone, Debug)]
pub(crate) enum Deed {
    /// Turns what is selected into a block with the name that was typed.
    Make,
    /// The sheet of the selected box.
    Keep(usize),
    /// A page that the design has already, and how often.
    Again {
        page: usize,
        name: String,
        uses: usize,
    },
    Mine(Kept),
    Ready(Box<Ready>),
    /// A supply for which something is missing or wrong, in words.
    Unready(String),
}

pub(crate) struct Blocks {
    query: Line,
    mine: Vec<Kept>,
    /// What is selected: how many parts, and their nodes.
    parts: usize,
    nodes: Vec<NodeId>,
    /// The sheet behind the selected box, and its name.
    boxed: Option<(usize, String)>,
    /// Where the pointer was, on the page.
    near: Option<Pt>,
    /// What can be done with what is typed.
    found: Vec<Deed>,
    chosen: usize,
    /// Why the last try did not work.
    trouble: Option<String>,
    /// A block that is kept already is written over next time.
    replace: bool,
}

impl Blocks {
    pub fn query_mut(&mut self) -> &mut Line {
        &mut self.query
    }

    fn deeds(&self, pages: &Pages) -> Vec<Deed> {
        let mut out = Vec::new();
        if self.parts > 0 {
            out.push(Deed::Make);
        }
        if let Some((sheet, _)) = &self.boxed {
            out.push(Deed::Keep(*sheet));
        }
        // With parts selected, letters are the name of the new block.
        if self.parts > 0 {
            return out;
        }
        out.extend(to_use(pages, &self.mine, self.query.text()));
        out
    }
}

/// The blocks that can be put on the page and go with what is typed.
pub(crate) fn to_use(pages: &Pages, mine: &[Kept], typed: &str) -> Vec<Deed> {
    let typed = typed.trim().to_lowercase();
    let fits = |name: &str| name.to_lowercase().contains(&typed);
    let mut out = Vec::new();
    let mut again: Vec<(usize, String, usize)> = Vec::new();
    for (i, s) in pages.design.sheets.iter().enumerate().skip(1) {
        match again.iter_mut().find(|a| a.0 == s.page) {
            Some(a) => a.2 += 1,
            None => again.push((s.page, pages.sheet_name(i).to_owned(), 1)),
        }
    }
    // The page that is shown cannot be in itself.
    again.retain(|a| a.0 != pages.design.sheets[pages.sheet].page && fits(&a.1));
    out.extend(again.into_iter().map(|(page, name, uses)| Deed::Again { page, name, uses }));
    let mine = mine.iter().filter(|k| fits(&k.name) || fits(&k.description));
    out.extend(mine.cloned().map(Deed::Mine));
    for data in [false, true] {
        let ready = ready::usb_c(UsbC { data });
        if fits(&ready.title) || fits(&ready.summary) {
            out.push(Deed::Ready(Box::new(ready)));
        }
    }
    match supply(&typed) {
        Some(Ok(ready)) => out.push(Deed::Ready(Box::new(ready))),
        Some(Err(why)) => out.push(Deed::Unready(why)),
        None if SUPPLY.contains(&*typed) => out.push(Deed::Unready(HINT.to_owned())),
        None => {}
    }
    out
}

/// What a search for a supply can say.
const SUPPLY: &str = "supply power supply regulator ldo buck converter";
const HINT: &str = "Type its voltages and current, such as 12V to 3.3V 1A";
/// How warm the air around the board is, if nobody says so.
const AMBIENT: f64 = 40.0;
const CURRENT: f64 = 0.5;

/// Works out a supply for words such as `12V to 3.3V 1A` or `9-15V 1.8V 500mA`. `None` if they are
/// about something else.
fn supply(typed: &str) -> Option<Result<Ready, String>> {
    let (mut volts, mut current) = (Vec::new(), None);
    let mut rest = typed;
    while let Some(start) = rest.find(|c: char| c.is_ascii_digit()) {
        let number = &rest[start..];
        let end = number.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(number.len());
        let value: f64 = number[..end].trim_end_matches('.').parse().ok()?;
        rest = &number[end..];
        match rest.trim_start() {
            r if r.starts_with("ma") => current = Some(value / 1000.0),
            r if r.starts_with('a') => current = Some(value),
            r if r.starts_with(['v', '-', '–']) || r.starts_with("to ") => volts.push(value),
            _ => return None,
        }
    }
    let (input, output) = match volts[..] {
        [] => return None,
        [_] => return Some(Err(HINT.to_owned())),
        [input, output] => ((input, input), output),
        [low, high, output] => ((low, high), output),
        _ => return Some(Err(HINT.to_owned())),
    };
    let ask = Supply { input, output, current: current.unwrap_or(CURRENT), ambient: AMBIENT };
    Some(ready::supply(ask).map_err(|why| format!("This does not work: {why}")))
}

fn count(n: usize, one: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") }
}

impl App {
    /// Puts a block on the page that was found among the parts. If that does not work, the list of
    /// blocks says why.
    pub(crate) fn use_block(&mut self, deed: &Deed, typed: &str, near: Option<Pt>) {
        if self.refuses() {
            return;
        }
        self.select(Vec::new());
        self.open_blocks();
        let Some(mut b) = self.blocks.take() else { return };
        b.query.insert(typed);
        b.near = near;
        if let Some(pages) = self.doc.as_ref().and_then(|d| d.pages.as_ref()) {
            b.found = b.deeds(pages);
        }
        self.do_with_block(b, deed);
    }

    /// Opens the list of blocks for what is selected.
    pub(crate) fn open_blocks(&mut self) {
        if self.refuses() {
            return;
        }
        let Some(doc) = &self.doc else { return };
        let Some(pages) = &doc.pages else { return };
        let owners = doc.selection.iter().filter_map(|t| match *t {
            Target::Part(p) => Some(pages.owner(p)),
            _ => None,
        });
        let owners: Vec<Owner> = owners.collect();
        let page = pages.page();
        let first = pages.design.sheets[pages.sheet].parts.start;
        let is_real = |s: u32| !pages.design.is_virtual(first + s as usize);
        let parts = owners.iter().filter(|o| matches!(o, Owner::Symbol(s) if is_real(*s))).count();
        let boxed = match owners[..] {
            [Owner::Sheet(s)] => {
                let name = page.sheets[s as usize].name.clone();
                self.on_sheet_symbol().map(|sheet| (sheet, name))
            }
            _ => None,
        };
        let near = self.pointer.filter(|_| !self.over_ui()).map(|p| self.board_point(p));
        self.palette = None;
        let mut blocks = Blocks {
            query: Line::default(),
            mine: Shelf::usual().map_or(Vec::new(), |s| s.list()),
            parts,
            nodes: doc.editable_on_page(&doc.selection, false).nodes,
            boxed,
            near,
            found: Vec::new(),
            chosen: 0,
            trouble: None,
            replace: false,
        };
        blocks.found = blocks.deeds(pages);
        self.blocks = Some(blocks);
        self.hover(None);
    }

    /// What the list of blocks offers.
    pub fn offered_blocks(&self) -> Vec<String> {
        let Some(b) = &self.blocks else { return Vec::new() };
        b.found.iter().map(|d| b.words(d).0).collect()
    }

    /// Does one of them. Gives the list back if that did not work, and says why.
    fn do_with_block(&mut self, mut b: Blocks, deed: &Deed) {
        let Some(pages) = self.doc.as_ref().and_then(|d| d.pages.as_ref()) else { return };
        let (mut design, sheet) = (pages.design.clone(), pages.sheet);
        let shelf = || Shelf::usual().ok_or(Refusal::No("there is no folder for your blocks"));
        let name = b.query.text().trim().to_owned();
        let done: Result<(Vec<usize>, Option<NodeId>, String), Refusal> = match deed {
            Deed::Make if name.is_empty() => Err(Refusal::No("Type a name for the block first")),
            Deed::Make => {
                let made = ecad_blocks::make(&mut design, sheet, &b.nodes, &name);
                made.map(|m| {
                    let mut pages = m.changed;
                    pages.push(m.page);
                    let mut words = format!("{name} is a block now. Ctrl Z takes it back");
                    if !m.shared.is_empty() {
                        let nets = m.shared.join(", ");
                        words = format!("{name} is a block now. All uses of it share {nets}");
                    }
                    (pages, Some(m.symbol), words)
                })
            }
            Deed::Keep(from) => {
                let title = b.boxed.as_ref().map_or("", |x| &x.1);
                let kept = shelf().and_then(|s| s.keep(&design, *from, title, "", b.replace));
                match kept {
                    Ok(k) => {
                        let text = format!("{} is kept for all your projects", k.name);
                        return self.tell(text, false);
                    }
                    Err(Refusal::Exists(_)) => {
                        b.replace = true;
                        let text = format!("You have a {title} already. Again to replace it");
                        b.trouble = Some(text);
                        self.blocks = Some(b);
                        return;
                    }
                    Err(e) => Err(e),
                }
            }
            Deed::Again { page, name, .. } => {
                let put = ecad_blocks::put(&mut design, sheet, *page, name, b.near);
                put.map(|p| placed(name, p))
            }
            Deed::Mine(kept) => shelf()
                .and_then(|s| s.put(&mut design, sheet, kept, b.near))
                .map(|p| placed(&kept.name, p)),
            Deed::Ready(ready) => {
                let put = ready::add(&mut design, sheet, ready, b.near);
                put.map(|(p, _)| placed(&ready.title, p))
            }
            Deed::Unready(_) => {
                b.query = Line::default();
                b.query.insert("12V to 3.3V 1A");
                b.found = b.deeds(pages);
                b.chosen = 0;
                self.blocks = Some(b);
                return;
            }
        };
        match done {
            Err(e) => {
                b.trouble = Some(e.to_string());
                self.blocks = Some(b);
            }
            Ok((pages, symbol, words)) => {
                self.take_blocks(design, &pages, symbol);
                self.tell(words, false);
            }
        }
    }

    /// Uses the pages of the selected boxes once more, with parts of their own. Says whether only
    /// boxes were selected.
    pub(crate) fn repeat_sheets(&mut self) -> bool {
        let Some(doc) = &self.doc else { return false };
        let Some(pages) = doc.pages.as_ref().filter(|_| !self.at_start) else { return false };
        let nodes = doc.editable_on_page(&doc.selection, true).nodes;
        let on_page = &pages.page().sheets;
        let chosen: Vec<usize> =
            (0..on_page.len()).filter(|i| nodes.contains(&on_page[*i].node)).collect();
        if chosen.is_empty() || chosen.len() < nodes.len() {
            return false;
        }
        let mut design = pages.design.clone();
        let (mut changed, mut parts, mut last) = (Vec::new(), 0, None);
        for i in chosen {
            let (s, below) = (&on_page[i], pages.design.below(pages.sheet, i));
            let Some(page) = below.map(|b| pages.design.sheets[b].page) else { continue };
            let counted = s.name.trim_end_matches(|c: char| c.is_ascii_digit());
            let name = counted.strip_suffix(' ').unwrap_or(&s.name);
            let near = pt(s.at.x + s.size.x / 2, s.at.y + s.size.y / 2);
            let path = &pages.design.sheets[pages.sheet].path;
            let sheet = design.sheets.iter().position(|s| s.path == *path).unwrap_or(pages.sheet);
            match ecad_blocks::put(&mut design, sheet, page, name, Some(near)) {
                Ok(p) => {
                    changed.extend(p.changed);
                    parts += p.parts.len();
                    last = Some(p.symbol);
                }
                Err(e) => {
                    self.tell(e.to_string(), true);
                    return true;
                }
            }
        }
        if last.is_some() {
            changed.sort();
            changed.dedup();
            self.take_blocks(design, &changed, last);
            let text = "The same page once more. Its parts have numbers of their own";
            self.tell(if parts > 0 { text } else { "The same page once more" }.to_owned(), false);
        }
        true
    }

    fn take_blocks(&mut self, design: Design, pages: &[usize], symbol: Option<NodeId>) {
        self.drop_tool();
        if let Some(doc) = &mut self.doc {
            doc.take_design(design, pages);
        }
        self.behind = true;
        self.after_change();
        let Some(doc) = &self.doc else { return };
        let new = doc.nodes_on_page(symbol.as_slice());
        let bounds = doc.bounds_of(&new);
        self.select(new);
        if !bounds.is_empty() && !self.sees(bounds) {
            self.zoom_to_selection();
        }
    }

    /// The parts of a ready block and why they are there, in lines with a name each.
    pub(crate) fn block_details(&mut self, deed: Option<&Deed>, w: f32) -> Vec<(String, String)> {
        let Some(Deed::Ready(ready)) = deed else { return Vec::new() };
        let mut out = Vec::new();
        let style = text(theme::SMALL, theme::TEXT);
        // Several of one kind are one line.
        let same = ready.notes.chunk_by(|a, b| (a.role, &a.value) == (b.role, &b.value));
        let parts = same.map(|n| {
            let times = if n.len() > 1 { format!("{} × ", n.len()) } else { String::new() };
            (n[0].role, format!("{times}{}. {}", n[0].value, first_large(&n[0].why)))
        });
        for (name, words) in parts.chain(ready.check.iter().map(|c| ("Check", c.clone()))) {
            for (i, line) in self.ui.wrapped(&words, w - NAMES, 3, style).into_iter().enumerate() {
                out.push((if i == 0 { name.to_owned() } else { String::new() }, line));
            }
        }
        out
    }

    pub(crate) fn show_blocks(&mut self, window: Area) {
        let Some(mut b) = self.blocks.take() else { return };
        let Some(pages) = self.doc.as_ref().and_then(|d| d.pages.as_ref()) else { return };
        self.ui.covered = true;
        self.ui.fill(window, 0.0, Color::hex(0).fade(0.35));
        let typed = std::mem::take(&mut self.ui.input.text);
        let before = b.query.text().to_owned();
        b.query.insert(&typed);
        let (mut go, mut close) = (None, false);
        let last = b.found.len().saturating_sub(1);
        let mods = self.ui.input.mods;
        for key in std::mem::take(&mut self.ui.input.keys) {
            match key {
                Key::Escape => close = true,
                Key::Enter => go = Some(b.chosen),
                Key::Down | Key::Tab => b.chosen = (b.chosen + 1).min(last),
                Key::Up => b.chosen = b.chosen.saturating_sub(1),
                key => drop(b.query.key(key, mods)),
            }
        }
        if b.query.text() != before {
            (b.trouble, b.chosen, b.replace) = (None, 0, false);
            b.found = b.deeds(pages);
        }
        let deeds = std::mem::take(&mut b.found);
        let w = 560.0f32.min(window.w - 24.0);
        let rows = deeds.len().clamp(1, MOST) as f32 * ROW;
        let foot = if b.trouble.is_some() { 38.0 } else { 0.0 };
        let details = self.block_details(deeds.get(b.chosen), w - 36.0);
        let more = if details.is_empty() { 0.0 } else { details.len() as f32 * LINE + 24.0 };
        let h = FIELD + 12.0 + rows + foot + more;
        let area = Area::new((window.w - w) / 2.0, (window.h * 0.2).max(12.0), w, h);
        self.ui.panel(area);
        let mut rest = area;
        let mut field = rest.cut_top(FIELD);
        self.ui.icon(field.cut_left(48.0), Icon::Part, 18.0, theme::QUIET);
        field.cut_right(16.0);
        if b.query.text().is_empty() {
            let hint = match b.parts {
                0 => "Find a block, or type a supply such as 12V to 3.3V 1A",
                _ => "Name of the block, such as Power supply",
            };
            self.ui.text(field, Side::Left, hint, text(16.0, theme::FAINT));
        }
        let style = text(16.0, theme::TEXT);
        self.ui.typed(id("block query"), field, &mut b.query, field.h, style);
        self.ui.fill(Area::new(area.x + 1.0, rest.y, area.w - 2.0, 1.0), 0.0, theme::PANEL_EDGE);
        if let Some(trouble) = &b.trouble {
            let row = rest.cut_bottom(foot).inset(18.0, 0.0);
            self.ui.text(row, Side::Left, trouble, text(theme::BODY, theme::WARNING));
        }
        if !details.is_empty() {
            let mut below = rest.cut_bottom(more);
            self.ui.fill(Area { h: 1.0, ..below }.inset(1.0, 0.0), 0.0, theme::PANEL_EDGE);
            below = below.inset(18.0, 12.0);
            for (name, line) in &details {
                let mut row = below.cut_top(LINE);
                let quiet = text(theme::SMALL, theme::QUIET);
                self.ui.text(row.cut_left(NAMES), Side::Left, name, quiet);
                self.ui.text(row, Side::Left, line, text(theme::SMALL, theme::TEXT));
            }
        }
        let list = rest.inset(0.0, 6.0);
        if deeds.is_empty() {
            let what = match b.query.text().is_empty() {
                true => "No blocks yet. Select parts first to make one",
                false => "Nothing found",
            };
            self.ui.text(list, Side::Center, what, text(theme::BODY, theme::QUIET));
        }
        self.ui.scrolled("blocks", list, |ui, at| {
            for (i, deed) in deeds.iter().enumerate() {
                let row = Area::new(at.x + 6.0, at.y + i as f32 * ROW, at.w - 12.0, ROW);
                if row.bottom() < list.y || row.y > list.bottom() {
                    continue;
                }
                let r = ui.sense(id(("block", i)), row);
                if i == b.chosen {
                    ui.fill(row, theme::SMALL_RADIUS, theme::PRESSED);
                } else if r.hovered {
                    ui.fill(row, theme::SMALL_RADIUS, theme::HOVER);
                }
                if r.clicked {
                    go = Some(i);
                }
                let (title, note) = b.words(deed);
                let mut inner = row.inset(12.0, 4.0);
                let head = text(theme::BODY, theme::TEXT).medium();
                ui.text(inner.cut_top(18.0), Side::Left, &title, head);
                ui.text(inner, Side::Left, &note, text(theme::SMALL, theme::QUIET));
            }
            deeds.len() as f32 * ROW
        });
        let outside =
            self.ui.input.pressed.is_some() && self.ui.input.pointer.is_some_and(|p| !area.has(p));
        if close || outside {
            return;
        }
        let deed = go.and_then(|i| deeds.get(i)).cloned();
        b.found = deeds;
        match deed {
            Some(deed) => self.do_with_block(b, &deed),
            None => self.blocks = Some(b),
        }
    }
}

fn placed(name: &str, put: Put) -> (Vec<usize>, Option<NodeId>, String) {
    let parts = count(put.parts.len(), "part");
    (put.changed, Some(put.symbol), format!("Placed {name} with {parts}. Ctrl Z takes it back"))
}

impl Deed {
    /// Whether it is surely what someone who typed this looks for, rather than a part.
    pub fn is_meant(&self, typed: &str) -> bool {
        let typed = typed.trim().to_lowercase();
        let begins = |name: &str| typed.len() > 1 && name.to_lowercase().starts_with(&typed);
        match self {
            Deed::Again { name, .. } => begins(name),
            Deed::Mine(kept) => begins(&kept.name),
            // Such as 12V to 3.3V 1A.
            Deed::Ready(_) => typed.starts_with(|c: char| c.is_ascii_digit()),
            Deed::Make | Deed::Keep(_) | Deed::Unready(_) => false,
        }
    }

    /// What a row says about a block that can be used, and more about it below.
    pub fn words(&self) -> (String, String) {
        match self {
            Deed::Make | Deed::Keep(_) => Default::default(),
            Deed::Again { name, uses, .. } => {
                let note = match uses {
                    1 => "In this design. A change to one changes all".to_owned(),
                    n => format!("{n} times in this design. A change to one changes all"),
                };
                (name.clone(), note)
            }
            Deed::Mine(k) => {
                let more = if k.description.is_empty() { "" } else { ". " };
                (k.name.clone(), format!("Yours{more}{}", k.description))
            }
            Deed::Ready(r) => {
                let own = r.summary.strip_prefix(&format!("{}: ", r.title));
                (r.title.clone(), own.unwrap_or(&r.summary).to_owned())
            }
            Deed::Unready(why) => ("Supply".to_owned(), why.clone()),
        }
    }
}

impl Blocks {
    /// What a row says, and more about it below.
    fn words(&self, deed: &Deed) -> (String, String) {
        match deed {
            Deed::Make => {
                let name = match self.query.text().trim() {
                    "" => "a block".to_owned(),
                    name => format!("“{name}”"),
                };
                let from = count(self.parts, "selected part");
                (
                    format!("Turn {from} into {name}"),
                    "They get a page of their own. Here stays a box with their pins".to_owned(),
                )
            }
            Deed::Keep(_) => {
                let name = self.boxed.as_ref().map_or("", |b| &b.1);
                (
                    format!("Keep “{name}” for other projects"),
                    "Then it is in this list in all your projects".to_owned(),
                )
            }
            _ => deed.words(),
        }
    }
}
