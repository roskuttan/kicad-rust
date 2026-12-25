//! What a person should look at.

use crate::cell::LEAST;
use crate::element::{Curve, Does};
use crate::heat::resistor_watts;
use crate::{Bench, Grade, Losses, Mostly, Reached, State, Work, amps, three};
use ecad_board::{Layer, NetId};
use ecad_heat::{Body, Warmth};
use ecad_roles::{Kind, NetKind};

/// Something that looks wrong, or close to it.
#[derive(Clone, PartialEq, Debug)]
pub struct Note {
    pub part: Option<u32>,
    pub net: Option<NetId>,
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

impl Bench<'_> {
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
            out.push(Note { part: Some(w.from), net: Some(w.net), is_bad: true, text });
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
            out.push(Note { part: Some(worst.part), net: Some(w.net), is_bad: false, text });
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
        (hottest > HOT_BOARD).then_some(Note { part: Some(by), net: None, is_bad: false, text })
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
            out.push(Note { part: Some(c.part), net: Some(c.net), is_bad: true, text });
        }
        for &(part, net) in &self.off {
            let (name, made) = (view.name(part), view.net_name(net));
            let text = format!(
                "{name} is off, as its enable pin is at ground. {made} has no power from it."
            );
            out.push(Note { part: Some(part), net: Some(net), is_bad: true, text });
        }
        for (state, work) in [(normal, Work::Normal), (most, Work::Most)] {
            let when = if work == Work::Normal { "" } else { " when all chips take their most" };
            let mut add = |part: Option<u32>, net: Option<NetId>, text: String| {
                let is_known = out.iter().any(|n| n.part == part && n.net == net);
                if !is_known {
                    out.push(Note {
                        part,
                        net,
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
                        let rating = ecad_intent::regulator_amps(view.footprint(e.part));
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
                out.push(Note { part: Some(part), net: None, is_bad: false, text });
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
