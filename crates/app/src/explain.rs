//! What something on a board or schematic is, and what it does in this very circuit, in words for
//! people who see it for the first time.

use crate::document::{Document, Target};
use crate::facts::{Unit, connected};
use crate::pages::{Owner, Pages};
use ecad_board::{Board, NetId, PadKind};
use ecad_roles::{Bond, BondKind, Kind, NetKind, PadRef, Roles};
use ecad_scene::Source;
use ecad_schematic::{Audience, LabelKind, PinKind, Power};
use ecad_signal::Stack;
use ecad_signal::current::Bar;
use std::borrow::Cow;
use std::fmt::Write;

/// Parts that are named one by one. Of more, only the number is said.
const NAMED: usize = 3;
/// Said last of a part that serves another one.
pub(crate) const CLOSE: &str = "It belongs close to it.";
/// So much warmer than its surroundings a track may get, in degrees.
const WARMER: f64 = 10.0;

#[derive(Clone, PartialEq, Debug)]
pub struct Explained {
    pub title: String,
    /// One paragraph each: what such a thing is, then what this one does.
    pub says: Vec<String>,
    /// Tells more about it.
    pub lesson: Option<&'static str>,
}

/// A circuit with the roles of its parts. Schematics have no board, so one is made up for them.
struct Circuit<'a> {
    board: Cow<'a, Board>,
    roles: Roles,
}

impl Document {
    pub fn explain(&self, target: Target, unit: Unit) -> Option<Explained> {
        let circuit = match &self.pages {
            Some(pages) => Circuit::on_pages(pages)?,
            None => Circuit { board: Cow::Borrowed(&self.board), roles: Roles::of(&self.board) },
        };
        let net = circuit.net_named(self.net_name(self.net_of(target)));
        match (target, &self.pages) {
            (Target::Net(_), _) => circuit.net(net),
            (Target::Part(p), None) => circuit.part(p),
            (Target::Item(i), None) => circuit.item(self, self.item(i).source, unit),
            (Target::Part(p), Some(pages)) => circuit.on_page(pages, pages.owner(p), net),
            (Target::Item(i), Some(pages)) => match self.item(i).source {
                Source::Pin { symbol, pin } => {
                    let part = pages.part(symbol);
                    let mut pins = pages.design.pins(part);
                    let number = pins.find(|p| p.index == pin as usize)?.pin.number.clone();
                    circuit.pin_named(&part.reference, &number).or_else(|| circuit.net(net))
                }
                _ => circuit.net(net),
            },
        }
    }
}

impl Circuit<'_> {
    fn on_pages(pages: &Pages) -> Option<Circuit<'static>> {
        let mut text = String::from("(kicad_pcb (version 20260206) (generator \"ecad\")");
        for c in pages.design.components(&pages.nets, Audience::Board) {
            let word = |s: &str| format!("\"{}\"", ecad_sexpr::escape(s));
            let _ = write!(
                text,
                "(footprint {} (layer \"F.Cu\") (at 0 0) \
                 (property \"Reference\" {} (at 0 0) (layer \"F.SilkS\")) \
                 (property \"Value\" {} (at 0 0) (layer \"F.Fab\"))",
                word(&c.lib_id),
                word(&c.reference),
                word(&c.value)
            );
            for t in &c.terminals {
                let _ = write!(
                    text,
                    "(pad {} smd rect (at 0 0) (size 1 1) (layers \"F.Cu\") (net {}) \
                     (pinfunction {}) (pintype \"{}\"))",
                    word(&t.number),
                    word(&t.net),
                    word(&t.name),
                    t.kind.name()
                );
            }
            text.push(')');
        }
        text.push(')');
        let board = Board::parse(text).ok()?;
        let roles = Roles::of(&board);
        Some(Circuit { board: Cow::Owned(board), roles })
    }

    fn on_page(&self, pages: &Pages, owner: Owner, net: NetId) -> Option<Explained> {
        let say = |title: &str, what: &str, lesson| {
            let mut e = Explained { title: title.into(), says: vec![what.into()], lesson };
            e.says.extend(self.net(net).map(|n| n.says).unwrap_or_default());
            Some(e)
        };
        match owner {
            Owner::Symbol(i) => {
                let part = pages.part(i);
                let page = pages.page();
                let lib = page.lib(&page.symbols[i as usize]);
                if lib.is_some_and(|l| l.power != Power::No) {
                    if part.value == "PWR_FLAG" {
                        let what = "A note for the checks: power comes in here from outside.";
                        return say("Power flag", what, Some("power"));
                    }
                    let what = "Every symbol with this name is the same net, without a wire \
                                between them.";
                    let lesson = match self.roles.kind(net) {
                        NetKind::Ground => "ground",
                        _ => "power",
                    };
                    return say(&part.value, what, Some(lesson));
                }
                self.part(self.find(&part.reference)?)
            }
            Owner::Sheet(i) => Some(Explained {
                title: pages.below(owner).map_or(String::new(), |s| pages.sheet_name(s).into()),
                says: vec![format!(
                    "Another page of the schematic, drawn as one box. Its {} are where signals go \
                     in and out.",
                    count(pages.page().sheets[i as usize].pins.len(), "pin")
                )],
                lesson: Some("schematic"),
            }),
            Owner::Label(i) => {
                let l = &pages.page().labels[i as usize];
                let what = match l.kind {
                    LabelKind::Local => {
                        "The name of this net. Wires on this page with the same name are \
                         connected."
                    }
                    LabelKind::Global => {
                        "The name of this net. It is the same net on every page that has it."
                    }
                    LabelKind::Hierarchical => {
                        "The name of this net. It goes on as a pin of the box that stands for \
                         this page."
                    }
                };
                say(&l.text, what, Some("net"))
            }
            Owner::Directive(_) => None,
        }
    }

    fn item(&self, doc: &Document, source: Source, unit: Unit) -> Option<Explained> {
        let board = &*self.board;
        let with_net = |title: String, what: String, net: NetId, lesson| {
            let mut e = Explained { title, says: vec![what], lesson: Some(lesson) };
            e.says.extend(self.net(net).map(|n| n.says).unwrap_or_default());
            Some(e)
        };
        match source {
            Source::Pad { footprint, pad } => self.pad(PadRef { part: footprint, pad }),
            Source::Track(i) => {
                let t = &board.tracks[i as usize];
                let bar = Bar {
                    width: t.width as f64 / 1e6,
                    thickness: Stack::of(board).thickness(t.layer),
                    is_inner: !t.layer.is_outer_copper(),
                };
                let what = format!(
                    "A wire of copper on {}. With up to about {} it gets no more than {WARMER} °C \
                     warmer.",
                    doc.layer_name(t.layer),
                    amount(bar.amps_for(WARMER), "A")
                );
                let lesson = match self.roles.kind(t.net) {
                    NetKind::Ground | NetKind::Supply => "current",
                    _ => "tracks",
                };
                let title = format!("Track, {} wide", unit.length(t.width as f64));
                with_net(title, what, t.net, lesson)
            }
            Source::Via(i) => {
                let v = &board.vias[i as usize];
                let what = format!(
                    "A hole with copper on its wall. It takes the signal from {} to {}.",
                    doc.layer_name(v.top),
                    doc.layer_name(v.bottom)
                );
                with_net("Via".into(), what, v.net, "via")
            }
            Source::Zone(i) => {
                let z = &board.zones[i as usize];
                if z.keepout.is_some() {
                    return Some(Explained {
                        title: "Keep-out area".into(),
                        says: vec!["Forbids things in here, such as tracks or copper.".into()],
                        lesson: None,
                    });
                }
                let what = "Fills all the free room inside its outline with copper, and keeps \
                            its distance from other nets.";
                with_net("Copper area".into(), what.into(), z.net, "ground-plane")
            }
            Source::Shape(i) => {
                let is_edge = board.shapes[i as usize].layers.contains(ecad_board::Layer::EDGE);
                is_edge.then(|| Explained {
                    title: "Edge of the board".into(),
                    says: vec!["The board is cut out along this line.".into()],
                    lesson: Some("edge"),
                })
            }
            _ => None,
        }
    }

    fn find(&self, reference: &str) -> Option<u32> {
        let found = self.roles.parts.iter().position(|p| p.reference == reference);
        found.map(|i| i as u32)
    }

    fn pin_named(&self, reference: &str, number: &str) -> Option<Explained> {
        let part = self.find(reference)?;
        let pads = &self.roles.parts[part as usize].pads;
        let pad = pads.iter().position(|p| p.number == number)? as u32;
        self.pad(PadRef { part, pad })
    }

    fn net_named(&self, name: &str) -> NetId {
        let found = self.board.nets.iter().position(|n| !name.is_empty() && n == name);
        found.map_or(NetId::NONE, |i| NetId(i as u32))
    }

    /// The name that people gave a net, without its sheet. Names made up from a pin say nothing.
    fn name(&self, net: NetId) -> Option<&str> {
        let name = self.board.nets.get(net.0 as usize).map(String::as_str)?;
        let short = name.rsplit('/').next().unwrap_or(name);
        let is_own = net != NetId::NONE && !short.is_empty() && !short.starts_with("Net-(");
        (is_own && connected(short) == short).then_some(short)
    }

    fn pads_on(&self, net: NetId) -> &[PadRef] {
        match self.roles.nets.get(net.0 as usize) {
            Some(n) if net != NetId::NONE => &n.pads,
            _ => &[],
        }
    }

    /// `pin 5 of U4`, or only `R3` for parts with pins that are all the same.
    fn at(&self, r: PadRef) -> String {
        let (part, pad) = (self.roles.part(r), self.roles.pad(r));
        if part.kind.is_passive() || part.pads.len() < 3 || pad.number.is_empty() {
            return part.reference.clone();
        }
        format!("pin {} of {}", pad.number, part.reference)
    }

    fn net(&self, net: NetId) -> Option<Explained> {
        let pads = self.pads_on(net);
        if pads.is_empty() {
            return None;
        }
        let mut parts: Vec<u32> = pads.iter().map(|p| p.part).collect();
        parts.sort_unstable();
        parts.dedup();
        let name = self.name(net);
        let (says, lesson) = match self.roles.kind(net) {
            NetKind::Ground => (
                format!(
                    "{} is ground: the way back for the current of {}.",
                    name.unwrap_or("This"),
                    count(parts.len(), "part")
                ),
                "ground",
            ),
            NetKind::Supply => {
                let makes = pads.iter().find(|p| self.gives_power(**p));
                let from = makes.map_or(String::new(), |p| format!(" from {}", self.at(*p)));
                let to = parts.len() - makes.is_some() as usize;
                let to = count(to, "part");
                (format!("{} brings power{from} to {to}.", name.unwrap_or("This net")), "power")
            }
            _ => {
                let ends: Vec<String> = pads.iter().map(|p| self.at(*p)).collect();
                (format!("{} joins {}.", name.unwrap_or("This net"), list(&ends)), "net")
            }
        };
        let title = name.unwrap_or("Net").to_owned();
        Some(Explained { title, says: vec![says], lesson: Some(lesson) })
    }

    fn gives_power(&self, r: PadRef) -> bool {
        self.roles.pad(r).pin == Some(PinKind::PowerOut) && !self.roles.part(r).kind.is_passive()
    }

    fn pad(&self, r: PadRef) -> Option<Explained> {
        let (part, pad) = (self.roles.part(r), self.roles.pad(r));
        let on_board = &self.board.footprints[r.part as usize].pads[r.pad as usize];
        if on_board.kind == PadKind::Mechanical {
            return self.part(r.part);
        }
        let mut title = format!("Pin {} of {}", pad.number, part.reference);
        let function = connected(&pad.function);
        if !function.is_empty() && function != pad.number && function == pad.function {
            let _ = write!(title, ", {function}");
        }
        let what = match pad.pin {
            Some(PinKind::Input) => "An input: it listens to what others send.",
            Some(PinKind::Output) => "An output: it drives its net high and low.",
            Some(PinKind::Bidirectional | PinKind::TriState) => "It can listen, and it can drive.",
            Some(PinKind::PowerIn) => "The part takes its power here.",
            Some(PinKind::PowerOut) => "The part gives power here.",
            Some(PinKind::OpenCollector | PinKind::OpenEmitter) => {
                "It can only pull its net to one side, so a resistor has to pull to the other."
            }
            Some(PinKind::NoConnect) => "It leads nowhere inside the part, so it stays open.",
            _ => "",
        };
        let mut says: Vec<String> =
            (!what.is_empty()).then(|| what.to_owned()).into_iter().collect();
        let mut lesson = "net";
        match self.net(pad.net) {
            Some(net) => {
                let others = self.pads_on(pad.net).iter().filter(|o| **o != r);
                let others: Vec<String> = others.map(|o| self.at(*o)).collect();
                if self.roles.kind(pad.net) == NetKind::Signal && !others.is_empty() {
                    let name = self.name(pad.net).map_or(String::new(), |n| format!(", as {n}"));
                    says.push(format!("It goes to {}{name}.", list(&others)));
                } else {
                    says.extend(net.says);
                }
                lesson = net.lesson.unwrap_or(lesson);
            }
            None if pad.pin != Some(PinKind::NoConnect) => {
                says.push("Nothing is connected to it.".into());
                lesson = "open-pin";
            }
            None => {}
        }
        // What the parts around it are there for.
        let helpers: Vec<&Bond> = self.roles.bonds.iter().filter(|b| b.to == r).collect();
        if !helpers.is_empty() && !part.kind.is_passive() {
            let names: Vec<String> =
                helpers.iter().map(|b| self.roles.part(b.from).reference.clone()).collect();
            let verb = if names.len() == 1 { "belongs" } else { "belong" };
            says.push(format!("{} {verb} close to it.", list(&names)));
            lesson = lesson_of(helpers[0].kind);
        }
        Some(Explained { title, says, lesson: Some(lesson) })
    }

    fn part(&self, i: u32) -> Option<Explained> {
        let part = &self.roles.parts[i as usize];
        let (name, what, lesson) = kind(part.kind);
        let value = self.board.footprints[i as usize].value();
        let mut title = match part.reference.is_empty() {
            true => name.to_owned(),
            false => format!("{}, {}", part.reference, lower(name)),
        };
        let is_known = value.is_empty() || value == "~" || value == part.reference;
        if !is_known && !part.kind.is_mechanical() && value.chars().count() < 24 {
            let _ = write!(title, " {value}");
        }
        let mut e = Explained { title, says: vec![what.to_owned()], lesson };
        if let Some((here, lesson)) = self.does(i) {
            e.says.push(here);
            e.lesson = lesson.or(e.lesson);
        }
        Some(e)
    }

    /// What this part does here, with a lesson about that.
    fn does(&self, i: u32) -> Option<(String, Option<&'static str>)> {
        let part = &self.roles.parts[i as usize];
        if let Some(b) = self.roles.bonds.iter().find(|b| b.from.part == i) {
            let at = self.at(b.to);
            let here = match b.kind {
                BondKind::Decoupling => format!("Here it steadies the supply right at {at}."),
                BondKind::Bulk => format!("Here it stores energy for the supply at {at}."),
                BondKind::HotLoop => format!(
                    "Here the switched current of {at} jumps through it, so the loop has to be \
                     small."
                ),
                BondKind::Switching => {
                    format!("Here it turns the pulses from {at} into a steady current.")
                }
                BondKind::Bridge => {
                    format!(
                        "Here it works for {}, between two pins.",
                        self.roles.part(b.to).reference
                    )
                }
                BondKind::Clock => {
                    format!("Here it gives {} its beat.", self.roles.part(b.to).reference)
                }
                BondKind::ClockLoad => {
                    format!(
                        "Here it helps {} to swing at the right speed.",
                        self.roles.part(b.to).reference
                    )
                }
                BondKind::Sensitive => {
                    format!("Here it sets what {at} measures. That signal picks up noise easily.")
                }
                BondKind::Filter => format!("Here it keeps noise away from {at}."),
                BondKind::Protection => {
                    format!(
                        "Here it catches surges that come in at {}.",
                        self.roles.part(b.to).reference
                    )
                }
            };
            return Some((format!("{here} {CLOSE}"), Some(lesson_of(b.kind))));
        }
        let ends: Vec<NetId> = part.pads.iter().map(|p| p.net).collect();
        let two = <[NetId; 2]>::try_from(ends).ok().filter(|e| !e.contains(&NetId::NONE));
        let special = match (part.kind, two) {
            (Kind::Resistor, Some(two)) => self.resistor(i, two),
            (Kind::Capacitor, Some(two)) => self.capacitor(two),
            (Kind::Led, Some(two)) => two.iter().find_map(|&n| {
                let r =
                    self.pads_on(n).iter().find(|p| self.roles.part(**p).kind == Kind::Resistor)?;
                let few = self.pads_on(n).len() <= 3;
                let name = &self.roles.part(*r).reference;
                few.then(|| (format!("Here {name} limits its current."), Some("led")))
            }),
            (Kind::Regulator, _) => self.regulator(i).map(|s| (s, None)),
            _ => None,
        };
        special.or_else(|| Some((self.neighbours(i)?, None)))
    }

    fn resistor(&self, i: u32, two: [NetId; 2]) -> Option<(String, Option<&'static str>)> {
        for (near, far) in [(two[0], two[1]), (two[1], two[0])] {
            let on = self.pads_on(near);
            let led = on.iter().find(|p| self.roles.part(**p).kind == Kind::Led);
            if let Some(led) = led.filter(|_| on.len() <= 3) {
                let amps = self.led_amps(i, led.part, near, far);
                let amps = amps.map_or(String::new(), |a| format!(" to about {}", amount(a, "A")));
                let name = &self.roles.part(*led).reference;
                return Some((format!("Here it limits the current of {name}{amps}."), Some("led")));
            }
        }
        let kinds = two.map(|n| self.roles.kind(n));
        for (signal, fixed) in [(0, 1), (1, 0)] {
            if kinds[signal] != NetKind::Signal || kinds[fixed] == NetKind::Signal {
                continue;
            }
            let signal = two[signal];
            let on = self.pads_on(signal);
            if on.iter().all(|p| self.roles.part(*p).kind.is_passive()) {
                continue;
            }
            // With another one to the other side it divides a voltage.
            let others = self.pads_on(signal).iter().filter(|p| p.part != i);
            let mut others = others.filter(|p| self.roles.part(**p).kind == Kind::Resistor);
            let other = others.find(|p| {
                let far =
                    self.roles.other_side(**p).map(|o| self.roles.kind(self.roles.pad(o).net));
                far.is_some_and(|k| {
                    k != kinds[fixed] && matches!(k, NetKind::Ground | NetKind::Supply)
                })
            });
            if let Some(o) = other {
                let name = &self.roles.part(*o).reference;
                let here = format!("Here it divides a voltage together with {name}.");
                return Some((here, None));
            }
            let what = self.name(signal).map_or("its signal".to_owned(), str::to_owned);
            let to = self.name(two[fixed]).unwrap_or("the supply");
            return Some((
                format!("Here it holds {what} at {to} while nothing else drives it."),
                None,
            ));
        }
        if kinds == [NetKind::Signal; 2] {
            let ends = two.map(|n| {
                let mut on = self.pads_on(n).iter().filter(|p| p.part != i);
                on.next().map(|p| self.at(*p))
            });
            if let [Some(a), Some(b)] = ends {
                return Some((format!("Here it sits in the line from {a} to {b}."), None));
            }
        }
        None
    }

    /// Through an LED with its resistor between a supply and ground, or a pin that drives it.
    fn led_amps(&self, resistor: u32, led: u32, near: NetId, far: NetId) -> Option<f64> {
        /// What a red or green one takes for itself.
        const LED: f64 = 2.0;
        let ohms = self.roles.parts[resistor as usize].value.filter(|r| *r > 0.0)?;
        let pads = &self.roles.parts[led as usize].pads;
        let beyond = pads.iter().map(|p| p.net).find(|n| *n != near)?;
        let volts = [far, beyond].iter().find_map(|n| volts(self.name(*n)?))?;
        (volts > LED + 0.3).then(|| (volts - LED) / ohms)
    }

    fn capacitor(&self, two: [NetId; 2]) -> Option<(String, Option<&'static str>)> {
        let kinds = two.map(|n| self.roles.kind(n));
        let i = kinds.iter().position(|k| *k == NetKind::Ground);
        let other = two[i.map_or(0, |i| 1 - i)];
        let name = self.name(other).unwrap_or("its signal");
        match (i, self.roles.kind(other)) {
            (Some(_), NetKind::Supply) => {
                Some((format!("Here it steadies {name}."), Some("decoupling")))
            }
            (Some(_), NetKind::Signal) => {
                Some((format!("Here it smooths {name}: fast changes go to ground."), None))
            }
            (None, _) if kinds == [NetKind::Signal; 2] => {
                let here = "Here it lets changes of a signal through and stops steady voltage.";
                Some((here.into(), None))
            }
            _ => None,
        }
    }

    fn regulator(&self, i: u32) -> Option<String> {
        let part = &self.roles.parts[i as usize];
        let of = |kind| {
            let mut pads = part.pads.iter().filter(move |p| p.pin == Some(kind));
            pads.find_map(|p| {
                self.name(p.net).filter(|_| self.roles.kind(p.net) == NetKind::Supply)
            })
        };
        let (from, to) = (of(PinKind::PowerIn)?, of(PinKind::PowerOut)?);
        Some(format!("Here it makes {to} from {from}."))
    }

    /// The parts that it shares signals with, and what feeds it.
    fn neighbours(&self, i: u32) -> Option<String> {
        let part = &self.roles.parts[i as usize];
        let mut supplies: Vec<String> = Vec::new();
        let mut others: Vec<(usize, String)> = Vec::new();
        for pad in &part.pads {
            match self.roles.kind(pad.net) {
                NetKind::Supply => {
                    let name = self.name(pad.net).unwrap_or("a supply").to_owned();
                    if !supplies.contains(&name) {
                        supplies.push(name);
                    }
                }
                NetKind::Signal => {
                    for r in self.pads_on(pad.net).iter().filter(|r| r.part != i) {
                        let name = &self.roles.part(*r).reference;
                        match others.iter_mut().find(|(_, n)| n == name) {
                            Some((count, _)) => *count += 1,
                            None => others.push((1, name.clone())),
                        }
                    }
                }
                _ => {}
            }
        }
        // Those with the most lines in common first.
        others.sort_by_key(|(count, _)| std::cmp::Reverse(*count));
        let others: Vec<String> = others.into_iter().map(|(_, name)| name).collect();
        let runs = if part.kind.is_chip() { "runs from" } else { "is on" };
        match (supplies.is_empty(), others.is_empty()) {
            (true, true) => None,
            (true, false) => Some(format!("Here it is joined to {}.", list(&others))),
            (false, true) => Some(format!("Here it {runs} {}.", list(&supplies))),
            (false, false) => {
                let (from, to) = (list(&supplies), list(&others));
                Some(format!("Here it {runs} {from} and is joined to {to}."))
            }
        }
    }
}

fn lesson_of(kind: BondKind) -> &'static str {
    match kind {
        BondKind::Decoupling | BondKind::Bulk => "decoupling",
        BondKind::Clock | BondKind::ClockLoad => "crystal",
        BondKind::HotLoop | BondKind::Switching => "return-path",
        BondKind::Sensitive | BondKind::Filter => "noise",
        BondKind::Bridge | BondKind::Protection => "placement",
    }
}

/// Its name, what it is good for, and a lesson.
fn kind(kind: Kind) -> (&'static str, &'static str, Option<&'static str>) {
    let (name, what) = match kind {
        Kind::Resistor => ("Resistor", "Lets through only so much current."),
        Kind::Capacitor => ("Capacitor", "Stores a little energy and gives it back at once."),
        Kind::Inductor => ("Inductor", "A coil that keeps the current through it steady."),
        Kind::Ferrite => ("Ferrite bead", "Lets power through and stops fast noise."),
        Kind::Diode => ("Diode", "Current passes it in one direction only."),
        Kind::Led => ("LED", "A light. Current passes it in one direction only."),
        Kind::Protection => {
            ("Protection", "Leads surges to ground, such as a spark from a finger.")
        }
        Kind::Transistor => {
            ("Transistor", "A small signal switches or steers a larger current with it.")
        }
        Kind::Crystal => ("Crystal", "Swings at one exact speed, like the pendulum of a clock."),
        Kind::Chip => ("Chip", "A whole circuit in one case."),
        Kind::Regulator => ("Regulator", "Makes one steady supply from another."),
        Kind::Connector => ("Connector", "Joins the board to something outside."),
        Kind::Switch => ("Switch", "Joins two nets while it is on or pressed."),
        Kind::Fuse => ("Fuse", "Breaks the circuit when too much current flows."),
        Kind::Transformer => {
            ("Transformer", "Hands power or signals over without a wire between the two sides.")
        }
        Kind::Relay => ("Relay", "A small current switches a separate, larger one."),
        Kind::Battery => ("Battery", "Feeds the circuit."),
        Kind::Jumper => ("Jumper", "Two pads that a drop of solder or a cap joins."),
        Kind::NetTie => ("Net tie", "Joins two nets at just this one place."),
        Kind::TestPoint => ("Test point", "A place to touch with a probe, to measure."),
        Kind::Shield => ("Shield", "A metal cover that keeps radio noise in or out."),
        Kind::MountingHole => ("Mounting hole", "Takes a screw that holds the board."),
        Kind::Fiducial => ("Fiducial", "A mark by which machines find the place of the board."),
        Kind::Graphic => ("Drawing", "Only drawn, without any pins."),
    };
    let lesson = match kind {
        Kind::Resistor | Kind::Capacitor | Kind::Inductor => "value",
        Kind::Led => "led",
        Kind::Crystal => "crystal",
        Kind::Regulator | Kind::Battery => "power",
        Kind::Fuse => "current",
        Kind::Fiducial | Kind::Graphic => "silkscreen",
        Kind::MountingHole => "edge",
        _ => "placement",
    };
    (name, what, Some(lesson))
}

/// The first letter small, except for LED.
fn lower(name: &str) -> String {
    if name == "LED" { name.to_owned() } else { name.to_lowercase() }
}

fn count(n: usize, what: &str) -> String {
    if n == 1 { format!("1 {what}") } else { format!("{n} {what}s") }
}

/// `R1, C2 and U3`, or `R1, C2, U3 and 4 more`.
fn list(all: &[String]) -> String {
    match all {
        [] => String::new(),
        [one] => one.clone(),
        _ if all.len() <= NAMED + 1 => {
            let (last, first) = all.split_last().unwrap_or((&all[0], &[]));
            format!("{} and {last}", first.join(", "))
        }
        _ => format!("{} and {} more", all[..NAMED].join(", "), all.len() - NAMED),
    }
}

/// `3 mA` or `1.2 A`, with two digits that count.
fn amount(value: f64, unit: &str) -> String {
    let (value, prefix) = if value < 0.9995 { (value * 1e3, "m") } else { (value, "") };
    let digits = 1 - value.abs().max(1e-3).log10().floor() as i32;
    let step = 10f64.powi(-digits);
    let digits = digits.max(0) as usize;
    let s = format!("{:.digits$}", (value / step).round() * step);
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { &s };
    format!("{s} {prefix}{unit}")
}

/// What the name of a supply says: `+5V`, `3V3`, `VCC_1V8`, `+12V`.
fn volts(name: &str) -> Option<f64> {
    let name = name.to_uppercase();
    let word = name.split(['_', '-', ' ']).find(|w| {
        w.contains('V') && w.trim_start_matches('+').starts_with(|c: char| c.is_ascii_digit())
    })?;
    let (whole, part) = word.trim_start_matches('+').split_once('V')?;
    let part: String = part.chars().take_while(char::is_ascii_digit).collect();
    if part.is_empty() { whole.parse().ok() } else { format!("{whole}.{part}").parse().ok() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes_numbers() {
        let read = ["+5V", "+3V3", "VCC_1V8", "12V", "VCC", "+3.3V", "VBUS"].map(volts);
        assert_eq!(read, [Some(5.0), Some(3.3), Some(1.8), Some(12.0), None, Some(3.3), None]);
        let wrote = [0.003, 0.0299, 0.95, 1.23, 12.0, 0.12].map(|v| amount(v, "A"));
        assert_eq!(wrote, ["3 mA", "30 mA", "950 mA", "1.2 A", "12 A", "120 mA"]);
        let names: Vec<String> = ["R1", "R2", "R3", "R4", "R5"].map(String::from).into();
        assert_eq!(list(&names[..2]), "R1 and R2");
        assert_eq!(list(&names[..4]), "R1, R2, R3 and R4");
        assert_eq!(list(&names), "R1, R2, R3 and 2 more");
    }
}
