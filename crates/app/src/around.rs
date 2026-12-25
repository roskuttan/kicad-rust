//! What belongs around a chip: with one selected, the parts that it still needs, and with two,
//! the interfaces that can join them. One click draws them, with their wires.

use crate::app::{App, Command};
use crate::document::Target;
use crate::pages::{Owner, Pages};
use crate::theme;
use crate::ui::{Area, Side, id, text};
use ecad_edit::EditError;
use ecad_helper::join::{self, Link};
use ecad_helper::view::Kind;
use ecad_helper::{Advice, End, Helper};
use ecad_schematic::{Design, Nets};
use ecad_sexpr::NodeId;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// Left free around what is new, in nanometres.
const AROUND: i32 = 5_000_000;
const HEAD: f32 = 30.0;
const NOTE: f32 = 280.0;
const LINE: f32 = 18.0;
/// The list scrolls if there are more.
const MOST: usize = 10;

/// What was found for one or two chips.
enum Found {
    /// The parts that one lacks, and whether each is to be drawn.
    Parts(Vec<(Advice, bool)>),
    Links(Vec<Link>),
}

struct Known {
    nets: Arc<Nets>,
    chips: Vec<usize>,
    found: Found,
}

struct Asked {
    nets: Arc<Nets>,
    /// Places in `Design::parts`.
    chips: Vec<usize>,
    result: Receiver<Found>,
}

/// The pages that changed, what to say, and what to show.
struct Outcome {
    pages: Vec<usize>,
    words: String,
    /// References of new parts.
    parts: Vec<String>,
}

type Done = Result<(Design, Outcome), EditError>;

struct Drawn {
    nets: Arc<Nets>,
    result: Receiver<Done>,
}

#[derive(Default)]
pub(crate) struct Around {
    known: Option<Known>,
    asked: Option<Asked>,
    drawn: Option<Drawn>,
    /// A chip that was just put down, and its sheet. What it needs is said once.
    fresh: Option<(usize, NodeId)>,
    is_said: bool,
    /// Waits for what is found, to draw it at once.
    at_once: bool,
}

impl Around {
    fn known_for(&self, pages: &Pages, chips: &[usize]) -> Option<&Known> {
        let known = self.known.as_ref()?;
        (known.chips == chips && Arc::ptr_eq(&known.nets, &pages.nets)).then_some(known)
    }
}

/// `100nF`, or what it is.
fn name(a: &Advice) -> String {
    let word = match a.kind {
        Kind::Capacitor => "Capacitor",
        Kind::Resistor => "Resistor",
        Kind::Inductor => "Inductor",
        Kind::Ferrite => "Ferrite bead",
        Kind::Diode => "Diode",
        Kind::Led => "LED",
        Kind::Crystal => "Crystal",
    };
    let one = match a.value_text() {
        Some(value) if a.kind == Kind::Crystal => format!("Crystal {value}"),
        Some(value) => value,
        None => word.to_owned(),
    };
    if a.count > 1 { format!("{} × {one}", a.count) } else { one }
}

fn ends(a: &Advice) -> String {
    let to = match &a.end {
        End::Ground => "ground".to_owned(),
        End::Supply(_) => "supply".to_owned(),
        End::Pin(n) => format!("pin {n}"),
        End::Signal => "signal".to_owned(),
    };
    let from =
        if a.name.is_empty() || a.name == "~" { format!("pin {}", a.pin) } else { a.name.clone() };
    format!("{from} to {to}")
}

pub(crate) fn first_large(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map_or(String::new(), |c| c.to_uppercase().chain(letters).collect())
}

fn why(a: &Advice) -> String {
    let ask = if a.ask { ". The datasheet has the right value" } else { "" };
    format!("{}{ask}. {}.", first_large(a.why), first_large(&a.source()))
}

fn why_link(l: &Link) -> String {
    let wires: Vec<String> = l
        .wires
        .iter()
        .map(|w| {
            format!("{} {} to {} {}", w.from.reference, w.from.name, w.to.reference, w.to.name)
        })
        .collect();
    let notes = l.notes.iter().map(|n| format!("{}.", first_large(n.trim_end_matches('.'))));
    std::iter::once(format!("{}.", wires.join(", "))).chain(notes).collect::<Vec<_>>().join(" ")
}

impl App {
    /// The chips that are selected, one or two, as places in `Design::parts`. With nothing
    /// selected, the one that was just put down.
    fn chips(&self) -> Option<Vec<usize>> {
        let doc = self.doc.as_ref()?;
        let pages = doc.pages.as_ref()?;
        let page = pages.page();
        let of = |symbol: usize| {
            let is_chip = page.lib(&page.symbols[symbol]).is_some_and(|l| l.pins.len() > 2);
            is_chip.then(|| pages.design.sheets[pages.sheet].parts.start + symbol)
        };
        let one = |t: &Target| match *t {
            Target::Part(p) => match pages.owner(p) {
                Owner::Symbol(s) => of(s as usize),
                _ => None,
            },
            _ => None,
        };
        match doc.selection.len() {
            0 => {
                let (sheet, node) = self.around.fresh.filter(|f| f.0 == pages.sheet)?;
                let symbol = pages.design.page(sheet).symbols.iter().position(|s| s.node == node);
                Some(vec![of(symbol?)?])
            }
            1 | 2 => doc.selection.iter().map(one).collect(),
            _ => None,
        }
    }

    /// Finds out what the selected chips need, and takes over what was drawn.
    pub(crate) fn look_around(&mut self) {
        self.take_drawn();
        if self.looks_only() || self.moving.is_some() || self.around.drawn.is_some() {
            return;
        }
        if let Some(asked) = &self.around.asked {
            match asked.result.try_recv() {
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.around.asked = None,
                Ok(found) => {
                    let Some(Asked { nets, chips, .. }) = self.around.asked.take() else { return };
                    self.around.known = Some(Known { nets, chips, found });
                    self.changed.hover = true;
                }
            }
        }
        let Some(chips) = self.chips() else {
            self.around.at_once = false;
            return;
        };
        let Some(pages) = self.doc.as_ref().and_then(|d| d.pages.as_ref()) else { return };
        if self.around.known_for(pages, &chips).is_some() {
            return self.say_what_is_missing();
        }
        let (send, result) = channel();
        let (design, nets, wake) = (pages.design.clone(), pages.nets.clone(), self.wake.clone());
        let parts = chips.clone();
        self.compute.pool.spawn(move || {
            let found = match parts[..] {
                [a, b] => Found::Links(best(join::links(&design, &nets, a, b))),
                _ => {
                    let all = Helper::built_in().missing(&design, &nets, Some(&parts));
                    Found::Parts(all.into_iter().map(|a| (a.is_likely(), a)).map(flip).collect())
                }
            };
            if send.send(found).is_ok() {
                wake();
            }
        });
        self.around.asked = Some(Asked { nets: pages.nets.clone(), chips, result });
    }

    /// Goes on with what waits for the answer.
    fn say_what_is_missing(&mut self) {
        if std::mem::take(&mut self.around.at_once) {
            return self.draw_known();
        }
        if self.has_selection() || std::mem::replace(&mut self.around.is_said, true) {
            return;
        }
        let Some(Known { found: Found::Parts(all), .. }) = &self.around.known else { return };
        let count: usize = all.iter().filter(|a| a.1).map(|a| a.0.count).sum();
        if count > 0 && self.notice.is_none() {
            let keys = self.keys_for(Command::Around);
            let text = match count {
                1 => format!("This usually has a part around it. {keys} draws it"),
                n => format!("This usually has {n} parts around it. {keys} draws them"),
            };
            self.tell(text, false);
        }
    }

    fn draw_known(&mut self) {
        let Some(known) = &self.around.known else { return };
        let text = match &known.found {
            Found::Parts(all) if all.iter().any(|a| a.1) => return self.draw_parts(),
            Found::Parts(all) if !all.is_empty() => "Tick what to draw in the list at the right",
            Found::Parts(_) => "Nothing is missing around this chip",
            Found::Links(all) => match all.iter().find(|l| !l.is_there()).cloned() {
                Some(link) => return self.draw_link(link),
                None if all.is_empty() => "No pins of these two belong together",
                None => "These two are joined already",
            },
        };
        self.tell(text.to_owned(), false);
    }

    /// Draws what most engineers would put around the selected chip, or joins the two that are
    /// selected.
    pub(crate) fn draw_around(&mut self) {
        if self.refuses() {
            return;
        }
        if self.chips().is_none() {
            let text = "Select a chip to draw the parts it needs, or two chips to join them";
            return self.tell(text.to_owned(), false);
        }
        self.around.at_once = true;
        self.look_around();
    }

    fn draw_parts(&mut self) {
        let Some(Known { found: Found::Parts(all), .. }) = &self.around.known else { return };
        let chosen: Vec<Advice> = all.iter().filter(|a| a.1).map(|a| a.0.clone()).collect();
        self.draw_with(move |design| {
            let symbols =
                |d: &Design| d.pages.iter().map(|p| p.1.symbols.len()).collect::<Vec<_>>();
            let before = symbols(design);
            let added = ecad_helper::add(design, &chosen)?;
            let count = added.parts.len();
            let mut words = match count {
                0 => String::new(),
                1 => format!("Drew {}. Ctrl Z takes it back", added.parts[0]),
                2..=4 => format!("Drew {}. Ctrl Z takes them back", added.parts.join(", ")),
                _ => format!("Drew {count} parts. Ctrl Z takes them back"),
            };
            if let Some((i, reason)) = added.left.first() {
                let gap = if words.is_empty() { "" } else { ". " };
                let more = match added.left.len() {
                    1 => String::new(),
                    n => format!(", and {} more", n - 1),
                };
                words += &format!("{gap}Draw {} yourself{more}: {reason}", name(&chosen[*i]));
            }
            let now = symbols(design);
            let pages = (0..now.len()).filter(|&p| before.get(p) != Some(&now[p])).collect();
            Ok(Outcome { pages, words, parts: added.parts })
        });
    }

    fn draw_link(&mut self, link: Link) {
        self.draw_with(move |design| {
            join::connect(design, &link)?;
            let count = link.wires.iter().filter(|w| !w.is_there).count();
            let wires = if count == 1 { "1 wire".to_owned() } else { format!("{count} wires") };
            let ends = link.wires.iter().filter(|w| !w.is_there).flat_map(|w| [&w.from, &w.to]);
            let mut pages: Vec<usize> =
                ends.map(|e| design.sheets[design.parts[e.part].sheet].page).collect();
            pages.sort_unstable();
            pages.dedup();
            let words = format!("Joined over {} with {wires}. Ctrl Z takes it back", link.name);
            Ok(Outcome { pages, words, parts: Vec::new() })
        });
    }

    fn draw_with(
        &mut self,
        draw: impl FnOnce(&mut Design) -> Result<Outcome, EditError> + Send + 'static,
    ) {
        if self.refuses() || self.around.drawn.is_some() {
            return;
        }
        let Some(pages) = self.doc.as_ref().and_then(|d| d.pages.as_ref()) else { return };
        let (send, result) = channel();
        let (mut design, wake) = (pages.design.clone(), self.wake.clone());
        self.compute.pool.spawn(move || {
            let done = draw(&mut design).map(|outcome| (design, outcome));
            if send.send(done).is_ok() {
                wake();
            }
        });
        self.around.drawn = Some(Drawn { nets: pages.nets.clone(), result });
    }

    fn take_drawn(&mut self) {
        let Some(drawn) = &self.around.drawn else { return };
        let pages = self.doc.as_ref().and_then(|d| d.pages.as_ref());
        let is_same = pages.is_some_and(|p| Arc::ptr_eq(&p.nets, &drawn.nets));
        if is_same && (self.moving.is_some() || self.typing.is_some() || self.review.is_some()) {
            return;
        }
        let done = match drawn.result.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("this program has a fault there".to_owned()),
            Ok(done) => done.map_err(|e| e.to_string()),
        };
        self.around.drawn = None;
        let (design, Outcome { pages, words, parts }) = match done {
            Err(e) => return self.tell(format!("This could not be drawn: {e}"), true),
            Ok(_) if !is_same || self.looks_only() => {
                let text = "The schematic changed meanwhile, so nothing was drawn";
                return self.tell(text.to_owned(), false);
            }
            Ok(done) => done,
        };
        if pages.is_empty() {
            return self.tell(words, false);
        }
        self.drop_tool();
        if let Some(doc) = &mut self.doc {
            doc.take_design(design, &pages);
        }
        self.around.fresh = None;
        self.behind = true;
        self.after_change();
        self.tell(words, false);
        self.show_new(&parts);
    }

    /// Goes back a little if new parts are out of view.
    fn show_new(&mut self, parts: &[String]) {
        let Some(doc) = &self.doc else { return };
        let Some(pages) = &doc.pages else { return };
        let page = pages.page();
        let first = pages.design.sheets[pages.sheet].parts.start;
        let is_new = |s: &usize| parts.contains(&pages.design.parts[first + s].reference);
        let new = (0..page.symbols.len()).filter(is_new);
        let new = new.map(|s| Target::Part((page.sheets.len() + s) as u32));
        let mut all: Vec<Target> = new.collect();
        if all.iter().all(|t| self.sees(doc.bounds_of(&[*t]))) {
            return;
        }
        all.extend(&doc.selection);
        let area = doc.bounds_of(&all);
        self.camera.fly(area.grown(AROUND), self.insets(), self.camera.scale());
    }

    /// What is offered for the selected chips.
    pub fn offers_around(&self) -> Vec<String> {
        match self.known_around().map(|k| &k.found) {
            Some(Found::Parts(all)) => all.iter().map(|a| name(&a.0)).collect(),
            Some(Found::Links(all)) => all.iter().map(|l| l.name.clone()).collect(),
            None => Vec::new(),
        }
    }

    /// Whether that is still looked for, or being drawn.
    pub fn is_looking_around(&self) -> bool {
        self.around.asked.is_some() || self.around.drawn.is_some()
    }

    /// Remembers a part that was just put down.
    pub(crate) fn has_put(&mut self, new: Option<NodeId>) {
        let sheet = self.doc.as_ref().and_then(|d| Some(d.pages.as_ref()?.sheet));
        self.around.fresh = sheet.zip(new);
        self.around.is_said = false;
    }

    fn known_around(&self) -> Option<&Known> {
        if self.looks_only() || !self.has_selection() {
            return None;
        }
        let pages = self.doc.as_ref()?.pages.as_ref()?;
        let known = self.around.known_for(pages, &self.chips()?)?;
        let count = match &known.found {
            Found::Parts(all) => all.len(),
            Found::Links(all) => all.len(),
        };
        (count > 0).then_some(known)
    }

    /// How high the list of what is missing is, or 0.
    pub(crate) fn around_height(&self) -> f32 {
        let Some(known) = self.known_around() else { return 0.0 };
        match &known.found {
            Found::Parts(all) => {
                HEAD + all.len().min(MOST) as f32 * theme::ROW + 8.0 + theme::BUTTON + 10.0
            }
            Found::Links(all) => HEAD + all.len().min(MOST) as f32 * theme::ROW + 6.0,
        }
    }

    /// The parts that the selected chip lacks, or the ways to join two.
    pub(crate) fn around_panel(&mut self, area: Area) {
        if self.known_around().is_none() {
            return;
        }
        let Some(mut known) = self.around.known.take() else { return };
        let is_busy = self.around.drawn.is_some();
        let quiet = text(theme::SMALL, theme::QUIET);
        let mut rest = area;
        let head = rest.cut_top(HEAD).inset(theme::PADDING, 0.0);
        let head = Area { y: head.y + 8.0, h: 22.0, ..head };
        let (mut note, mut draw, mut chosen) = (None, false, None);
        match &mut known.found {
            Found::Parts(all) => {
                self.ui.text(head, Side::Left, "Missing around it", quiet);
                let count: usize = all.iter().filter(|a| a.1).map(|a| a.0.count).sum();
                let foot = rest.cut_bottom(theme::BUTTON + 18.0).inset(theme::PADDING, 0.0);
                let mut pressed = None;
                self.ui.scrolled("missing parts", rest, |ui, at| {
                    let mut y = at.y;
                    for (i, (a, on)) in all.iter().enumerate() {
                        let row = Area::new(at.x, y, at.w, theme::ROW);
                        y += theme::ROW;
                        if row.bottom() < rest.y || row.y > rest.bottom() {
                            continue;
                        }
                        let inner = row.inset(theme::PADDING, 0.0);
                        let name = name(a);
                        if ui.check(&format!("missing {i}"), inner, &name, *on) {
                            pressed = Some(i);
                        }
                        let style = text(theme::BODY, theme::TEXT);
                        let mut right = inner;
                        right.cut_left(26.0 + ui.width(&name, style) + 10.0);
                        ui.text(right, Side::Right, &ends(a), quiet);
                        if ui.hovers(row) {
                            note = Some((row, why(a)));
                        }
                    }
                    y - at.y
                });
                let button = Area { y: foot.y + 8.0, h: theme::BUTTON, ..foot };
                let label = match count {
                    1 => "Draw this part".to_owned(),
                    n => format!("Draw these {n} parts"),
                };
                draw = if is_busy {
                    self.ui.text(button, Side::Left, "Drawing…", text(theme::BODY, theme::QUIET));
                    false
                } else {
                    count > 0 && self.ui.main_button(&label, button)
                };
                if let Some(i) = pressed {
                    all[i].1 = !all[i].1;
                }
            }
            Found::Links(all) => {
                self.ui.text(head, Side::Left, "Join them over", quiet);
                self.ui.scrolled("links between chips", rest, |ui, at| {
                    let mut y = at.y;
                    for (i, l) in all.iter().enumerate() {
                        let row = Area::new(at.x, y, at.w, theme::ROW);
                        y += theme::ROW;
                        if row.bottom() < rest.y || row.y > rest.bottom() {
                            continue;
                        }
                        let is_there = l.is_there();
                        let r = ui.sense(id(("link between chips", i)), row);
                        if r.hovered {
                            if !is_there {
                                ui.fill(row, 0.0, theme::HOVER);
                            }
                            note = Some((row, why_link(l)));
                        }
                        if r.clicked && !is_there && !is_busy {
                            chosen = Some(l.clone());
                        }
                        let inner = row.inset(theme::PADDING, 0.0);
                        let color = if is_there { theme::QUIET } else { theme::TEXT };
                        ui.text(inner, Side::Left, &l.name, text(theme::BODY, color).medium());
                        let words = match l.wires.iter().filter(|w| !w.is_there).count() {
                            0 => "joined".to_owned(),
                            1 => "1 wire".to_owned(),
                            n => format!("{n} wires"),
                        };
                        ui.text(inner, Side::Right, &words, quiet);
                    }
                    y - at.y
                });
            }
        }
        self.around.known = Some(known);
        if draw {
            self.draw_parts();
        }
        if let Some(link) = chosen {
            self.draw_link(link);
        }
        if let Some((row, words)) = note {
            self.note_beside(row, &words);
        }
    }

    /// Says more about a row of the panel at the right, next to it.
    fn note_beside(&mut self, row: Area, words: &str) {
        let style = text(theme::SMALL, theme::TEXT);
        let lines = self.ui.wrapped(words, NOTE - 24.0, 8, style);
        let h = lines.len() as f32 * LINE + 16.0;
        let area = Area::new(row.x - NOTE - 8.0, row.y, NOTE, h);
        self.ui.frame(area, theme::SMALL_RADIUS, theme::PRESSED, theme::GROUND);
        let mut rest = area.inset(12.0, 8.0);
        for line in &lines {
            self.ui.text(rest.cut_top(LINE), Side::Left, line, style);
        }
    }
}

fn flip((on, a): (bool, Advice)) -> (Advice, bool) {
    (a, on)
}

/// One way for each kind of interface.
fn best(all: Vec<Link>) -> Vec<Link> {
    let mut out: Vec<Link> = Vec::new();
    for l in all {
        if !out.iter().any(|o| o.bus == l.bus) {
            out.push(l);
        }
    }
    out
}
