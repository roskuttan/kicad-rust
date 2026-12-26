//! What a person should look at.

use crate::cell::LEAST;
use crate::element::{Curve, Does, End};
use crate::heat::resistor_watts;
use crate::module::Takes;
use crate::view::is_supply_pin;
use crate::{Bench, Grade, Losses, Mostly, Noise, Quiet, Reached, State, Story, Work, amps, three};
use ecad_board::{Layer, NetId};
use ecad_heat::{Body, Warmth};
use ecad_roles::{Kind, NetKind};

/// What a board goes through over time.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum During {
    /// It is plugged in, and its supplies come up.
    Start,
    /// All chips start to take their most at once.
    Burst,
    /// A chip changes its current over and over, as fast as its supply likes least.
    Steps,
    /// A regulator switches its coil on and off.
    Switching,
}

/// Something that looks wrong, or close to it.
#[derive(Clone, PartialEq, Debug)]
pub struct Note {
    pub part: Option<u32>,
    pub net: Option<NetId>,
    /// When the net does that. None if it does at rest.
    pub during: Option<During>,
    /// Whether it already happens in normal use.
    pub is_bad: bool,
    /// One sentence.
    pub text: String,
}

/// The part of a supply that may get lost in the copper.
const SPARE: f64 = 0.03;

/// From here on a part is too hot, in °C.
const HOT: f64 = 110.0;
/// Parts with less power than this, in watts, are only as warm as others make them.
const OWN: f64 = 0.01;
/// From here on a board itself is too hot, in °C. Plain ones are made for 105 to 130.
const HOT_BOARD: f64 = 100.0;

/// The least way from the mains to copper that people can touch, in millimetres. IEC 62368-1 asks for it
/// at 250 V, with usual dirt and the plain board material.
const FROM_MAINS: f64 = 5.0;

/// Parts take this much more than they are made for, if it is only for a moment.
const MOMENT: f64 = 1.1;
/// A supply may jump to this multiple of its voltage before anybody should look at it: with chips of which
/// nobody told what they bear, and with transistors only. Chips for 5 V bear 6 V, those for 3.3 V 4 V.
const JUMP: f64 = 1.2;
const JUMP_WITHOUT_CHIPS: f64 = 1.6;
/// The part of a supply that may be missing for a moment.
const DIP: f64 = 0.05;
/// The part of a supply by which steps of a chip may shake it, and that by which a regulator may.
/// Chips take 5 %, but how much current changes at once is only a guess.
const SHAKES: f64 = 0.08;
const RIPPLES: f64 = 0.05;
/// What is slower than this, in hertz, is seen over time.
const FAST: f64 = 5e4;

impl Bench<'_> {
    /// The parts that live from a net, with the highest voltage that they are made for if it is known.
    fn takers(&self, net: NetId) -> Vec<(u32, Option<f64>)> {
        let view = self.view();
        let is_on =
            |end: End| end.net(&view).is_some_and(|n| self.rails.of(n) == self.rails.of(net));
        let mut out = Vec::new();
        for e in &self.elements {
            let takes = match e.does {
                Does::Linear { .. }
                | Does::Switching { .. }
                | Does::Charger { .. }
                | Does::Load { .. } => is_on(e.ends[0]),
                Does::Field { .. } | Does::Bipolar { .. } => e.ends.iter().any(|&end| is_on(end)),
                _ => false,
            };
            if takes && out.iter().all(|&(part, _)| part != e.part) {
                out.push((e.part, view.limits(e.part).volts));
            }
        }
        // Chips that nobody knows live from it too.
        for &r in self.rails.nets[self.rails.of(net) as usize].iter().flat_map(|n| view.on(*n)) {
            let is_fed = is_supply_pin(&view.pin(r))
                || view.roles.pad(r).pin == Some(ecad_schematic::PinKind::PowerIn);
            let is_new = out.iter().all(|&(part, _)| part != r.part);
            if is_fed && is_new && !view.is_absent(r.part) && view.part_kind(r.part) == Kind::Chip {
                out.push((r.part, view.limits(r.part).volts));
            }
        }
        out
    }

    /// The part at a net that is made for the least, and how much that is.
    pub(crate) fn weakest(&self, net: NetId) -> Option<(u32, f64)> {
        let takers = self.takers(net);
        let limits = takers.iter().filter_map(|&(part, limit)| Some((part, limit?)));
        limits.min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// The nets that are at the mains: those at the pins of modules, and all behind fuses, filters and
    /// switches.
    fn mains(&self) -> Vec<NetId> {
        let view = self.view();
        let own = (0..self.parts.len() as u32).filter_map(|p| view.module(p));
        let own = own.filter(|m| m.told.takes == Takes::Mains);
        let mut out: Vec<NetId> = own.flat_map(|m| m.input.map(|r| view.net(r))).collect();
        let passes = |does: &Does| {
            use Does::*;
            matches!(
                does,
                Resistor { .. } | Switch { .. } | Capacitor { .. } | Coil { .. } | Diode(_)
            )
        };
        let is_live = |n: &NetId| *n != NetId::NONE && view.roles.kind(*n) != NetKind::Ground;
        out.retain(is_live);
        loop {
            let before = out.len();
            for e in self.elements.iter().filter(|e| passes(&e.does)) {
                let nets: Vec<NetId> = e.ends.iter().filter_map(|end| end.net(&view)).collect();
                if nets.iter().any(|n| out.contains(n)) {
                    let more = nets.into_iter().filter(is_live).filter(|n| !out.contains(n));
                    let more: Vec<NetId> = more.collect();
                    out.extend(more);
                }
            }
            if out.len() == before {
                return out;
            }
        }
    }

    /// Whether copper is too near to the mains.
    pub fn mains_note(&self) -> Option<Note> {
        let nets = self.mains();
        let &first = nets.first()?;
        let (gap, layer, at) = ecad_copper::Picture::new(self.board).gap(&nets)?;
        let mm = |v: i32| f64::from(v) / f64::from(ecad_geom::MM);
        if mm(gap) >= FROM_MAINS {
            return None;
        }
        let text = format!(
            "Danger: other copper is only {} mm away from the mains, at {:.0}, {:.0} on {}. For mains of \
             230 V, {FROM_MAINS} mm or more is usual to what people can touch. Don't plug this board in.",
            three(mm(gap)),
            mm(at.x),
            mm(at.y),
            layer.name()
        );
        Some(Note { part: None, net: Some(first), during: None, is_bad: true, text })
    }

    /// Supplies that are far from quiet where a chip needs them.
    pub fn noise_notes(&self, noise: &Noise) -> Vec<Note> {
        let view = self.view();
        let mut out = Vec::new();
        for s in &noise.supplies {
            let mut add = |part: u32, net: NetId, during: During, text: String| {
                out.push(Note {
                    part: Some(part),
                    net: Some(net),
                    during: Some(during),
                    is_bad: false,
                    text,
                });
            };
            let of = |volts: f64| {
                let part = 100.0 * volts / s.volts.abs();
                format!("{} V ({part:.0} %)", three(volts))
            };
            // Slower ones are part of the story over time.
            let shakes = |c: &&Quiet| c.volts() > SHAKES * s.volts.abs() && c.worst.0 > FAST;
            for c in s.chips.iter().filter(shakes).take(2) {
                let (hertz, ohms) = c.worst;
                let helps = match hertz > 1e6 {
                    true => {
                        "A capacitor of 100 nF right beside its supply pin helps, with a short way to \
                         ground."
                    }
                    false => {
                        "A coil and its capacitor ring there. A larger capacitor helps, or a resistor \
                         in place of the coil."
                    }
                };
                let text = format!(
                    "{} may shake by about {} at {}, when that changes its current by {} (a guess) \
                     some {} million times a second. Its supply has {} Ω there. {helps}",
                    view.net_name(c.net),
                    of(c.volts()),
                    view.name(c.part),
                    amps(c.step),
                    three(hertz * 1e-6),
                    three(ohms),
                );
                add(c.part, c.net, During::Steps, text);
            }
            for r in s.ripples.iter().filter(|r| r.volts > RIPPLES * s.volts.abs()) {
                let text = format!(
                    "{} goes up and down by about {} as {} switches. More ceramic capacitors close to \
                     it make that smaller.",
                    view.net_name(s.net),
                    of(r.volts),
                    view.name(r.part),
                );
                add(r.part, s.net, During::Switching, text);
            }
        }
        out
    }

    /// What goes wrong when the board is plugged in, or when its chips suddenly take more.
    pub fn story_notes(&self, story: &Story) -> Vec<Note> {
        let view = self.view();
        let mut out = Vec::new();
        for c in &story.courses {
            let name = view.net_name(c.net);
            let mut add = |part: Option<u32>, during: During, is_bad: bool, text: String| {
                out.push(Note { part, net: Some(c.net), during: Some(during), is_bad, text });
            };
            let input = self.inputs.iter().find(|i| self.rails.of(i.net) == self.rails.of(c.net));
            let from = input.and_then(|i| i.part);
            let jumps = format!(
                "{name} jumps to {} V for a moment when a live cable is plugged in{}",
                three(c.peak),
                from.map_or(String::new(), |p| format!(" at {}", view.name(p)))
            );
            let is_usb = from.is_some_and(|p| view.about(p).contains("USB"));
            let helps = match is_usb {
                // More than 10 µF is not allowed there.
                true => {
                    "0.47 Ω in series right after the connector and 4.7 µF behind it take the jump away. \
                     USB allows 10 µF in all."
                }
                false => {
                    "A capacitor of some 47 µF or more at the connector takes the jump away, if it is \
                     no ceramic one."
                }
            };
            let takers = self.takers(c.net);
            let unknown: Vec<u32> = takers.iter().filter(|t| t.1.is_none()).map(|t| t.0).collect();
            let is_chip = |p: &&u32| view.part_kind(**p) == Kind::Chip;
            let chips: Vec<String> =
                unknown.iter().filter(is_chip).take(3).map(|&p| view.name(p)).collect();
            // From 6.5 V on transistors and capacitors of small supplies may take harm too.
            let (bears, least) =
                if chips.is_empty() { (JUMP_WITHOUT_CHIPS, 6.5) } else { (JUMP, 0.0) };
            match c.weakest.filter(|w| c.peak.abs() > MOMENT * w.1) {
                // More than it takes at rest is another matter.
                Some((_, limit)) if c.rest.abs() > limit => {}
                Some((part, limit)) => {
                    let who = view.name(part);
                    let text =
                        format!("{jumps}, and {who} is made for {} V. {helps}", three(limit));
                    add(Some(part), During::Start, true, text);
                }
                None if !unknown.is_empty() && c.peak.abs() > (bears * c.rest.abs()).max(least) => {
                    let who = match chips.is_empty() {
                        true => "Not every part can take that".to_owned(),
                        false => format!(
                            "Look in the data sheet of {} whether it bears that",
                            chips.join(", ")
                        ),
                    };
                    add(from, During::Start, false, format!("{jumps}. {who}. {helps}"));
                }
                None => {}
            }
            if c.up.is_none() {
                add(
                    None,
                    During::Start,
                    true,
                    format!("{name} doesn't come up after the board is plugged in."),
                );
                continue;
            }
            let lost = |volts: f64| 1.0 - volts / c.rest;
            if lost(c.dip) < DIP || c.rest.abs() < 0.5 {
                continue;
            }
            let falls = format!(
                "{name} falls to {} V when all chips start to take their most at once",
                three(c.dip)
            );
            let text = match lost(c.sag) > 0.7 * lost(c.dip) {
                true if from.is_some() => {
                    format!("{falls}. Its cable loses the rest, so use a short and thick one.")
                }
                // The state at rest tells that already.
                true => continue,
                false => format!("{falls}, and then recovers. More capacitors at it help."),
            };
            add(None, During::Burst, false, text);
        }
        out
    }

    /// What the copper takes too much of, or doesn't reach. `most` belongs to `losses`.
    pub fn copper_notes(&self, most: &State, losses: &Losses) -> Vec<Note> {
        let view = self.view();
        let mut out = Vec::new();
        for w in losses.ways.iter().filter(|w| !w.apart.is_empty()) {
            let names: Vec<String> = w.apart.iter().take(5).map(|&p| view.name(p)).collect();
            let more = if w.apart.len() > names.len() { " and others" } else { "" };
            let text = format!(
                "No copper joins {} to {}{more} on {}, so what is lost there is missing.",
                view.name(w.from),
                names.join(", "),
                view.net_name(w.net)
            );
            out.push(Note {
                part: Some(w.from),
                net: Some(w.net),
                during: None,
                is_bad: true,
                text,
            });
        }
        for w in losses.ways.iter().filter(|w| view.roles.kind(w.net) != NetKind::Ground) {
            let volts = most.volts[w.net.0 as usize];
            // One note for each net, about the part that is worst off.
            let is_much = |r: &&Reached| volts.abs() > 0.5 && r.volts.abs() > SPARE * volts.abs();
            let Some(worst) = w.to.first().filter(is_much) else {
                continue;
            };
            let place = match w.mostly {
                Mostly::Tracks { layer, width } => {
                    format!("tracks of {} mm on {}", three(width), layer.name())
                }
                Mostly::Vias => "vias".to_owned(),
                Mostly::Areas => "areas".to_owned(),
            };
            let text = format!(
                "Only {} V of the {} V of {} arrive at {}. The rest is lost in the copper, mostly in {place}.",
                three(volts + worst.volts),
                three(volts),
                view.net_name(w.net),
                view.name(worst.part),
            );
            out.push(Note {
                part: Some(worst.part),
                net: Some(w.net),
                during: None,
                is_bad: false,
                text,
            });
        }
        out
    }

    /// Whether the board itself gets too hot, and by which part. `most` belongs to `warmth`.
    pub fn warm_note(&self, most: &State, body: &Body, warmth: &Warmth) -> Option<Note> {
        let sides = [Layer::F_CU, Layer::B_CU].map(|l| warmth.warmest(body, l));
        let hottest = sides.into_iter().flatten().map(|s| s.1).fold(0.0, f64::max);
        let own = (0..most.watts.len() as u32).filter(|&p| most.watts[p as usize] > OWN);
        let by = own.max_by(|&a, &b| self.celsius(most, a).total_cmp(&self.celsius(most, b)))?;
        let air = if self.wind > 0.0 { "" } else { ", without moving air or a heat sink" };
        let text = format!(
            "The board itself gets up to {hottest:.0} °C when all chips take their most without \
             pause{air}. {} is the warmest, from {}.",
            self.view().name(by),
            watts(most.watts[by as usize])
        );
        (hottest > HOT_BOARD).then_some(Note {
            part: Some(by),
            net: None,
            during: None,
            is_bad: false,
            text,
        })
    }

    /// Compares what was found with what parts can take. The worst first.
    /// `charging` is the state with the chargers at work, if there are any.
    pub fn notes(&self, normal: &State, most: &State, charging: Option<&State>) -> Vec<Note> {
        let view = self.view();
        let mut out: Vec<Note> = Vec::new();
        for c in &self.conflicts {
            let (part, net) = (view.name(c.part), view.net_name(c.net));
            let who = if c.by_resistors { "its resistors set" } else { "its name says" };
            let text = format!(
                "{part} feeds {net}, but {who} {} V. Taken as {} V here.",
                three(c.made),
                three(c.named)
            );
            out.push(Note {
                part: Some(c.part),
                net: Some(c.net),
                during: None,
                is_bad: true,
                text,
            });
        }
        for &(part, net) in &self.off {
            let (name, made) = (view.name(part), view.net_name(net));
            let text = format!(
                "{name} is off, as its enable pin is at ground. {made} has no power from it."
            );
            out.push(Note { part: Some(part), net: Some(net), during: None, is_bad: true, text });
        }
        for (state, work) in [(normal, Work::Normal), (most, Work::Most)] {
            let when = if work == Work::Normal { "" } else { " when all chips take their most" };
            let mut add = |part: Option<u32>, net: Option<NetId>, text: String| {
                let is_known = out.iter().any(|n| n.part == part && n.net == net);
                if !is_known {
                    out.push(Note {
                        part,
                        net,
                        during: None,
                        is_bad: work == Work::Normal,
                        text: format!("{text}{when}."),
                    });
                }
            };
            for s in self.supplies(state) {
                let Some(wanted) = s.wanted.filter(|w| w.abs() > 0.5) else { continue };
                let part = s.volts / wanted;
                if part < LEAST && !s.from.is_empty() {
                    let name = view.net_name(s.net);
                    let text = format!(
                        "{name} has only {} V instead of {} V",
                        three(s.volts),
                        three(wanted)
                    );
                    add(None, Some(s.net), text);
                }
            }
            for part in 0..self.parts.len() as u32 {
                let watts = state.watts[part as usize];
                let name = view.name(part);
                let celsius = self.celsius(state, part);
                // What chips take is only typical, too little to call them too hot.
                let is_load = self
                    .elements
                    .iter()
                    .any(|e| e.part == part && matches!(e.does, Does::Load { .. }));
                if view.part_kind(part) == Kind::Resistor {
                    let rating = resistor_watts(&view.footprint(part).lib_id);
                    if let Some(rating) = rating.filter(|&r| watts > r) {
                        let text = format!(
                            "{name} turns {} into heat, and its size can take {}",
                            self::watts(watts),
                            self::watts(rating)
                        );
                        add(Some(part), None, text);
                    }
                } else if celsius > HOT
                    && watts > OWN
                    && !is_load
                    && self.parts[part as usize].grade != Grade::Guess
                {
                    let text = format!(
                        "{name} gets about {celsius:.0} °C warm, from {}",
                        self::watts(watts)
                    );
                    add(Some(part), None, text);
                }
            }
            for (e, flows) in self.elements.iter().zip(&state.amps) {
                let (first, second) = (flows[0].abs(), flows.get(1).map_or(0.0, |a| a.abs()));
                match e.does {
                    Does::Linear { .. } | Does::Switching { .. } => {
                        let input = e.ends[0].net(&view).map_or(0.0, |n| state.volts[n.0 as usize]);
                        let limit = view.limits(e.part).volts;
                        if let Some(limit) = limit.filter(|l| input.abs() > 1.02 * l) {
                            let text = format!(
                                "{} gets {} V, and is made for {} V at most",
                                view.name(e.part),
                                three(input),
                                three(limit)
                            );
                            add(Some(e.part), None, text);
                        }
                        let works = view.works(e.part);
                        if let Some(from) = works.input.map(|i| i.up).filter(|v| input.abs() < *v) {
                            let text = format!(
                                "{} gets {} V, and only starts from {} V on",
                                view.name(e.part),
                                three(input),
                                three(from)
                            );
                            add(Some(e.part), None, text);
                        }
                        // What a chip turns on is up to its program.
                        let is_told = |n: &NetId| {
                            let others = view.on(*n).iter().filter(|r| r.part != e.part);
                            others.clone().count() > 0
                                && others.clone().all(|r| view.part_kind(r.part) != Kind::Chip)
                        };
                        if let (Some(on), [net]) = (works.enable, &self.enables(e)[..])
                            && let volts = state.volts[net.0 as usize]
                            && volts < on.up
                            && is_told(net)
                        {
                            let text = format!(
                                "{} stays off, as its enable pin gets {} V and needs {} V",
                                view.name(e.part),
                                three(volts),
                                three(on.up)
                            );
                            add(Some(e.part), Some(*net), text);
                        }
                        let rating = view.rating(e.part);
                        if let Some(rating) = rating.filter(|&r| second > r) {
                            let text = format!(
                                "{} has to give {}, and it can give {}",
                                view.name(e.part),
                                amps(second),
                                amps(rating)
                            );
                            add(Some(e.part), None, text);
                        }
                    }
                    Does::Diode(Curve::Light(_)) if first > 0.03 => {
                        add(
                            Some(e.part),
                            None,
                            format!(
                                "{} gets {}, which is a lot for a light",
                                view.name(e.part),
                                amps(first)
                            ),
                        );
                    }
                    Does::Resistor { .. } if view.part(e.part).kind == Kind::Fuse => {
                        let rating = ecad_intent::fuse_amps(view.footprint(e.part));
                        if let Some(rating) = rating.filter(|&r| first > r) {
                            let text = format!(
                                "{} carries {}, and is made for {}",
                                view.name(e.part),
                                amps(first),
                                amps(rating)
                            );
                            add(Some(e.part), None, text);
                        }
                    }
                    _ => {}
                }
            }
        }
        // Chargers get slower instead of too hot, which takes time.
        for part in 0..self.parts.len() as u32 {
            let does_charge =
                |e: &crate::Element| e.part == part && matches!(e.does, Does::Charger { .. });
            let Some(state) = charging.filter(|_| self.elements.iter().any(does_charge)) else {
                continue;
            };
            let celsius = self.celsius(state, part);
            if celsius > HOT {
                let text = format!(
                    "{} would get about {celsius:.0} °C warm while it charges, from {}. Most chargers \
                     then charge slower instead.",
                    view.name(part),
                    self::watts(state.watts[part as usize])
                );
                out.push(Note { part: Some(part), net: None, during: None, is_bad: false, text });
            }
        }
        for f in self.fades(most).unwrap_or_default() {
            out.push(self.note_of(&f));
        }
        out
    }
}

/// `35 mW`, `1.2 W`.
pub(crate) fn watts(watts: f64) -> String {
    amps(watts).replace('A', "W")
}
